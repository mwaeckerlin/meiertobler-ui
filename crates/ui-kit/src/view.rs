//! The view of the user: the display level and his changes of the overview against the default
//! of that level. The kit keeps them in signals; the application loads them once (`loaded`) and
//! stores each change (`install`), on its server or in the browser (`local_load`, `local_save`).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A display level, from the fewest to the most details. A level only shows or hides; it never
/// removes data, and every level may be chosen by every user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Beginner,
    #[default]
    Standard,
    Expert,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Beginner, Level::Standard, Level::Expert];

    pub fn code(self) -> &'static str {
        match self {
            Level::Beginner => "beginner",
            Level::Standard => "standard",
            Level::Expert => "expert",
        }
    }

    pub fn parse(code: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The name of the level in the current language: `ui.level.<code>`.
    pub fn name(self) -> String {
        crate::text::t(&format!("ui.level.{}", self.code()))
    }
}

/// The size of a card on the board: one card width, two card widths, or the whole row; every
/// card grows until its row is full.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    #[default]
    Small,
    Medium,
    Full,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Full];

    pub fn code(self) -> &'static str {
        match self {
            Size::Small => "s",
            Size::Medium => "m",
            Size::Full => "l",
        }
    }

    pub fn name(self) -> String {
        crate::text::t(match self {
            Size::Small => "ui.board.size_small",
            Size::Medium => "ui.board.size_medium",
            Size::Full => "ui.board.size_full",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardDisplay {
    Values,
    #[default]
    History,
    Distribution,
}

impl CardDisplay {
    pub fn is_chart(self) -> bool {
        self != Self::Values
    }

    pub fn for_card(key: &str) -> Self {
        if key.starts_with("chart:") || key.starts_with("custom:") {
            Self::History
        } else {
            Self::Values
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardSum {
    #[default]
    Disabled,
    Footer,
    Featured,
}

impl CardSum {
    pub(crate) fn for_display(display: CardDisplay) -> Self {
        if display == CardDisplay::Distribution { Self::Footer } else { Self::Disabled }
    }
}

/// The changes of one user against the default of his level. Every card is named by a stable key
/// of the application; a key the application no longer knows is ignored, never an error.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub version: u32,
    /// Card order under `dashboard`. Older profiles contain a separate order for each default row.
    #[serde(default)]
    pub order: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub size: BTreeMap<String, Size>,
    #[serde(default)]
    pub hidden: Vec<String>,
    /// Cards the default of the level does not show.
    #[serde(default)]
    pub added: Vec<String>,
    /// The series of an own chart, by its key.
    #[serde(default)]
    pub custom: BTreeMap<String, Vec<String>>,
    /// A user title never serves as the identity of a card.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub titles: BTreeMap<String, String>,
    /// The ordered readings selected for a chart or a value card.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chart_series: BTreeMap<String, Vec<String>>,
    /// Horizontal measurement per chart. A null entry selects time for a chart with a native measurement axis.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chart_x: BTreeMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub display: BTreeMap<String, CardDisplay>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub daily_extrema: BTreeMap<String, bool>,
    /// Show the first selected reading separately above a card's table.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub feature_value: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub feature_labels: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub card_sums: BTreeMap<String, CardSum>,
    /// Compatibility with chart assignments saved before all cards shared one grid.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chart_groups: BTreeMap<String, String>,
    /// Names and uses of installation circuits in this user's view.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub circuits: BTreeMap<String, CircuitPreference>,
    /// Personal names of the remaining devices, keyed by their installation address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unit_names: BTreeMap<String, String>,
    /// Personal labels shared by all views of the same data source.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// The series switched off in a chart, by the key of the chart.
    #[serde(default)]
    pub series_off: BTreeMap<String, Vec<String>>,
    /// The series switched on in a chart that draws them only on request, by the key of the chart.
    #[serde(default)]
    pub series_on: BTreeMap<String, Vec<String>>,
    /// Charts whose series that run together are drawn one by one.
    #[serde(default)]
    pub single: Vec<String>,
    /// Charts that draw every unchanged limit, also one far outside the measured values.
    #[serde(default)]
    pub references: Vec<String>,
    /// The default cards the user had when he last changed the overview; a newer one is marked new.
    #[serde(default)]
    pub known: Vec<String>,
    /// Visits of the overview before the first choice of a level, for the line that offers it.
    #[serde(default)]
    pub visits: u32,
    /// Whether the user chose a level himself.
    #[serde(default)]
    pub chosen: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitRole {
    #[default]
    Auto,
    #[serde(alias = "house")]
    Building,
    Pool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitPreference {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: CircuitRole,
    #[serde(default, skip_serializing_if = "catalogue::circuit_label::PoolControl::is_auto")]
    pub pool_control: catalogue::circuit_label::PoolControl,
}

pub const LAYOUT_VERSION: u32 = 3;

#[cfg(test)]
mod chart_layout_tests {
    use super::*;

    #[test]
    fn a_featured_sum_replaces_the_first_large_value_and_persists() {
        let key = "custom:1";
        let mut layout = Layout::default();
        layout.set_card_feature(key, Some(true));
        layout.set_card_sum(key, Some(CardSum::Featured));
        assert!(layout.card_sum(key) && layout.card_sum_feature(key));
        assert!(!layout.card_feature(key, true));
        let stored: Layout = serde_json::from_value(serde_json::to_value(&layout).unwrap()).unwrap();
        assert_eq!(stored, layout);
        layout.set_card_sum(key, Some(CardSum::Footer));
        assert!(layout.card_sum(key) && !layout.card_sum_feature(key));
        layout.set_card_sum(key, None);
        assert!(!layout.card_sum(key));
        assert!(layout.card_sums.is_empty());
        layout.set_card_display(key, CardDisplay::Distribution);
        assert!(layout.card_sum(key));
        layout.set_card_sum(key, Some(CardSum::Disabled));
        let restored: Layout = serde_json::from_value(serde_json::to_value(&layout).unwrap()).unwrap();
        assert!(!restored.card_sum(key));
        assert_eq!(restored.card_sums.get(key), Some(&CardSum::Disabled));
    }

    #[test]
    fn a_chart_remembers_time_or_a_datapoint_on_its_horizontal_axis() {
        let curve = "chart:curve:1/1";
        let outdoor = Some("controller/1115");
        let mut layout = Layout::default();
        assert_eq!(layout.chart_x(curve, outdoor).as_deref(), outdoor);
        layout.set_chart_x(curve, outdoor, None);
        assert!(layout.changed());
        let saved = serde_json::to_value(&layout).unwrap();
        assert_eq!(saved["chart_x"][curve], serde_json::Value::Null);
        let mut restored: Layout = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.chart_x(curve, outdoor), None);
        restored.set_chart_x(curve, outdoor, outdoor.map(str::to_owned));
        assert!(!restored.changed());
        // An edited preset from a version with no axis selector was a time chart.
        restored.chart_series.insert(curve.into(), vec!["1/1/1001".into()]);
        assert_eq!(restored.chart_x(curve, outdoor), None);
        restored.set_chart_x(curve, outdoor, outdoor.map(str::to_owned));
        assert_eq!(restored.chart_x(curve, outdoor).as_deref(), outdoor);
    }

    #[test]
    fn f36_card_display_preferences_round_trip_with_legacy_defaults() {
        let mut layout: Layout = serde_json::from_value(serde_json::json!({
            "version": 2, "custom": {"custom:1": ["controller/1115"]}
        })).unwrap();
        assert_eq!(layout.card_display("outdoor"), CardDisplay::Values);
        assert_eq!(layout.card_display("custom:1"), CardDisplay::History);
        assert_eq!(layout.card_display("chart:circuit:1/2"), CardDisplay::History);
        assert!(layout.card_daily_extrema("outdoor"));
        assert!(layout.card_daily_extrema("custom:1"));
        assert!(layout.card_daily_extrema("hot_water"));
        assert!(layout.card_daily_extrema("cost"));
        assert!(!layout.changed());
        layout.set_card_display("custom:1", CardDisplay::Values);
        layout.set_card_display("outdoor", CardDisplay::History);
        layout.set_card_daily_extrema("outdoor", false);
        layout.set_card_daily_extrema("custom:1", false);
        let saved = serde_json::to_value(&layout).unwrap();
        assert_eq!(saved["display"]["outdoor"], "history");
        assert_eq!(saved["display"]["custom:1"], "values");
        assert_eq!(saved["daily_extrema"]["outdoor"], false);
        assert_eq!(layout.changes(), 4);
        let mut restored: Layout = serde_json::from_value(saved).unwrap();
        assert_eq!(restored, layout);
        assert!(!restored.reset().changed());
        restored.set_card_display("custom:1", CardDisplay::History);
        restored.set_card_display("outdoor", CardDisplay::Values);
        restored.set_card_daily_extrema("outdoor", true);
        assert!(!restored.card_daily_extrema("custom:1"));
        restored.set_card_daily_extrema("custom:1", true);
        let defaults = serde_json::to_value(&restored).unwrap();
        assert!(defaults.get("display").is_none() && defaults.get("daily_extrema").is_none());
        assert_eq!(restored.custom["custom:1"], ["controller/1115"]);
    }

    #[test]
    fn f32_legacy_charts_survive_loading_editing_and_reset() {
        let mut layout: Layout = serde_json::from_str(r#"{"version":1,"custom":{"custom:1":["1/1/1001"]},"order":{"custom":["custom:1"]},"visits":3,"chosen":true}"#).unwrap();
        assert_eq!(layout.custom["custom:1"], ["1/1/1001"]);
        assert!(layout.chart_groups.is_empty() && layout.chart_series.is_empty() && layout.titles.is_empty());
        layout.chart_groups.insert("custom:1".into(), "power".into());
        layout.titles.insert("custom:1".into(), "Vorlauf".into());
        layout.circuits.insert("1/1".into(), CircuitPreference { name: "Altbau".into(), role: CircuitRole::Building, ..Default::default() });
        layout.unit_names.insert("3/1".into(), "Speicher West".into());
        layout.labels.insert("1/1/1001".into(), "Vorlauf West".into());
        layout.chart_series.insert("custom:1".into(), vec!["controller/1115".into(), "3/1/4191".into()]);
        let round_trip: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(round_trip, layout);
        let reset = round_trip.reset();
        assert!(!reset.changed() && reset.chosen && reset.visits == 3);
        assert_eq!(reset.circuits["1/1"], layout.circuits["1/1"]);
        assert_eq!(reset.unit_names["3/1"], "Speicher West");
        assert_eq!(reset.labels, layout.labels);
    }

    #[test]
    fn row_based_layouts_migrate_to_one_order_without_losing_filtered_cards() {
        let mut layout: Layout = serde_json::from_value(serde_json::json!({
            "version": 2, "chart_groups": {"custom:1": "power"},
            "order": {"power": ["custom:1", "chart:power"], "now": ["hot_water", "outdoor"]}
        })).unwrap();
        let source = [
            ("now", vec!["outdoor".into(), "hot_water".into()]),
            ("power", vec!["chart:power".into()]), ("custom", vec!["custom:1".into()])
        ];
        let keys = ["outdoor", "hot_water", "chart:power", "custom:1"].map(String::from);
        assert_eq!(layout.dashboard_card_order(&keys, &source), ["hot_water", "outdoor", "custom:1", "chart:power"]);
        layout.set_dashboard_card_order(["custom:1", "hot_water", "outdoor"].map(String::from).to_vec());
        assert!(layout.chart_groups.is_empty());
        assert_eq!(layout.order.len(), 1);
        let reloaded: Layout = serde_json::from_value(serde_json::to_value(&layout).unwrap()).unwrap();
        assert_eq!(reloaded.dashboard_card_order(&keys, &source), ["custom:1", "hot_water", "outdoor", "chart:power"]);
        assert_eq!(reloaded.reset().dashboard_card_order(&keys, &source), keys);
    }

    #[test]
    fn a_default_card_hidden_before_the_first_move_keeps_its_rank_after_reload() {
        let defaults = ["outdoor", "cost", "hot_water", "grid"].map(String::from);
        let mut layout = Layout {
            known: defaults.to_vec(),
            hidden: vec!["cost".into()],
            ..Default::default()
        };
        layout.set_dashboard_card_order(["hot_water", "outdoor", "grid"].map(String::from).to_vec());
        let mut reloaded: Layout = serde_json::from_value(serde_json::to_value(&layout).unwrap()).unwrap();
        reloaded.hidden.clear();
        assert_eq!(reloaded.dashboard_card_order(&defaults, &[]), ["hot_water", "cost", "outdoor", "grid"]);
    }

    #[test]
    fn added_distributions_keep_their_positions_if_hidden_during_the_first_move() {
        let mut layout = Layout {
            known: ["outdoor", "hot_water"].map(String::from).to_vec(),
            added: ["chart:energy_day", "chart:cost_day", "custom:1"].map(String::from).to_vec(),
            ..Default::default()
        };
        let visible = ["hot_water", "outdoor", "custom:1"].map(String::from);
        let all = ["outdoor", "hot_water", "chart:energy_day", "chart:cost_day", "custom:1"].map(String::from);
        let ordered = ["hot_water", "outdoor", "chart:energy_day", "chart:cost_day", "custom:1"];
        layout.set_dashboard_card_order(visible.to_vec());
        assert_eq!(layout.order["dashboard"], ordered);
        let reloaded: Layout = serde_json::from_value(serde_json::to_value(layout).unwrap()).unwrap();
        assert_eq!(reloaded.dashboard_card_order(&visible, &[]), visible);
        assert_eq!(reloaded.dashboard_card_order(&all, &[]), ordered);
    }

    #[test]
    fn f36_profile_writes_finish_in_order_and_a_sign_out_discards_waiting_changes() {
        thread_local! {
            static WRITES: std::cell::RefCell<Vec<(Layout, Done)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        install(|_, next, done| WRITES.with(|calls| calls.borrow_mut().push((next.clone(), done))));
        loaded(Stored::default());
        let mut edit = Layout::default();
        edit.titles.insert("chart:outdoor".into(), "Morgen".into());
        commit(edit, |_| {});
        update_layout(|layout| { layout.circuits.insert("1/2".into(), CircuitPreference { name: "Hallenbad".into(), role: CircuitRole::Pool, ..Default::default() }); });
        assert_eq!(WRITES.with(|calls| calls.borrow().len()), 1);
        let (_, first) = WRITES.with(|calls| calls.borrow_mut().remove(0));
        first(Ok(()));
        let (combined, next) = WRITES.with(|calls| calls.borrow_mut().remove(0));
        assert_eq!(combined.titles["chart:outdoor"], "Morgen");
        assert_eq!(combined.circuits["1/2"].role, CircuitRole::Pool);
        update_layout(|layout| { layout.hidden.push("cost".into()); });
        forget();
        loaded(Stored::default());
        next(Ok(()));
        assert!(WRITES.with(|calls| calls.borrow().is_empty()));
        assert!(!layout().changed() && layout().circuits.is_empty());
        forget();
    }
}

impl Layout {
    fn default_chart_x<'a>(&self, key: &str, native: Option<&'a str>) -> Option<&'a str> {
        // Older edited presets used time when their series differed from the preset.
        if self.chart_series.contains_key(key) { None } else { native }
    }

    pub fn chart_x(&self, key: &str, native: Option<&str>) -> Option<String> {
        self.chart_x.get(key).cloned().unwrap_or_else(|| self.default_chart_x(key, native).map(str::to_owned))
    }

    pub fn set_chart_x(&mut self, key: &str, native: Option<&str>, x: Option<String>) {
        if x.as_deref() == self.default_chart_x(key, native) {
            self.chart_x.remove(key);
        } else {
            self.chart_x.insert(key.to_owned(), x);
        }
    }

    pub fn card_display(&self, key: &str) -> CardDisplay {
        self.display.get(key).copied().unwrap_or_else(|| CardDisplay::for_card(key))
    }

    pub fn set_card_display(&mut self, key: &str, display: CardDisplay) {
        if display == CardDisplay::for_card(key) {
            self.display.remove(key);
        } else {
            self.display.insert(key.to_owned(), display);
        }
    }

    pub fn card_daily_extrema(&self, key: &str) -> bool {
        self.daily_extrema.get(key).copied().unwrap_or(true)
    }

    pub fn set_card_daily_extrema(&mut self, key: &str, enabled: bool) {
        if enabled {
            self.daily_extrema.remove(key);
        } else {
            self.daily_extrema.insert(key.to_owned(), enabled);
        }
    }

    pub(crate) fn default_card_feature(key: &str, single: bool) -> bool {
        single || matches!(key, "outdoor" | "hot_water" | "cost" | "consumption") || key.starts_with("value:")
    }

    pub fn card_feature(&self, key: &str, single: bool) -> bool {
        self.feature_value.get(key).copied().unwrap_or_else(|| Self::default_card_feature(key, single))
    }

    pub fn set_card_feature(&mut self, key: &str, feature: Option<bool>) {
        if let Some(feature) = feature {
            self.feature_value.insert(key.to_owned(), feature);
        } else {
            self.feature_value.remove(key);
        }
    }

    pub fn card_feature_label(&self, key: &str) -> bool {
        self.feature_labels.get(key).copied().unwrap_or_default()
    }

    pub fn set_card_feature_label(&mut self, key: &str, visible: bool) {
        if visible {
            self.feature_labels.insert(key.to_owned(), true);
        } else {
            self.feature_labels.remove(key);
        }
    }

    fn card_sum_style(&self, key: &str) -> CardSum {
        self.card_sums.get(key).copied().unwrap_or_else(|| CardSum::for_display(self.card_display(key)))
    }

    pub fn card_sum(&self, key: &str) -> bool {
        self.card_sum_style(key) != CardSum::Disabled
    }

    pub fn card_sum_feature(&self, key: &str) -> bool {
        self.card_sum_style(key) == CardSum::Featured
    }

    pub fn set_card_sum(&mut self, key: &str, sum: Option<CardSum>) {
        if let Some(sum) = sum {
            self.card_sums.insert(key.to_owned(), sum);
        } else {
            self.card_sums.remove(key);
        }
        if sum == Some(CardSum::Featured) { self.set_card_feature(key, Some(false)); }
    }

    /// Place visible cards in the saved order. Version 1 and 2 profiles saved one order per row.
    pub fn dashboard_card_order(&self, shown: &[String], default_rows: &[(&str, Vec<String>)]) -> Vec<String> {
        let mut cards = shown.to_vec();
        if let Some(order) = self.order.get("dashboard") {
            let rank: BTreeMap<_, _> = order.iter().enumerate().map(|(i, card)| (card, i)).collect();
            cards.sort_by_key(|key| rank.get(key).copied().unwrap_or(usize::MAX));
        } else if !self.order.is_empty() || !self.chart_groups.is_empty() {
            let mut ranks = BTreeMap::new();
            for (row_index, (_, members)) in default_rows.iter().enumerate() {
                for card in members {
                    ranks.insert(card, row_index);
                }
            }
            for (card, target) in &self.chart_groups {
                if let Some(row_index) = default_rows.iter().position(|(row, _)| *row == target) {
                    ranks.insert(card, row_index);
                }
            }
            cards.sort_by_key(|key| {
                let row_index = ranks.get(key).copied().unwrap_or(usize::MAX);
                let position = default_rows.get(row_index).and_then(|(row, _)| self.order.get(*row))
                    .and_then(|items| items.iter().position(|item| item == key)).unwrap_or(usize::MAX);
                (row_index, position)
            });
        }
        cards
    }

    /// Preserve saved positions of cards currently unavailable or hidden on this display level.
    pub fn set_dashboard_card_order(&mut self, order: Vec<String>) {
        let mut previously: Vec<_> = self.order.get("dashboard").cloned().unwrap_or_else(|| {
            let mut keys = Vec::new();
            for row in ["now", "temperatures", "rooms", "power", "compressor", "curve", "states", "custom"] {
                if let Some(cards) = self.order.get(row) { keys.extend(cards.iter().cloned()); }
            }
            for card in self.chart_groups.keys() {
                if !keys.contains(card) { keys.push(card.clone()); }
            }
            if keys.is_empty() { self.known.clone() } else { keys }
        });
        for key in &self.added {
            if !previously.contains(key) { previously.push(key.clone()); }
        }
        let visible: std::collections::BTreeSet<_> = order.iter().collect();
        let mut next = order.iter();
        let mut merged = Vec::new();
        for key in &previously {
            if visible.contains(key) {
                if let Some(replacement) = next.next() { merged.push(replacement.clone()); }
            } else if !merged.contains(key) {
                merged.push(key.clone());
            }
        }
        merged.extend(next.cloned());
        self.order.clear();
        self.order.insert("dashboard".into(), merged);
        self.chart_groups.clear();
    }

    pub(crate) fn series_visible(&self, chart: &str, key: &str, default_off: bool) -> bool {
        let contains = |choices: &BTreeMap<String, Vec<String>>| choices.get(chart).is_some_and(|keys| keys.iter().any(|k| k == key));
        !contains(&self.series_off) && (!default_off || contains(&self.series_on))
    }

    pub(crate) fn set_series_visible(&mut self, chart: &str, key: &str, on: bool, default_off: bool) {
        for (choices, record) in [(&mut self.series_off, !on && !default_off), (&mut self.series_on, on && default_off)] {
            if let Some(keys) = choices.get_mut(chart) {
                keys.retain(|k| k != key);
                if keys.is_empty() { choices.remove(chart); }
            }
            if record {
                choices.entry(chart.to_owned()).or_default().push(key.to_owned());
            }
        }
    }

    /// The number of the user's own changes of the overview.
    pub fn changes(&self) -> usize {
        let series = |m: &BTreeMap<String, Vec<String>>| m.values().map(Vec::len).sum::<usize>();
        self.order.len() + self.size.len() + self.hidden.len() + self.added.len() + series(&self.series_off) + series(&self.series_on)
            + self.single.len() + self.references.len() + self.titles.len() + self.chart_series.len() + self.chart_groups.len()
            + self.display.len() + self.daily_extrema.len() + self.feature_value.len() + self.feature_labels.len()
            + self.card_sums.len() + self.chart_x.len()
    }

    /// Whether the user changed the overview at all.
    pub fn changed(&self) -> bool {
        self.changes() > 0
    }

    /// The layout without the changes of the overview; the level, the visits and the choice stay.
    pub fn reset(&self) -> Layout {
        Layout { version: LAYOUT_VERSION, visits: self.visits, chosen: self.chosen,
            circuits: self.circuits.clone(), unit_names: self.unit_names.clone(),
            labels: self.labels.clone(), ..Layout::default() }
    }
}

/// What the application loaded: whether its server keeps the view, the user, the level he chose
/// and his changes. `load_error` holds the reason where the server keeps views but its answer
/// failed: the page then shows the default, and no change is stored, so the stored view of the
/// user is never replaced by the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stored {
    pub on_server: bool,
    pub user: String,
    pub level: Option<Level>,
    pub layout: Layout,
    pub load_error: Option<String>,
}

/// Keeps save completion independent of the initiating component's lifetime.
pub type Done = Box<dyn FnOnce(Result<(), String>)>;

/// Stores a view and reports the outcome to `done`.
pub type Save = fn(level: Level, layout: &Layout, done: Done);

struct PendingWrite {
    level: Level,
    layout: Layout,
    finish: Done,
    immediate: bool,
}

/// The state of the stores of the view: whether one waits for its answer, and the reason the
/// latest one failed. A failed store keeps the change in effect on the page until sign-out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveState {
    pub pending: bool,
    pub error: Option<String>,
}

thread_local! {
    static STATE: ArcRwSignal<Option<Stored>> = ArcRwSignal::new(None);
    /// The level in effect apart from the layout, so a change of the overview leaves every view of
    /// the level alone.
    static LEVEL: ArcRwSignal<Level> = ArcRwSignal::new(Level::default());
    static SAVE: std::cell::Cell<Save> = std::cell::Cell::new(|_, _, done| done(Ok(())));
    static RELOAD: std::cell::Cell<fn()> = std::cell::Cell::new(|| {});
    static SAVING: ArcRwSignal<SaveState> = ArcRwSignal::new(SaveState::default());
    /// Counts the views this page loaded and forgot; an answer for an earlier one changes nothing.
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Counts the stores sent; only the answer of the latest one sets the save state.
    static SENT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static QUEUE: std::cell::RefCell<std::collections::VecDeque<PendingWrite>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    static INTENDED: std::cell::RefCell<Option<Layout>> = const { std::cell::RefCell::new(None) };
}

/// Installs the function that stores a changed view.
pub fn install(save: Save) {
    SAVE.with(|s| s.set(save));
}

/// Installs the function that loads the view again, for «Erneut versuchen» after a failed load.
pub fn install_reload(reload: fn()) {
    RELOAD.with(|r| r.set(reload));
}

fn generation() -> u64 {
    GENERATION.with(|g| g.get())
}

fn next_generation() {
    GENERATION.with(|g| g.set(g.get() + 1));
    QUEUE.with(|q| q.borrow_mut().clear());
    INTENDED.with(|v| v.replace(None));
    WRITING.with(|active| active.set(false));
    SAVING.with(|s| s.set(SaveState::default()));
}

fn write_next() {
    if WRITING.with(|active| active.get()) { return; }
    let Some(next) = QUEUE.with(|q| q.borrow_mut().pop_front()) else {
        INTENDED.with(|v| v.replace(None));
        return;
    };
    WRITING.with(|active| active.set(true));
    let started = generation();
    SAVE.with(|s| s.get())(next.level, &next.layout, Box::new(move |result| {
        if started != generation() { return; }
        (next.finish)(result);
        if started != generation() { return; }
        WRITING.with(|active| active.set(false));
        write_next();
    }));
}

/// Sends a view to the installed store; `applied` runs with its outcome while the view of this
/// call is still the view of the page. A store of a choice in effect (`noted`) reports its
/// failure in `SaveNote`; a stored edit reports it in its editor, and its success also ends an
/// earlier failure, since it stored the whole view.
fn send(level: Level, layout: &Layout, noted: bool, applied: impl FnOnce(&Result<(), String>) + 'static) {
    let started = generation();
    let number = noted.then(|| {
        SAVING.with(|s| s.update(|s| s.pending = true));
        SENT.with(|n| {
            n.set(n.get() + 1);
            n.get()
        })
    });
    let finish: Done = Box::new(move |result: Result<(), String>| {
        if generation() != started {
            return;
        }
        applied(&result);
        match number {
            Some(number) if SENT.with(|n| n.get()) == number => SAVING.with(|s| s.set(SaveState { pending: false, error: result.err() })),
            None if result.is_ok() => SAVING.with(|s| s.update(|s| s.error = None)),
            _ => {}
        }
    });
    INTENDED.with(|v| v.replace(Some(layout.clone())));
    QUEUE.with(|q| {
        let mut pending = q.borrow_mut();
        // Consecutive unsent personal choices are already merged in the latest snapshot.
        // An explicit edit keeps its completion callback and its place in the sequence.
        if noted && pending.back().is_some_and(|p| p.immediate) { pending.pop_back(); }
        pending.push_back(PendingWrite { level, layout: layout.clone(), finish, immediate: noted });
    });
    write_next();
}

/// The state of the stores of the view.
pub fn save_state() -> SaveState {
    SAVING.with(|s| s.get())
}

/// Stores the view in effect once more, after a failed store; after a failed load it loads the
/// view again.
pub fn retry() {
    if STATE.with(|s| s.with_untracked(|v| v.as_ref().is_some_and(|v| v.load_error.is_some()))) {
        RELOAD.with(|r| r.get())();
    } else {
        store(|_| {});
    }
}

/// Stores the layout of an edit; the view in effect changes only once it is stored, so a failed
/// save leaves the edit open with its draft. An answer that arrives after sign-out or after the
/// view of another sign-in was loaded changes nothing and reports nothing. `done` is a plain
/// closure for the same reason as `Done`.
pub fn commit(next: Layout, done: impl FnOnce(Result<(), String>) + 'static) {
    if let Some(reason) = STATE.with(|s| s.with_untracked(|v| v.as_ref().and_then(|v| v.load_error.clone()))) {
        done(Err(reason));
        return;
    }
    let level = level_untracked();
    let mut next = next;
    next.version = LAYOUT_VERSION;
    let applied = next.clone();
    let sent_before = SENT.with(|n| n.get());
    send(level, &next, false, move |result| {
        if result.is_ok() && SENT.with(|n| n.get()) == sent_before {
            STATE.with(|s| s.update(|v| {
                if let Some(v) = v.as_mut() {
                    v.layout = applied.clone();
                }
            }));
        }
        done(result.clone());
    });
}

/// Takes the view the application loaded; the board and the levels wait for it.
pub fn loaded(stored: Stored) {
    next_generation();
    LEVEL.with(|l| l.set(stored.level.unwrap_or_default()));
    STATE.with(|s| s.set(Some(stored)));
}

/// Forgets the view, at sign-out.
pub fn forget() {
    next_generation();
    STATE.with(|s| s.set(None));
    LEVEL.with(|l| l.set(Level::default()));
}

/// The loaded view; `None` until the application loaded it.
pub fn stored() -> Option<Stored> {
    STATE.with(|s| s.get())
}

/// The level in effect: the user's choice, else «Standard».
pub fn level() -> Level {
    LEVEL.with(|l| l.get())
}

pub fn level_untracked() -> Level {
    LEVEL.with(|l| l.get_untracked())
}

/// The user's changes of the overview.
pub fn layout() -> Layout {
    STATE.with(|s| s.with(|v| v.as_ref().map(|v| v.layout.clone()).unwrap_or_default()))
}

/// Applies a change to the loaded view and stores the result. Before the view is loaded nothing
/// changes; after a failed load the change applies on the page and is not stored.
fn store(change: impl FnOnce(&mut Stored)) {
    if STATE.with(|s| s.with_untracked(Option::is_none)) {
        return;
    }
    let saved = STATE.with(|s| {
        let mut out = None;
        s.update(|v| {
            let Some(view) = v.as_mut() else { return };
            if let Some(intended) = INTENDED.with(|next| next.borrow().clone()) { view.layout = intended; }
            change(view);
            view.layout.version = LAYOUT_VERSION;
            out = Some((view.level.unwrap_or_default(), view.layout.clone(), view.load_error.is_some()));
        });
        out
    });
    if let Some((level, layout, false)) = saved {
        // a choice made outside an edit stands at once; a failed store shows its reason with
        // «Erneut versuchen» (`SaveNote`)
        send(level, &layout, true, |_| {});
    }
}

/// Chooses a level; the changes of the overview stay and apply to the cards of the new level.
pub fn set_level(level: Level) {
    store(|v| {
        v.level = Some(level);
        v.layout.chosen = true;
    });
    LEVEL.with(|l| l.set(level));
}

/// Changes the overview and stores it.
pub fn update_layout(change: impl FnOnce(&mut Layout)) {
    store(|v| change(&mut v.layout));
}

/// Counts a visit of the overview while the user has not chosen a level, at most `until` times.
pub fn count_visit(until: u32) {
    let counting = STATE.with(|s| s.with_untracked(|v| v.as_ref().is_some_and(|v| !v.layout.chosen && v.layout.visits < until)));
    if counting {
        store(|v| v.layout.visits += 1);
    }
}

/// The view kept in this browser under `key`.
pub fn local_load(key: &str) -> Option<(Option<Level>, Layout)> {
    let storage = web_sys::window()?.local_storage().ok().flatten()?;
    let text = storage.get_item(key).ok().flatten()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let level = value.get("level").and_then(|l| l.as_str()).and_then(Level::parse);
    let layout = value.get("layout").cloned().and_then(|l| serde_json::from_value(l).ok()).unwrap_or_default();
    Some((level, layout))
}

/// Keeps the view in this browser under `key`; the error is the text `ui.view.browser_failed`
/// where the browser offers no storage or refuses the entry.
pub fn local_save(key: &str, level: Level, layout: &Layout) -> Result<(), String> {
    let refused = || crate::text::t("ui.view.browser_failed");
    let storage = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).ok_or_else(refused)?;
    let document = serde_json::json!({ "level": level.code(), "layout": layout });
    storage.set_item(key, &document.to_string()).map_err(|_| refused())
}

/// The line that names a failed load or store of the view, with «Erneut versuchen». It shows
/// nothing while every store succeeded.
#[component]
pub fn SaveNote() -> impl IntoView {
    let load_error = move || STATE.with(|s| s.with(|v| v.as_ref().and_then(|v| v.load_error.clone())));
    move || {
        let state = save_state();
        let text = match (load_error(), state.error) {
            (Some(reason), _) => crate::text::tf("ui.view.load_failed", &[("reason", reason)]),
            (None, Some(reason)) => crate::text::tf("ui.view.save_failed", &[("reason", reason)]),
            (None, None) => return None,
        };
        Some(view! {
            <p class="message error view-note" role="alert">
                {text}
                " "
                <button type="button" disabled=state.pending on:click=move |_| retry()>{crate::text::t("ui.view.retry")}</button>
            </p>
        })
    }
}

/// The choice of the level: three choices, each with its sentence (`ui.level.<code>_text`).
/// `compact` leaves the sentences out, for a menu. The radio of each level has the id
/// `<name>-<code>`. `labelled_by` names the id of a heading that labels the choices instead of
/// the legend «Darstellung», so a page with that heading does not repeat it. Without `on_change`
/// a choice applies at once through `set_level`.
///
/// Draft mode, for a page that saves the level with its other settings: `value` is the level the
/// choices show (the page's draft), and `on_change` receives the chosen level instead of
/// `set_level`. The level in effect changes only when the page applies its draft.
#[component]
pub fn LevelChoice(
    #[prop(optional)] compact: bool,
    name: &'static str,
    #[prop(optional)] labelled_by: Option<&'static str>,
    #[prop(optional, into)] value: Option<Signal<Level>>,
    #[prop(optional)] on_change: Option<Callback<Level>>,
) -> impl IntoView {
    let shown = move || value.map_or_else(level, |v| v.get());
    let legend = labelled_by.is_none().then(|| view! { <legend>{move || crate::text::t("ui.level.title")}</legend> });
    view! {
        <fieldset class="choices levels" data-compact=compact.to_string() aria-labelledby=labelled_by>
            {legend}
            {Level::ALL
                .into_iter()
                .map(|l| {
                    let choose = move |_: leptos::ev::Event| match on_change {
                        Some(change) => change.run(l),
                        None => set_level(l),
                    };
                    view! {
                        <label data-level=l.code()>
                            <input type="radio" id=format!("{name}-{}", l.code()) name=name value=l.code() prop:checked=move || shown() == l on:change=choose />
                            <span class="choice-name">{move || l.name()}</span>
                            {(!compact).then(|| view! { <span class="choice-text">{move || crate::text::t(&format!("ui.level.{}_text", l.code()))}</span> })}
                        </label>
                    }
                })
                .collect_view()}
        </fieldset>
    }
}
