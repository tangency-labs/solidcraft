//! A kernel case's expected measure, a volume or an area (`expected.json`'s `volume_mm3` and
//! `area_mm2`), and the rule a measured value meets it by. SolidCraft's kernel rig
//! (`solidcraft-cli kernel-cases`) and solidcore's replay of its corpus
//! (`solidcore-ops/tests/kernel_cases.rs`) both grade with [`ExpectedMeasure::admits`], so a case
//! passes or fails on the same rule in either.

use serde::{Deserialize, Serialize};

/// The relative tolerance a measure is graded with when a case states none (`tolerance.rel`).
pub const DEFAULT_REL: f64 = 1e-3;

/// The relative accuracy SolidCraft's rig and solidcore's replay measure a volume or an area at:
/// the finest the kernel's integration takes (SMLib's mass properties and solidcore-ops'
/// `Body::mass_properties` clamp below it).
pub const MEASURE_ACCURACY: f64 = 1e-8;

/// What a case expects of a measure: a value, or an inclusive range `[min, max]` where analysis
/// only bounds it (a cut removes at most its tool's volume). Written in a case as a number or a
/// two-number list.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ExpectedMeasure {
    /// The value, graded within a relative tolerance.
    Value(f64),
    /// The least and the greatest value, both included, not widened by the tolerance.
    Range([f64; 2]),
}

impl ExpectedMeasure {
    /// Whether `got`, measured at the relative accuracy `accuracy`, meets this at the relative
    /// tolerance `rel`: within `rel + accuracy` times the expected value's size, taken as at least
    /// 1 so that a value near 0 (a sheet's volume) is graded to `rel + accuracy` itself; or inside
    /// the range, its ends included. The result's true measure is within `rel` of the value, and
    /// the measurement within `accuracy` of the true measure, so `got` is within their sum: a
    /// tolerance as fine as the measurement still admits an exact result. A `got` that is not
    /// finite meets nothing, and a range whose ends are out of order holds nothing.
    #[must_use]
    pub fn admits(self, got: f64, rel: f64, accuracy: f64) -> bool {
        if !got.is_finite() {
            return false;
        }
        match self {
            Self::Value(want) => (got - want).abs() <= (rel + accuracy) * want.abs().max(1.0),
            Self::Range([lo, hi]) => lo <= got && got <= hi,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_REL, ExpectedMeasure, MEASURE_ACCURACY};

    /// A value is met within `rel` (and the measurement's accuracy) of its size: 5200 mm² at
    /// 1e-3 takes 5194.8 to 5205.2.
    #[test]
    fn a_value_is_met_within_its_relative_tolerance() {
        let w = ExpectedMeasure::Value(5200.0);
        let a = MEASURE_ACCURACY;
        assert!(w.admits(5200.0, DEFAULT_REL, a));
        assert!(w.admits(5205.2, DEFAULT_REL, a) && w.admits(5194.8, DEFAULT_REL, a));
        assert!(!w.admits(5205.3, DEFAULT_REL, a) && !w.admits(5194.7, DEFAULT_REL, a));
        // the same sheet 4 mm short of 5 on each of its two 40 mm high walls: 5520 against 5600
        assert!(!ExpectedMeasure::Value(5600.0).admits(5520.0, DEFAULT_REL, a));
    }

    /// A tolerance as fine as the measurement still admits an exact result: an exact 1e4 mm²
    /// measured 5e-9 off (within the 1e-8 accuracy) meets a value graded at 1e-9, which alone
    /// would take only 1e-5 mm²; 2e-8 off is past both.
    #[test]
    fn the_measurements_accuracy_is_added_to_the_tolerance() {
        let w = ExpectedMeasure::Value(1e4);
        assert!(w.admits(1e4 * (1.0 + 5e-9), 1e-9, MEASURE_ACCURACY));
        assert!(!w.admits(1e4 * (1.0 + 5e-9), 1e-9, 0.0));
        assert!(!w.admits(1e4 * (1.0 + 2e-8), 1e-9, MEASURE_ACCURACY));
    }

    /// A value near 0 is graded to `rel` itself: a sheet's volume 0 takes up to 1e-3.
    #[test]
    fn a_value_near_zero_is_graded_absolutely() {
        let w = ExpectedMeasure::Value(0.0);
        assert!(w.admits(1e-3, DEFAULT_REL, 0.0) && w.admits(-1e-3, DEFAULT_REL, 0.0));
        assert!(!w.admits(1.1e-3, DEFAULT_REL, MEASURE_ACCURACY));
    }

    /// A range holds both its ends and nothing past them, whatever the tolerance and accuracy.
    #[test]
    fn a_range_holds_its_ends_and_is_not_widened() {
        let r = ExpectedMeasure::Range([22500.0, 24000.0]);
        assert!(r.admits(22500.0, 0.0, 0.0) && r.admits(24000.0, 0.0, 0.0));
        assert!(r.admits(23000.0, 0.0, 0.0));
        assert!(!r.admits(22499.9, 1.0, 1.0) && !r.admits(24000.1, 1.0, 1.0));
        assert!(
            !ExpectedMeasure::Range([2.0, 1.0]).admits(1.5, 1.0, 1.0),
            "ends out of order"
        );
    }

    /// A measure that is not finite meets no expectation.
    #[test]
    fn a_measure_that_is_not_finite_meets_nothing() {
        for got in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!ExpectedMeasure::Value(1.0).admits(got, f64::INFINITY, 0.0));
            let all = ExpectedMeasure::Range([f64::NEG_INFINITY, f64::INFINITY]);
            assert!(!all.admits(got, 0.0, 0.0));
        }
    }

    /// A case writes a value as a number and a range as two numbers; one number in a list, or
    /// three, is neither.
    #[test]
    fn a_case_writes_a_value_or_a_two_number_range() {
        let read = |s: &str| serde_json::from_str::<ExpectedMeasure>(s);
        assert_eq!(read("5200.0").unwrap(), ExpectedMeasure::Value(5200.0));
        assert_eq!(read("5200").unwrap(), ExpectedMeasure::Value(5200.0));
        assert_eq!(
            read("[1.0, 2.0]").unwrap(),
            ExpectedMeasure::Range([1.0, 2.0])
        );
        for bad in ["[1.0]", "[1.0, 2.0, 3.0]", "\"5200\"", "null", "{}"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
