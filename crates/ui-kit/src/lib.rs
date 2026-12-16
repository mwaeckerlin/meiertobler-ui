//! The browser interface of meiertobler-ui, built for reuse by other projects: the stylesheet with its
//! design tokens, the header with language choice and compact status, line, bar, scatter, state
//! and stacked charts with labelled series, the configurable overview, the display
//! levels, the help popover, the fields of a value editor, the lines of a form and the small
//! actions beside a value. The application brings its own cards, datapoints, help links, routes
//! and dictionaries; README.md names what each part needs.

pub mod actions;
pub mod board;
mod board_move;
pub mod chart_editor;
mod chart_focus;
pub mod charts;
pub mod editors;
pub mod format;
pub mod header;
pub mod help;
pub mod icons;
pub mod labels;
pub mod live;
pub mod multi_chart;
pub mod oidc;
pub mod operating;
pub mod pages;
pub mod period;
pub mod pie_chart;
pub mod popover;
pub mod reading;
pub mod startup;
pub mod text;
pub mod view;

/// The stylesheet of the kit; an application links it before its own (README.md).
pub const STYLE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui-kit.css"));

/// Existing application keys used by the common device pages and dashboard components.
pub const DEVICE_KEYS: &[&str] = &[
    "app.starting", "changes.time", "changes.user", "edit.cancel", "edit.confirm", "edit.save", "edit.writing",
    "energy.date", "energy.from", "energy.next", "energy.previous", "energy.span_range", "energy.to",
    "energy.total", "error.details", "nav.changes", "nav.errors", "nav.system", "operating.title",
    "overview.maximum", "overview.minimum", "range.day", "range.month", "range.title",
    "range.today", "range.week", "range.year", "row.edit", "row.edit_tip", "system.recorder", "system.recorder_interval",
    "system.recorder_never", "system.recorder_seconds", "system.recorder_state", "system.title",
    "table.label", "table.value", "value.loading",
];

/// Every key of the kit's texts; each application provides them in each of its languages.
pub const KEYS: &[&str] = &[
    "ui.board.add",
    "ui.board.add_one",
    "ui.board.choose",
    "ui.board.cancel",
    "ui.board.custom",
    "ui.board.add_tile",
    "ui.board.existing_tile",
    "ui.board.custom_pending",
    "ui.board.move_chart",
    "ui.board.label",
    "ui.board.reset",
    "ui.board.reset_confirm",
    "ui.board.reset_question",
    "ui.board.size_full",
    "ui.board.size_medium",
    "ui.board.size_small",
    "ui.card.menu",
    "ui.card.rename",
    "ui.card.configure",
    "ui.card.remove",
    "ui.chart.above",
    "ui.chart.below",
    "ui.chart.day",
    "ui.chart.legend",
    "ui.chart.mixed_amounts",
    "ui.chart.pie_incompatible",
    "ui.chart.horizontal_axis",
    "ui.chart.vertical_axis",
    "ui.chart.options",
    "ui.chart.no_data",
    "ui.chart.no_reading",
    "ui.chart.none_selected",
    "ui.chart.period_totals",
    "ui.chart.select_series",
    "ui.chart.series",
    "ui.chart.share",
    "ui.chart.show_references",
    "ui.chart.show_single",
    "ui.chart.table",
    "ui.chart.csv",
    "ui.chart.time",
    "ui.chart.together",
    "ui.chart.together_text",
    "ui.editor.add",
    "ui.editor.available",
    "ui.editor.group_readings",
    "ui.editor.no_results",
    "ui.editor.no_selection",
    "ui.editor.remove",
    "ui.editor.search",
    "ui.editor.selected",
    "ui.editor.title",
    "ui.editor.label",
    "ui.editor.rename_label",
    "ui.editor.current",
    "ui.editor.daily_extrema",
    "ui.editor.feature_value",
    "ui.editor.feature_group",
    "ui.editor.calculate_sum",
    "ui.editor.feature_sum",
    "ui.editor.display",
    "ui.editor.distribution",
    "ui.editor.history",
    "ui.editor.unavailable",
    "ui.editor.x_axis",
    "ui.editor.x_time",
    "ui.editor.x_first",
    "ui.help.more",
    "ui.level.beginner",
    "ui.level.beginner_text",
    "ui.level.expert",
    "ui.level.expert_text",
    "ui.level.standard",
    "ui.level.standard_text",
    "ui.level.switch_to",
    "ui.level.title",
    "ui.level.write_needs",
    "ui.nav.account",
    "ui.nav.label",
    "ui.nav.language",
    "ui.nav.logout",
    "ui.nav.menu",
    "ui.popover.close",
    "ui.popover.help_for",
    "ui.status.label",
    "ui.status.short",
    "ui.table.from",
    "ui.table.state",
    "ui.table.to",
    "ui.table.value",
    "ui.view.browser_failed",
    "ui.view.load_failed",
    "ui.view.retry",
    "ui.view.save_failed",
];

