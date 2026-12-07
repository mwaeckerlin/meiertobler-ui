//! Meanings stated by the installed circuit's device label. Numbers and personal names
//! never establish what a heating circuit serves.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CircuitLabel { Building, Pool, HeatingCooling }

pub fn circuit_label(label: &str) -> Option<CircuitLabel> {
    use CircuitLabel::*;
    let label = label.to_lowercase();
    let words: Vec<_> = label.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let mut building = false;
    let mut pool = false;
    for &word in &words {
        match word {
            "ohne" | "kein" | "keine" | "keinen" | "nicht" | "no" | "not" | "sans" | "senza" => return None,
            "haus" | "gebäude" | "wohnung" | "house" | "building" | "maison" | "bâtiment" | "casa" | "edificio" => building = true,
            "pool" | "schwimmbad" | "schwimmbadheizung" | "piscine" | "piscina" => pool = true,
            _ => {}
        }
    }
    match (building, pool) {
        (true, false) => Some(Building),
        (false, true) => Some(Pool),
        (false, false) if matches!(words.as_slice(), ["heizen","kühlen"] | ["heating","cooling"] | ["chauffage","refroidissement"] | ["riscaldamento","raffrescamento"]) => Some(HeatingCooling),
        _ => None,
    }
}
