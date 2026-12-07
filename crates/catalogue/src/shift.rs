//! The shift of the room temperature setpoint of a heating/cooling circuit, which the quick
//! control on the page «Raumtemperatur» moves down or up one step at a time.

use crate::{Catalogue, Datapoint, Unit, UnitKind};

/// «Raumtemperatur SOLL Heizen Verschiebung», in K, added to the room setpoint for heating 5201.
pub const HEATING: u32 = 5203;
/// «Raumtemperatur SOLL Kühlen Verschiebung», in K, added to the room setpoint for cooling 5202.
pub const COOLING: u32 = 5204;
/// The shifts in the order the quick control shows them.
pub const DATAPOINTS: [u32; 2] = [HEATING, COOLING];
/// The document gives no step for 5203 and 5204; the manufacturer's app moves them in half kelvins.
pub const STEP: f64 = 0.5;

/// The shift datapoint `id` of a circuit; `None` for another unit or another datapoint.
pub fn datapoint(unit: Unit, id: u32) -> Option<&'static Datapoint> {
    if unit.kind() != UnitKind::Circuit || !DATAPOINTS.contains(&id) {
        return None;
    }
    Catalogue::embedded().find(unit, id)
}

/// The value `steps` steps of `STEP` away from `value`, inside the documented range. A value
/// between two steps, set on the panel of the device, moves to the next step in the direction
/// asked; zero steps round it to the nearest one.
pub fn stepped(dp: &Datapoint, value: f64, steps: i32) -> f64 {
    let position = value / STEP;
    let start = match steps.signum() {
        1 => (position + 1e-9).floor(),
        -1 => (position - 1e-9).ceil(),
        _ => position.round(),
    };
    let target = ((start + f64::from(steps)) * STEP)
        .clamp(dp.min.unwrap_or(f64::NEG_INFINITY), dp.max.unwrap_or(f64::INFINITY));
    // −0.0 would reach the device as «-0.0»
    if target == 0.0 { 0.0 } else { target }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Refusal, validate};
    use serde_json::json;

    #[test]
    fn every_circuit_has_both_shifts_in_kelvin_without_scale() {
        for instance in 1..=3 {
            let unit = Unit::sub(1, instance);
            for id in DATAPOINTS {
                let dp = datapoint(unit, id).unwrap_or_else(|| panic!("{} {id}", unit.key()));
                assert!(dp.writable(), "{id} is writable");
                assert_eq!((dp.unit.as_deref(), dp.min, dp.max, dp.scale), (Some("K"), Some(-5.0), Some(5.0), None), "{id}");
            }
        }
        assert!(datapoint(Unit::sub(2, 1), HEATING).is_none(), "the heating buffer has no shift");
        assert!(datapoint(Unit::Controller, HEATING).is_none());
        assert!(datapoint(Unit::sub(1, 1), 5201).is_none(), "the room setpoint itself is no shift");
    }

    #[test]
    fn a_step_moves_half_a_kelvin_and_stops_at_the_documented_range() {
        let dp = datapoint(Unit::sub(1, 1), HEATING).unwrap();
        assert_eq!(stepped(dp, 0.0, 1), 0.5);
        assert_eq!(stepped(dp, 0.0, -1), -0.5);
        assert_eq!(stepped(dp, 1.5, 2), 2.5);
        assert_eq!(stepped(dp, 4.5, 1), 5.0);
        assert_eq!(stepped(dp, 5.0, 1), 5.0, "the maximum stays");
        assert_eq!(stepped(dp, -5.0, -1), -5.0, "the minimum stays");
        assert_eq!(stepped(dp, -4.8, -3), -5.0);
        // a value set on the panel between two steps moves to the next step in the direction asked
        assert_eq!(stepped(dp, 0.3, 1), 0.5);
        assert_eq!(stepped(dp, 0.3, -1), 0.0);
        assert_eq!(stepped(dp, -0.3, -1), -0.5);
        assert_eq!(stepped(dp, -0.3, 1), 0.0);
        assert_eq!(stepped(dp, 0.3, 0), 0.5);
        assert!(stepped(dp, -0.2, 0).is_sign_positive(), "no negative zero reaches the device");
        assert!(stepped(dp, 0.5, -1).is_sign_positive());
    }

    #[test]
    fn a_stepped_value_is_sent_in_kelvin_as_it_is_and_the_range_is_checked_again() {
        let dp = datapoint(Unit::sub(1, 2), COOLING).unwrap();
        // no scale: the number the user sees is the number the device receives
        assert_eq!(validate(dp, &json!(stepped(dp, 0.0, 3))), Ok(json!(1.5)));
        assert_eq!(validate(dp, &json!(stepped(dp, 0.0, -10))), Ok(json!(-5.0)));
        assert_eq!(validate(dp, &json!(5.5)), Err(Refusal::AboveMaximum { max: 5.0 }));
        assert_eq!(validate(dp, &json!(-5.5)), Err(Refusal::BelowMinimum { min: -5.0 }));
        assert_eq!(validate(dp, &json!("1")), Err(Refusal::WrongType { expected: crate::DataType::Decimal }));
    }
}
