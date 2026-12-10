//! Meanings stated by the installed circuit's device label. Numbers and personal names
//! never establish what a heating circuit serves.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircuitLabel { Building, Pool, HeatingCooling }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolControl {
    #[default]
    Auto,
    External,
    Internal,
}

impl PoolControl {
    pub fn is_auto(&self) -> bool { *self == Self::Auto }
}

/// Only a documented request/control qualifier identifies the regulator. An ordinary
/// pool label, a circuit number, or the bare word “external” leaves the choice open.
pub fn pool_control_label(label: &str) -> PoolControl {
    let label = label.to_lowercase();
    let words: Vec<_> = label.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    if words.iter().any(|word| negated(word)) { return PoolControl::Auto }
    let mut mode = PoolControl::Auto;
    for pair in words.windows(2) {
        let qualifier = |word: &str| match word {
            "extern" | "externe" | "externer" | "external" | "esterna" | "esterno" => PoolControl::External,
            "intern" | "interne" | "interner" | "internal" | "interna" | "interno" => PoolControl::Internal,
            _ => PoolControl::Auto,
        };
        let control = |word: &str| matches!(word, "anforderung" | "ansteuerung" | "regelung" | "geregelt" | "request" | "demand" | "control" | "demande" | "régulation" | "richiesta" | "regolazione");
        let candidate = if control(pair[0]) { qualifier(pair[1]) } else if control(pair[1]) { qualifier(pair[0]) } else { PoolControl::Auto };
        if candidate == PoolControl::Auto { continue }
        if mode != PoolControl::Auto && mode != candidate { return PoolControl::Auto }
        mode = candidate;
    }
    mode
}

fn negated(word: &str) -> bool {
    matches!(word, "ohne" | "kein" | "keine" | "keinen" | "nicht" | "no" | "not" | "sans" | "senza")
}

pub fn circuit_label(label: &str) -> Option<CircuitLabel> {
    use CircuitLabel::*;
    let label = label.to_lowercase();
    let words: Vec<_> = label.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let mut building = false;
    let mut pool = false;
    for &word in &words {
        match word {
            word if negated(word) => return None,
            "haus" | "gebäude" | "wohnung" | "house" | "building" | "maison" | "bâtiment" | "casa" | "edificio" => building = true,
            "pool" | "schwimmbad" | "hallenbad" | "freibad" | "schwimmbecken" | "schwimmbadheizung" | "piscine" | "piscina" => pool = true,
            _ => {}
        }
    }
    match (building, pool) {
        (true, false) => Some(Building),
        (false, true) => Some(Pool),
        (false, false) if words.windows(2).any(|pair| matches!(pair, ["heizen","kühlen"] | ["heating","cooling"] | ["chauffage","refroidissement"] | ["riscaldamento","raffrescamento"])) => Some(HeatingCooling),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_control_follows_an_unambiguous_controller_description() {
        for label in ["50: Pool Anforderung extern", "Piscine demande externe", "Piscina richiesta esterna"] {
            assert_eq!(pool_control_label(label), PoolControl::External);
        }
        assert_eq!(pool_control_label("Hallenbad interne Regelung"), PoolControl::Internal);
        for label in ["Pool", "ohne externe Anforderung", "external demand / internal control"] {
            assert_eq!(pool_control_label(label), PoolControl::Auto);
        }
    }
}
