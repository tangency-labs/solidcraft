//! Textbook strength of two round machine parts, from plain numbers: a shaft of one round section
//! on two supports under a load across it and a torque, and a plain bushing under a load.
//!
//! Lengths are in mm, forces in N, moments in N·mm and stresses in N/mm². The shaft is a
//! straight elastic beam (statics, bending `M·r/I`, torsion of a round bar `T·r/J`), the bushing's
//! load spreads evenly over its projected area. Sizes that make no part, and results that are no
//! finite number, give `None`.

use std::f64::consts::PI;

/// A round section, solid or with a round bore on the same axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundSection {
    outer: f64,
    inner: f64,
}

impl RoundSection {
    /// The section of `outer` diameter with a bore of `inner` diameter (0: solid). `None` unless
    /// the bore is smaller.
    #[must_use]
    pub fn new(outer: f64, inner: f64) -> Option<Self> {
        (outer.is_finite() && inner >= 0.0 && inner < outer).then_some(Self { outer, inner })
    }

    /// The second moment of area about a diameter, `I = π(D⁴ − d⁴)/64`, mm⁴.
    #[must_use]
    pub fn second_moment(&self) -> f64 {
        // As a product, so that a thin wall keeps its digits.
        let (d, b) = (self.outer, self.inner);
        PI / 64.0 * (d * d + b * b) * (d + b) * (d - b)
    }

    /// The polar second moment of area, `J = 2I`, mm⁴.
    #[must_use]
    pub fn polar_moment(&self) -> f64 {
        2.0 * self.second_moment()
    }

    /// The bending stress at the outside under a bending moment, `|M|·(D/2)/I`.
    #[must_use]
    pub fn bending_stress(&self, moment: f64) -> Option<f64> {
        finite(moment.abs() * (self.outer / 2.0) / self.second_moment())
    }

    /// The shear stress at the outside under a torque, `|T|·(D/2)/J`.
    #[must_use]
    pub fn torsion_stress(&self, torque: f64) -> Option<f64> {
        finite(torque.abs() * (self.outer / 2.0) / self.polar_moment())
    }
}

/// How a shaft on two supports carries a load across it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TwoSupports {
    /// What each support puts against the load, in the order the supports are given: positive
    /// against a positive load. One is negative when the load is beyond the other support.
    pub reactions: [f64; 2],
    /// The bending moment of the greatest size, with its sign: positive where a positive load
    /// between the supports bends the shaft, negative beyond a support.
    pub moment: f64,
    /// Where that moment is along the shaft. `None` when nothing bends it.
    pub at: Option<f64>,
}

/// The reactions and the greatest bending moment of a shaft on `supports` with one `force` across
/// it `at` a place, all along one axis; the load may lie between the supports or beyond one.
/// `None` when the supports are at one place.
#[must_use]
pub fn load_on_two_supports(supports: [f64; 2], at: f64, force: f64) -> Option<TwoSupports> {
    let [a, b] = supports;
    let (low, high) = (a.min(b), a.max(b));
    // Moments about each support in turn.
    let reactions = [
        finite(force * ((b - at) / (b - a)))?,
        finite(force * ((at - a) / (b - a)))?,
    ];
    let (arm, place) = if at < low {
        (at - low, low)
    } else if at > high {
        (high - at, high)
    } else {
        ((at - low) * ((high - at) / (high - low)), at)
    };
    let moment = finite(force * arm)?;
    Some(TwoSupports {
        reactions,
        moment,
        at: (moment != 0.0).then_some(place),
    })
}

/// How a bending stress and a shear stress at one point are taken as one stress to compare with
/// a tension test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StressHypothesis {
    /// The energy of the change of shape (von Mises): `√(σ² + 3τ²)`.
    DistortionEnergy,
    /// The greatest shear stress (Tresca): `√(σ² + 4τ²)`.
    MaximumShear,
}

