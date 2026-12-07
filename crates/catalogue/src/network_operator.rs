//! Source-backed operator guidance, selected from the tariff currently in effect.

use crate::energy::{EnergySettings, zurich};
use crate::tariffs::sheets;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub label: String,
    pub href: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Operator {
    id: String,
    utility: String,
    announced_shutdown: String,
    before_notice: String,
    after_notice: String,
    sources: Vec<Source>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperatorContext {
    pub id: String,
    pub utility: String,
    pub announced_shutdown: String,
    pub notice: String,
    pub sources: Vec<Source>,
    pub source: String,
}

fn operators() -> &'static [Operator] {
    static DATA: OnceLock<Vec<Operator>> = OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/network-operators.json"))).expect("embedded operator profiles are JSON"))
}

fn unique_utility<'a>(utilities: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut utilities = utilities.collect::<BTreeSet<_>>().into_iter();
    let utility = utilities.next()?;
    utilities.next().is_none().then_some(utility)
}

/// An unambiguous current tariff identifies its operator; manual or future-only tariffs do not.
pub fn current(settings: &EnergySettings, day: i64) -> Option<OperatorContext> {
    let period = settings.periods.iter().filter_map(|period| {
        zurich::parse_date(&period.valid_from).filter(|from| *from <= day).map(|from| (from, period))
    }).max_by_key(|(from, _)| *from)?.1;
    let choice = period.template.as_ref()?;
    let (sheet, _) = choice.found()?;
    if !choice.utility.is_empty() && choice.utility != sheet.utility {
        return None;
    }
    let utility = unique_utility(sheets().iter()
        .filter(|candidate| candidate.city == choice.city && candidate.tariff_profile == choice.tariff && candidate.products().any(|product| product.name == choice.product))
        .map(|candidate| candidate.utility.as_str()))?;
    if utility != sheet.utility {
        return None;
    }
    let mut matched = operators().iter().filter(|operator| operator.utility == sheet.utility);
    let operator = matched.next()?;
    if matched.next().is_some() {
        return None;
    }
    let shutdown = zurich::parse_date(&operator.announced_shutdown)?;
    Some(OperatorContext {
        id: operator.id.clone(),
        utility: operator.utility.clone(),
        announced_shutdown: operator.announced_shutdown.clone(),
        notice: if day < shutdown { operator.before_notice.clone() } else { operator.after_notice.clone() },
        sources: operator.sources.clone(),
        source: "selected_tariff".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::{FeeAllocation, TariffPeriod};
    use crate::tariffs::{TemplateChoice, apply};

    fn settings() -> EnergySettings {
        let sheet = sheets().iter().find(|sheet| sheet.utility == "Stadtwerk Winterthur" && sheet.products().any(|product| product.name == "KlimaBronze")).unwrap();
        let choice = TemplateChoice { utility: sheet.utility.clone(), tariff: sheet.tariff_profile.clone(), product: "KlimaBronze".into(), ..TemplateChoice::city(&sheet.city) };
        let mut period = TariffPeriod {
            valid_from: "2026-01-01".into(), name: String::new(), time_of_use: false, components: Vec::new(),
            high_windows: Vec::new(), low_dates: Vec::new(), fees: Vec::new(), vat_included: true, vat_percent: 8.1,
            template: None, format: crate::energy::PERIOD_FORMAT, date_proposed: false,
        };
        apply(&mut period, &choice).unwrap();
        EnergySettings { periods: vec![period], fee_allocation: FeeAllocation::Energy, ..EnergySettings::default() }
    }

    #[test]
    fn f35_the_current_tariff_selects_published_guidance_before_and_from_the_announced_date() {
        let settings = settings();
        for (date, notice) in [("2026-12-04", "operator.winterthur_before"), ("2027-12-31", "operator.winterthur_before"), ("2028-01-01", "operator.winterthur_after"), ("2029-06-01", "operator.winterthur_after")] {
            let context = current(&settings, zurich::parse_date(date).unwrap()).unwrap();
            assert_eq!((context.id.as_str(), context.source.as_str(), context.notice.as_str()), ("stadtwerk_winterthur", "selected_tariff", notice));
            assert_eq!(context.announced_shutdown, "2028-01-01");
            assert_eq!(context.sources.len(), 2);
            assert!(context.sources.iter().all(|source| source.href.starts_with("https://stadtwerk.winterthur.ch/")));
        }
    }

    #[test]
    fn f35_future_manual_mismatched_and_ambiguous_tariffs_supply_no_operator_claim() {
        let today = zurich::parse_date("2026-12-04").unwrap();
        let mut settings = settings();
        settings.periods[0].valid_from = "2027-01-01".into();
        assert_eq!(current(&settings, today), None);
        settings.periods[0].valid_from = "2026-01-01".into();
        let mut future = settings.periods[0].clone();
        future.valid_from = "2027-01-01".into();
        future.template = None;
        settings.periods.push(future);
        assert!(current(&settings, today).is_some(), "a future tariff does not replace the current template");
        settings.periods.pop();
        let mut manual = settings.periods[0].clone();
        manual.valid_from = "2026-12-01".into();
        manual.template = None;
        settings.periods.push(manual);
        assert_eq!(current(&settings, today), None, "the active manual tariff wins over an older known template");
        settings.periods.pop();
        settings.periods[0].template.as_mut().unwrap().utility = "Another operator".into();
        assert_eq!(current(&settings, today), None);
        assert_eq!(unique_utility(["first", "second"].into_iter()), None);
        assert_eq!(unique_utility(["first", "first"].into_iter()), Some("first"));
        let other = sheets().iter().find(|sheet| sheet.utility != "Stadtwerk Winterthur" && sheet.products().next().is_some()).unwrap();
        settings.periods[0].template = Some(TemplateChoice { utility: other.utility.clone(), tariff: other.tariff_profile.clone(), product: other.products().next().unwrap().name.clone(), ..TemplateChoice::city(&other.city) });
        assert_eq!(current(&settings, today), None, "another provider has no Winterthur guidance");
        assert_eq!(current(&EnergySettings::default(), today), None);
    }
}
