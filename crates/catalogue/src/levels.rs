//! The display levels of the interface and the level from which a writable datapoint may be
//! changed. The classes are data (`levels.json`): user setpoints from «Einsteiger» on, specialist
//! parameters in «Profi» only, every other writable datapoint from «Standard» on.

use crate::{Datapoint, Unit, UnitKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The classes as stored beside the catalogue.
pub const SOURCE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/levels.json"));

/// A display level, from the fewest to the most details.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Beginner,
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
}

#[derive(Deserialize)]
struct Classes {
    user: BTreeMap<UnitKind, Vec<u32>>,
    expert: BTreeMap<UnitKind, Vec<u32>>,
}

fn classes() -> &'static Classes {
    static CLASSES: OnceLock<Classes> = OnceLock::new();
    CLASSES.get_or_init(|| serde_json::from_str(SOURCE).expect("levels.json is valid"))
}

/// The lowest level from which the datapoint may be changed; `None` for a read-only datapoint.
pub fn write_level(unit: Unit, dp: &Datapoint) -> Option<Level> {
    if !dp.writable() {
        return None;
    }
    let listed = |class: &BTreeMap<UnitKind, Vec<u32>>| class.get(&unit.kind()).is_some_and(|ids| ids.contains(&dp.id));
    let classes = classes();
    Some(if listed(&classes.user) {
        Level::Beginner
    } else if listed(&classes.expert) {
        Level::Expert
    } else {
        Level::Standard
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Catalogue;

    #[test]
    fn every_listed_datapoint_is_writable_on_its_kind() {
        let catalogue = Catalogue::embedded();
        for class in [&classes().user, &classes().expert] {
            for (kind, ids) in class {
                for id in ids {
                    let found = catalogue.datapoints.iter().any(|dp| dp.id == *id && dp.writable() && {
                        let unit = match dp.subsystem {
                            None => Unit::Controller,
                            Some(s) => Unit::sub(s, 1),
                        };
                        unit.kind() == *kind
                    });
                    assert!(found, "{kind:?} {id} is no writable datapoint of its kind");
                }
            }
        }
    }

    #[test]
    fn setpoints_for_everyone_specialist_parameters_for_experts() {
        let catalogue = Catalogue::embedded();
        let circuit = Unit::sub(1, 1);
        let level = |unit: Unit, id: u32| write_level(unit, catalogue.find(unit, id).expect("datapoint"));
        assert_eq!(level(circuit, 5201), Some(Level::Beginner));
        assert_eq!(level(circuit, 5004), Some(Level::Beginner));
        assert_eq!(level(circuit, 5222), Some(Level::Expert));
        // the manufacturer document gives 5224, the maximum flow temperature, as read-only
        assert_eq!(level(circuit, 5224), None);
        assert_eq!(level(Unit::Controller, 2052), Some(Level::Expert));
        assert_eq!(level(Unit::Controller, 2702), Some(Level::Expert));
        assert_eq!(level(circuit, 5206), Some(Level::Standard));
        assert_eq!(level(circuit, 1001), None);
        assert_eq!(Level::parse("expert"), Some(Level::Expert));
        assert_eq!(Level::parse("guru"), None);
        assert!(Level::Beginner < Level::Standard && Level::Standard < Level::Expert);
    }
}