/// The equivalent stress of a bending stress and a shear stress at one point.
#[must_use]
pub fn equivalent_stress(bending: f64, shear: f64, hypothesis: StressHypothesis) -> Option<f64> {
    let factor = match hypothesis {
        StressHypothesis::DistortionEnergy => 3.0,
        StressHypothesis::MaximumShear => 4.0,
    };
    finite((bending * bending + factor * shear * shear).sqrt())
}

/// The diameter and length of a round part of `radius` that reaches over `along` its axis.
#[must_use]
pub fn round_sizes(radius: f64, along: [f64; 2]) -> Option<[f64; 2]> {
    let [from, to] = along;
    Some([finite(2.0 * radius)?, finite((to - from).abs())?])
}

/// The area a bushing shows its load, `d·l`.
#[must_use]
pub fn projected_area(diameter: f64, length: f64) -> Option<f64> {
    if diameter > 0.0 && length > 0.0 {
        finite(diameter * length)
    } else {
        None
    }
}

/// The mean pressure of a load across a bushing on its [`projected_area`], `|F|/(d·l)`.
#[must_use]
pub fn projected_pressure(force: f64, diameter: f64, length: f64) -> Option<f64> {
    projected_area(diameter, length).and_then(|_| finite(force.abs() / diameter / length))
}

/// How much of the whole cylinder of `diameter` and `length` a face of this `area` covers: 1 for
/// one that runs all the way round between two square ends.
#[must_use]
pub fn share_of_cylinder(area: f64, diameter: f64, length: f64) -> Option<f64> {
    if diameter > 0.0 && length > 0.0 {
        finite(area / (PI * diameter * length))
    } else {
        None
    }
}

/// How fast a journal of `diameter` slides in its bushing at `rpm` turns a minute, either way
/// round, `π·d·n`, in m/s.
#[must_use]
pub fn sliding_speed(diameter: f64, rpm: f64) -> Option<f64> {
    if diameter > 0.0 {
        finite(PI * (diameter / 1000.0) * (rpm.abs() / 60.0))
    } else {
        None
    }
}

/// How many hours a number of revolutions takes at `rpm` turns a minute. `None` at a standstill:
/// no time gives any.
#[must_use]
pub fn running_hours(revolutions: f64, rpm: f64) -> Option<f64> {
    if rpm == 0.0 {
        None
    } else {
        finite(revolutions / rpm.abs() / 60.0)
    }
}