#[cfg(test)]
mod tests {
    use super::{KEYS, STYLE};

    /// The sources of the kit, by file name.
    const SOURCES: &[(&str, &str)] = &[
        ("lib.rs", include_str!("lib.rs")),
        ("actions.rs", include_str!("actions.rs")),
        ("board.rs", include_str!("board.rs")),
        ("board_move.rs", include_str!("board_move.rs")),
        ("chart_editor.rs", include_str!("chart_editor.rs")),
        ("multi_chart.rs", include_str!("multi_chart.rs")),
        ("oidc.rs", include_str!("oidc.rs")),
        ("operating.rs", include_str!("operating.rs")),
        ("pages.rs", include_str!("pages.rs")),
        ("charts.rs", include_str!("charts.rs")),
        ("charts/scatter.rs", include_str!("charts/scatter.rs")),
        ("editors.rs", include_str!("editors.rs")),
        ("format.rs", include_str!("format.rs")),
        ("header.rs", include_str!("header.rs")),
        ("help.rs", include_str!("help.rs")),
        ("icons.rs", include_str!("icons.rs")),
        ("live.rs", include_str!("live.rs")),
        ("period.rs", include_str!("period.rs")),
        ("pie_chart.rs", include_str!("pie_chart.rs")),
        ("popover.rs", include_str!("popover.rs")),
        ("reading.rs", include_str!("reading.rs")),
        ("text.rs", include_str!("text.rs")),
        ("view.rs", include_str!("view.rs")),
    ];

    #[test]
    fn f31_the_kit_lists_each_of_its_text_keys_once_and_only_keys_of_its_own() {
        let mut sorted = KEYS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), KEYS.len(), "a key listed twice");
        assert!(KEYS.iter().all(|k| k.starts_with("ui.")), "a key outside `ui.`");
        // every literal key the sources ask for stands in KEYS: a string that starts with `ui.`
        for (file, source) in SOURCES {
            for (at, _) in source.match_indices("\"ui.") {
                let rest = &source[at + 1..];
                let part = &rest[..rest.find('"').unwrap_or(0)];
                if part.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '_') && !part.ends_with('.') {
                    assert!(KEYS.contains(&part), "{file} uses {part}, which KEYS does not list");
                }
            }
        }
    }

    #[test]
    fn f31_the_code_of_the_kit_names_no_device_no_application_and_no_route() {
        for (file, source) in SOURCES {
            // the tests below `#[cfg(test)]` name the words they look for
            let source = source.split("#[cfg(test)]").next().unwrap_or_default();
            for (number, line) in source.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                let lower = code.to_lowercase();
                for word in ["smartguard", "meiertobler", "meier tobler", "/api/"] {
                    assert!(!lower.contains(word), "{file}:{}: {word} in the code of the kit: {line}", number + 1);
                }
            }
        }
    }

    #[test]
    fn f31_f32_the_stylesheet_carries_the_tokens_three_text_sizes_and_no_page_width() {
        for token in ["--gutter:", "--size-small:", "--size-heading:", "--surface:", "--page:"] {
            assert!(STYLE.contains(token), "the stylesheet lacks {token}");
        }
        // three sizes: 0.875rem, 1rem and 1.25rem; every other size name points at one of them
        let sizes: std::collections::BTreeSet<&str> = STYLE
            .lines()
            .filter_map(|l| l.split_once("font-size:").and_then(|(_, v)| v.split([';', '}']).next()).map(str::trim))
            .filter(|v| !v.starts_with("var(") && !v.starts_with("clamp(") && !v.starts_with("inherit"))
            .collect();
        assert!(sizes.iter().all(|s| *s == "1rem"), "a font size outside the tokens: {sizes:?}");
        for (name, value) in [("--size-caption:", "var(--size-small)"), ("--size-tick:", "var(--size-small)"), ("--size-figure:", "var(--size-heading)")] {
            let line = STYLE.lines().find(|l| l.trim_start().starts_with(name)).unwrap_or_default();
            assert!(line.contains(value), "{name} is no alias: {line}");
        }
        assert!(!STYLE.lines().any(|l| l.trim_start().starts_with("main") && l.contains("max-width")), "main has a maximum width");
    }
}