/// `x`, without the sign of a zero, if it is a finite number.
fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x + 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: Option<f64>, want: f64) {
        let got = got.expect("a value");
        assert!(
            (got - want).abs() <= 1e-12 * want.abs().max(1.0),
            "{got} is not {want}"
        );
    }

    /// By hand: 1000 N in the middle of 200 mm gives 500 N each and 500 N · 100 mm; at 50 mm the
    /// near support takes three quarters and the moment is 750 N · 50 mm.
    #[test]
    fn a_load_between_the_supports_is_shared_by_its_distances() {
        let middle = load_on_two_supports([0.0, 200.0], 100.0, 1000.0).unwrap();
        assert_eq!(
            middle,
            TwoSupports {
                reactions: [500.0, 500.0],
                moment: 50_000.0,
                at: Some(100.0)
            }
        );
        let near = load_on_two_supports([0.0, 200.0], 50.0, 1000.0).unwrap();
        assert_eq!(
            near,
            TwoSupports {
                reactions: [750.0, 250.0],
                moment: 37_500.0,
                at: Some(50.0)
            }
        );
        // From another zero, and with the supports the other way round.
        let moved = load_on_two_supports([330.0, 130.0], 180.0, 1000.0).unwrap();
        assert_eq!(
            moved,
            TwoSupports {
                reactions: [250.0, 750.0],
                moment: 37_500.0,
                at: Some(180.0)
            }
        );
    }

    #[test]
    fn a_reversed_load_reverses_everything() {
        for at in [-40.0, 50.0, 100.0, 260.0] {
            let one = load_on_two_supports([0.0, 200.0], at, 800.0).unwrap();
            let other = load_on_two_supports([0.0, 200.0], at, -800.0).unwrap();
            assert_eq!(other.reactions, one.reactions.map(|r| -r));
            assert_eq!((other.moment, other.at), (-one.moment, one.at));
        }
    }

    /// By hand: 1000 N 50 mm beyond the second of two supports 200 mm apart lifts the first with
    /// 250 N, puts 1250 N on the second and bends the shaft there with 1000 N · 50 mm.
    #[test]
    fn a_load_beyond_a_support_lifts_the_other() {
        let after = load_on_two_supports([0.0, 200.0], 250.0, 1000.0).unwrap();
        assert_eq!(
            after,
            TwoSupports {
                reactions: [-250.0, 1250.0],
                moment: -50_000.0,
                at: Some(200.0)
            }
        );
        let before = load_on_two_supports([0.0, 200.0], -50.0, 1000.0).unwrap();
        assert_eq!(
            before,
            TwoSupports {
                reactions: [1250.0, -250.0],
                moment: -50_000.0,
                at: Some(0.0)
            }
        );
    }

    #[test]
    fn nothing_bends_under_a_load_on_a_support_or_none() {
        let on = load_on_two_supports([0.0, 200.0], 200.0, -1000.0).unwrap();
        assert_eq!(
            (on.reactions, on.moment, on.at),
            ([0.0, -1000.0], 0.0, None)
        );
        assert!(on.reactions[0].is_sign_positive() && on.moment.is_sign_positive());
        assert_eq!(
            load_on_two_supports([0.0, 200.0], 70.0, 0.0).unwrap().at,
            None
        );
    }

    #[test]
    fn two_supports_at_one_place_carry_nothing() {
        assert_eq!(load_on_two_supports([40.0, 40.0], 40.0, 1000.0), None);
        assert_eq!(load_on_two_supports([40.0, 40.0], 90.0, 1000.0), None);
        assert_eq!(load_on_two_supports([0.0, f64::NAN], 90.0, 1000.0), None);
    }

    /// The forces and the moments about any point add up to nothing, and no point of the shaft
    /// bends more than the one named: the moment is summed up from one end.
    #[test]
    fn the_shaft_is_in_balance_and_bends_most_where_it_says() {
        for (supports, at) in [
            ([0.0, 200.0], 30.0),
            ([15.0, 90.0], 140.0),
            ([90.0, 15.0], -20.0),
            ([-60.0, 45.0], 44.0),
        ] {
            let force = 730.0;
            let got = load_on_two_supports(supports, at, force).unwrap();
            assert!((got.reactions[0] + got.reactions[1] - force).abs() < 1e-9);
            for about in [-100.0, 0.0, 77.0] {
                let turning = got.reactions[0] * (supports[0] - about)
                    + got.reactions[1] * (supports[1] - about)
                    - force * (at - about);
                assert!(turning.abs() < 1e-6, "{turning}");
            }
            let bends = |x: f64| {
                let left = |place: f64, push: f64| if place < x { push * (x - place) } else { 0.0 };
                left(supports[0], got.reactions[0])
                    + left(supports[1], got.reactions[1])
                    + left(at, -force)
            };
            let most = (-1200..=2000)
                .map(|i| f64::from(i) / 10.0)
                .map(|x| bends(x).abs())
                .fold(0.0, f64::max);
            assert!(
                (most - got.moment.abs()).abs() < 1e-6,
                "{most} is not {}",
                got.moment
            );
            assert!((bends(got.at.unwrap()) - got.moment).abs() < 1e-6);
        }
    }

    /// By hand: `W = πd³/32` of 20 mm is 250π mm³, so 50 N·m gives 200/π N/mm²; half of that for the
    /// same torque, and a bore of half the diameter takes 1/16 of the section away.
    #[test]
    fn stresses_at_the_outside_of_solid_and_hollow_shafts() {
        let solid = RoundSection::new(20.0, 0.0).unwrap();
        close(Some(solid.second_moment()), 2500.0 * PI);
        close(solid.bending_stress(50_000.0), 200.0 / PI);
        close(solid.torsion_stress(-50_000.0), 100.0 / PI);
        let hollow = RoundSection::new(20.0, 10.0).unwrap();
        close(Some(hollow.polar_moment()), 5000.0 * PI * 15.0 / 16.0);
        close(hollow.bending_stress(-50_000.0), 200.0 / PI * 16.0 / 15.0);
        // A thin wall: I is close to π·d³·t/8 with d its middle and t its thickness.
        let wall = 1e-9;
        let thin = RoundSection::new(20.0 + wall, 20.0 - wall).unwrap();
        assert!((thin.second_moment() / (PI * 8000.0 * wall / 8.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_section_needs_material() {
        for (outer, inner) in [
            (0.0, 0.0),
            (20.0, 20.0),
            (20.0, 21.0),
            (20.0, -1.0),
            (-20.0, 0.0),
            (f64::NAN, 0.0),
            (f64::INFINITY, 1.0),
            (20.0, f64::NAN),
        ] {
            assert_eq!(RoundSection::new(outer, inner), None, "{outer} {inner}");
        }
        assert_eq!(
            RoundSection::new(1e-120, 0.0).unwrap().bending_stress(1.0),
            None
        );
    }

    #[test]
    fn a_round_part_has_the_sizes_of_its_radius_and_reach() {
        assert_eq!(round_sizes(10.0, [-5.0, 20.0]), Some([20.0, 25.0]));
        assert_eq!(round_sizes(10.0, [20.0, -5.0]), Some([20.0, 25.0]));
        assert_eq!(round_sizes(10.0, [0.0, f64::INFINITY]), None);
        assert_eq!(projected_area(20.0, 25.0), Some(500.0));
        for (diameter, length) in [(0.0, 25.0), (20.0, -1.0), (f64::NAN, 25.0), (1e200, 1e200)] {
            assert_eq!(projected_area(diameter, length), None);
        }
    }

    /// By hand: 30 and 40 N/mm² give √(900 + 4800) and √(900 + 6400).
    #[test]
    fn the_two_hypotheses_weigh_shear_differently() {
        close(
            equivalent_stress(30.0, 40.0, StressHypothesis::DistortionEnergy),
            5700.0_f64.sqrt(),
        );
        close(
            equivalent_stress(30.0, 40.0, StressHypothesis::MaximumShear),
            7300.0_f64.sqrt(),
        );
        assert_eq!(
            equivalent_stress(-30.0, 0.0, StressHypothesis::MaximumShear),
            Some(30.0)
        );
        assert_eq!(
            equivalent_stress(1e200, 0.0, StressHypothesis::MaximumShear),
            None
        );
    }

    /// By hand: 1000 N on 20 × 25 mm is 2 N/mm²; 20 mm at 3000 turns a minute slides at π m/s, and
    /// takes 100 hours for 18 million turns.
    #[test]
    fn a_bushing_in_plain_numbers() {
        assert_eq!(projected_pressure(-1000.0, 20.0, 25.0), Some(2.0));
        close(sliding_speed(20.0, -3000.0), PI);
        close(running_hours(18e6, 3000.0), 100.0);
        close(share_of_cylinder(250.0 * PI, 20.0, 25.0), 0.5);
        assert_eq!(sliding_speed(20.0, 0.0), Some(0.0));
        assert_eq!(
            (
                running_hours(18e6, 0.0),
                running_hours(0.0, -0.0),
                running_hours(18e6, 1e-310)
            ),
            (None, None, None)
        );
        assert_eq!(
            (
                projected_pressure(1.0, 0.0, 25.0),
                projected_pressure(1.0, 20.0, -1.0),
                sliding_speed(0.0, 10.0)
            ),
            (None, None, None)
        );
    }
}
