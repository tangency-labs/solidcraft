//! A straight round shaft on two supports under any number of loads: what the supports carry,
//! how the shaft is bent and pulled piece by piece, and how far it bends.
//!
//! Every load lies in one plane through the axis. Between two neighbouring places where something
//! acts or the section changes, the bending moment runs in a straight line and the section stays
//! the same, so the slope is a parabola there and the deflection a cubic: both are worked out in
//! closed form, one stretch after the other. Shear adds nothing to the deflection (a slender
//! beam). A positive force and a positive deflection point the same way across the shaft.

use super::{RoundSection, StressHypothesis, equivalent_stress, finite};

/// Bending moments smaller than this share of what the loads could make are rounding.
const ROUNDING: f64 = 1e-12;

/// What acts on a shaft at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShaftLoad {
    /// Where it acts along the shaft.
    pub at: f64,
    /// The force across the shaft.
    pub force: f64,
    /// A moment that bends the shaft, N·mm: positive the way a positive force farther along and
    /// as large a negative one before it turn it.
    pub moment: f64,
    /// The force along the shaft, positive towards greater places.
    pub axial: f64,
}

/// A piece of a shaft with the same section all along. Its ends may be infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaftPiece {
    /// Where it starts along the shaft.
    pub from: f64,
    /// Where it ends, farther along.
    pub to: f64,
    /// Its section.
    pub section: RoundSection,
}

/// A stretch of a shaft on which nothing acts and nothing changes.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    from: f64,
    to: f64,
    /// The bending moment at its two ends.
    moments: [f64; 2],
    /// The force along the shaft, positive when it is pulled. `None` when that isn't known.
    pull: Option<f64>,
    section: Option<RoundSection>,
}

/// How a shaft on two supports carries its loads.
#[derive(Clone, Debug)]
pub struct CarriedShaft {
    /// What each support puts against the loads across the shaft, in the order the supports are
    /// given: positive against a positive load.
    pub reactions: [f64; 2],
    /// What each support puts against the loads along the shaft. `None` when these don't add up
    /// to nothing and no support is said to hold them.
    pub holds: Option<[f64; 2]>,
    supports: [f64; 2],
    stretches: Vec<Stretch>,
}

/// How a shaft is bent, worked out with [`CarriedShaft::bent`].
#[derive(Clone, Debug)]
pub struct BentShaft {
    /// How much it leans in each support, in radians: positive when the deflection grows towards
    /// greater places.
    pub slopes: [f64; 2],
    /// The deflection of the greatest size, mm.
    pub deflection: f64,
    /// Where that is. `None` when the shaft stays straight.
    pub at: Option<f64>,
    /// The places where something acts or changes, with their deflections, in order.
    places: Vec<(f64, f64)>,
}

impl CarriedShaft {
    /// The shaft on `supports` under `loads`. `held` is the support (0 or 1) that holds it along
    /// its axis. `pieces` are its sections where they are known; they may leave gaps, but what
    /// needs a section then has no value. `None` when the supports are at one place or a number
    /// is not finite.
    #[must_use]
    pub fn new(
        supports: [f64; 2],
        loads: &[ShaftLoad],
        held: Option<usize>,
        pieces: &[ShaftPiece],
    ) -> Option<Self> {
        let [a, b] = supports;
        // Moments about each support in turn.
        let (mut reactions, mut pushed) = ([0.0, 0.0], 0.0);
        for load in loads {
            reactions[0] += load.force * ((b - load.at) / (b - a)) - load.moment / (b - a);
            reactions[1] += load.force * ((load.at - a) / (b - a)) + load.moment / (b - a);
            pushed += load.axial;
        }
        let reactions = [finite(reactions[0])?, finite(reactions[1])?];
        let size: f64 = loads.iter().map(|l| l.axial.abs()).sum();
        let holds = match held {
            _ if pushed.abs() <= ROUNDING * size => Some([0.0, 0.0]),
            Some(0) => Some([finite(-pushed)?, 0.0]),
            Some(1) => Some([0.0, finite(-pushed)?]),
            _ => None,
        };

        // Everything that acts, the supports included, from one end to the other.
        let on_support = |at: f64, against: f64, axial: Option<f64>| ShaftLoad {
            at,
            force: -against,
            moment: 0.0,
            axial: axial.unwrap_or(0.0),
        };
        let mut acting: Vec<ShaftLoad> = loads.to_vec();
        acting.push(on_support(a, reactions[0], holds.map(|h| h[0])));
        acting.push(on_support(b, reactions[1], holds.map(|h| h[1])));
        let mut places: Vec<f64> = acting.iter().map(|l| l.at).collect();
        places.extend(
            pieces
                .iter()
                .flat_map(|p| [p.from, p.to])
                .filter(|p| p.is_finite()),
        );
        places.sort_by(f64::total_cmp);
        places.dedup();
        acting.sort_by(|l, m| l.at.total_cmp(&m.at));

        let reach = places.last()? - places.first()?;
        let most: f64 = acting
            .iter()
            .map(|l| l.force.abs() * reach + l.moment.abs())
            .sum();
        finite(most)?;
        let clean = |moment: f64| {
            if moment.abs() <= ROUNDING * most {
                0.0
            } else {
                moment
            }
        };
        let mut acting = acting.into_iter().peekable();
        let (mut shear, mut moment, mut pull) = (0.0, 0.0, 0.0);
        let mut stretches = Vec::new();
        for (from, to) in places.iter().zip(places.iter().skip(1)) {
            while let Some(load) = acting.next_if(|l| l.at <= *from) {
                shear -= load.force;
                moment += load.moment;
                pull -= load.axial;
            }
            let start = moment;
            moment += shear * (to - from);
            let middle = from + (to - from) / 2.0;
            let piece = pieces.iter().find(|p| p.from <= middle && middle <= p.to);
            stretches.push(Stretch {
                from: *from,
                to: *to,
                moments: [clean(start), clean(moment)],
                pull: holds.map(|_| {
                    if pull.abs() <= ROUNDING * size {
                        0.0
                    } else {
                        pull
                    }
                }),
                section: piece.map(|p| p.section),
            });
        }
        Some(Self {
            reactions,
            holds,
            supports,
            stretches,
        })
    }

    /// The ends of every stretch, with the bending moment there.
    fn ends(&self) -> impl Iterator<Item = (&Stretch, f64, f64)> {
        self.stretches.iter().flat_map(|s| {
            let [start, end] = s.moments;
            [(s, s.from, start), (s, s.to, end)]
        })
    }

    /// The bending moment of the greatest size, with its sign, and where it is: positive where a
    /// positive load between the supports bends the shaft. No place when nothing bends it.
    #[must_use]
    pub fn greatest_moment(&self) -> (f64, Option<f64>) {
        largest(self.ends().map(|(_, at, moment)| (moment, at)))
    }

    /// The greatest bending stress at the outside.
    #[must_use]
    pub fn bending_stress(&self) -> Option<f64> {
        self.greatest(|s, moment| s.section?.bending_stress(moment))
            .map(|(stress, _)| stress)
    }

    /// The greatest stress of the force along the shaft, pulled or pushed.
    #[must_use]
    pub fn axial_stress(&self) -> Option<f64> {
        self.greatest(|s, _| s.section?.axial_stress(s.pull?))
            .map(|(stress, _)| stress)
    }

    /// Whether a stretch of it is pushed together, so that it could buckle. `None` when the
    /// force along it isn't known.
    #[must_use]
    pub fn pushed_together(&self) -> Option<bool> {
        self.stretches
            .iter()
            .try_fold(false, |found, s| Some(found || s.pull? < 0.0))
    }

    /// The greatest stress of a torque that all of it carries.
    #[must_use]
    pub fn torsion_stress(&self, torque: f64) -> Option<f64> {
        self.greatest(|s, _| s.section?.torsion_stress(torque))
            .map(|(stress, _)| stress)
    }

    /// The greatest equivalent stress of bending, pull and `torque` at one place on the outside,
    /// and where it is: no place when it is the same all along.
    #[must_use]
    pub fn equivalent_stress(
        &self,
        torque: f64,
        hypothesis: StressHypothesis,
    ) -> Option<(f64, Option<f64>)> {
        self.greatest(|s, moment| {
            let along = s.section?.bending_stress(moment)? + s.section?.axial_stress(s.pull?)?;
            equivalent_stress(along, s.section?.torsion_stress(torque)?, hypothesis)
        })
    }

    /// The greatest value of `of` at the ends of the stretches, and where it is.
    fn greatest(&self, of: impl Fn(&Stretch, f64) -> Option<f64>) -> Option<(f64, Option<f64>)> {
        let mut values = Vec::with_capacity(2 * self.stretches.len());
        for (stretch, at, moment) in self.ends() {
            values.push((of(stretch, moment)?, at));
        }
        let least = values.iter().map(|(v, _)| *v).fold(f64::INFINITY, f64::min);
        let (most, at) = largest(values.into_iter());
        Some((most, at.filter(|_| most - least > ROUNDING * most)))
    }

    /// How the shaft bends when it is made of a material with this modulus of elasticity, N/mm².
    /// `None` when a section is missing.
    ///
    /// With `v″ = −M/(E·I)`, the moment `M₀ + (M₁ − M₀)·s/l` over a stretch of length `l` gives
    /// the slope `θ₀ − (M₀·s + (M₁ − M₀)·s²/(2l))/(E·I)` and the deflection
    /// `v₀ + θ₀·s − (M₀·s²/2 + (M₁ − M₀)·s³/(6l))/(E·I)`. The straight line that brings both
    /// supports back to nothing is taken off at the end.
    #[must_use]
    pub fn bent(&self, modulus: f64) -> Option<BentShaft> {
        let positive = |x: f64| (x > 0.0).then_some(x).and_then(finite);
        // The slope and deflection at the end of each stretch, from any line to start with.
        let (mut slope, mut off) = (0.0, 0.0);
        let mut nodes = vec![(self.stretches.first()?.from, off, slope)];
        let mut pieces = Vec::with_capacity(self.stretches.len());
        for s in &self.stretches {
            let stiffness = positive(positive(modulus)? * s.section?.second_moment())?;
            let (l, [start, end]) = (s.to - s.from, s.moments);
            pieces.push((s, slope, off, stiffness));
            off += slope * l - (start / 3.0 + end / 6.0) * l * l / stiffness;
            slope -= (start + end) / 2.0 * l / stiffness;
            nodes.push((s.to, finite(off)?, finite(slope)?));
        }
        let at_support = |place: f64| nodes.iter().find(|n| n.0 == place).copied();
        let (a, b) = (at_support(self.supports[0])?, at_support(self.supports[1])?);
        let lean = (b.1 - a.1) / (b.0 - a.0);
        let line = |at: f64| a.1 + lean * (at - a.0);

        let still = |at: f64| self.supports.contains(&at);
        let sag = |n: &(f64, f64, f64)| if still(n.0) { 0.0 } else { n.1 - line(n.0) };
        let mut found: Vec<(f64, f64)> = nodes.iter().map(|n| (sag(n), n.0)).collect();
        for (s, slope, off, stiffness) in pieces {
            let (l, [start, end]) = (s.to - s.from, s.moments);
            // Where the slope is nothing, as shares `u` of the stretch.
            let bend = l / stiffness;
            for u in unit_roots((start - end) / 2.0 * bend, -start * bend, slope - lean) {
                let along = u * l;
                let sag = (start / 2.0 + (end - start) * u / 6.0) * along * along / stiffness;
                let at = s.from + along;
                found.push((off + slope * along - sag - line(at), at));
            }
        }
        let places = found
            .iter()
            .take(nodes.len())
            .map(|(off, at)| (*at, *off + 0.0))
            .collect();
        let (deflection, at) = largest(found.into_iter());
        Some(BentShaft {
            slopes: [finite(a.2 - lean)?, finite(b.2 - lean)?],
            deflection: finite(deflection)?,
            at,
            places,
        })
    }
}

impl BentShaft {
    /// The deflection at a place where a load acts, a support is or the section changes.
    #[must_use]
    pub fn deflection_at(&self, place: f64) -> Option<f64> {
        self.places
            .iter()
            .find(|(at, _)| *at == place)
            .map(|(_, off)| *off)
    }
}

/// The value of the greatest size and where it is: the first of equal ones, and no place when
/// all are nothing.
fn largest(values: impl Iterator<Item = (f64, f64)>) -> (f64, Option<f64>) {
    let mut most = (0.0_f64, None);
    for (value, at) in values {
        if value.abs() > most.0.abs() * (1.0 + ROUNDING) {
            most = (value, Some(at));
        }
    }
    most
}

/// The roots of `a·u² + b·u + c` between 0 and 1.
fn unit_roots(a: f64, b: f64, c: f64) -> impl Iterator<Item = f64> {
    let under = b * b - 4.0 * a * c;
    // The one of the two that adds up without cancelling, and the other from their product.
    let q = -(b + under.max(0.0).sqrt().copysign(b)) / 2.0;
    [q / a, c / q]
        .into_iter()
        .filter(move |u| under >= 0.0 && *u > 0.0 && *u < 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Steel, N/mm².
    const STEEL: f64 = 210_000.0;
    /// `E·I` of a solid 20 mm steel shaft: I = 2500π mm⁴.
    const STIFF: f64 = STEEL * 2500.0 * PI;

    fn endless(diameter: f64) -> Vec<ShaftPiece> {
        let section = RoundSection::new(diameter, 0.0).unwrap();
        vec![ShaftPiece {
            from: f64::NEG_INFINITY,
            to: f64::INFINITY,
            section,
        }]
    }

    fn across(at: f64, force: f64) -> ShaftLoad {
        ShaftLoad {
            at,
            force,
            ..ShaftLoad::default()
        }
    }

    fn turning(at: f64, moment: f64) -> ShaftLoad {
        ShaftLoad {
            at,
            moment,
            ..ShaftLoad::default()
        }
    }

    fn along(at: f64, axial: f64) -> ShaftLoad {
        ShaftLoad {
            at,
            axial,
            ..ShaftLoad::default()
        }
    }

    #[track_caller]
    fn near(got: f64, want: f64) {
        assert!(
            (got - want).abs() <= 1e-11 * want.abs().max(1e-3),
            "{got} is not {want}"
        );
    }

    /// By hand, supports 200 mm apart, 600 N at 50 mm and 1000 N at 150 mm: moments about the
    /// first give (600·50 + 1000·150)/200 = 900 N on the second and 700 N on the first. The shaft
    /// bends with 700·50 = 35 000 and 900·50 = 45 000 N·mm.
    #[test]
    fn several_loads_add_up() {
        let shaft = CarriedShaft::new(
            [0.0, 200.0],
            &[across(150.0, 1000.0), across(50.0, 600.0)],
            None,
            &[],
        );
        let shaft = shaft.unwrap();
        assert_eq!(shaft.reactions, [700.0, 900.0]);
        assert_eq!(shaft.greatest_moment(), (45_000.0, Some(150.0)));
        // Turned against each other: 700 − 2·150 = 400 and 900 − 2·750 = −600 N.
        let shaft = CarriedShaft::new(
            [0.0, 200.0],
            &[across(50.0, 600.0), across(150.0, -1000.0)],
            None,
            &[],
        );
        let shaft = shaft.unwrap();
        assert_eq!(shaft.reactions, [200.0, -600.0]);
        assert_eq!(shaft.greatest_moment(), (-30_000.0, Some(150.0)));
    }

    /// By hand: 40 N·m at 50 mm of 200 mm push the supports with 40 000/200 = 200 N each, one
    /// up and one down, and the shaft bends with −200·50 before and −10 000 + 40 000 after it. The same moment as
    /// two forces of 4000 N, 10 mm apart, does the same to the supports.
    #[test]
    fn a_moment_puts_a_pair_of_forces_on_the_supports() {
        let shaft = CarriedShaft::new([0.0, 200.0], &[turning(50.0, 40_000.0)], None, &[]).unwrap();
        assert_eq!(shaft.reactions, [-200.0, 200.0]);
        assert_eq!(shaft.greatest_moment(), (30_000.0, Some(50.0)));
        let pair = [across(45.0, -4000.0), across(55.0, 4000.0)];
        let pair = CarriedShaft::new([0.0, 200.0], &pair, None, &[]).unwrap();
        near(pair.reactions[0], -200.0);
        near(pair.reactions[1], 200.0);
    }

    /// Push and pull along the shaft end at the support that holds it: 500 N to the right at
    /// 250 mm pull all of it from a support at 0, and only the end from one at 200 mm.
    #[test]
    fn a_force_along_the_shaft_ends_at_the_support_that_holds_it() {
        let loads = [along(250.0, 500.0), across(100.0, 1.0)];
        let stress = 500.0 / (100.0 * PI);
        for (held, holds) in [(0, [-500.0, 0.0]), (1, [0.0, -500.0])] {
            let shaft =
                CarriedShaft::new([0.0, 200.0], &loads, Some(held), &endless(20.0)).unwrap();
            assert_eq!(shaft.holds, Some(holds));
            near(shaft.axial_stress().unwrap(), stress);
            assert_eq!(shaft.pushed_together(), Some(false));
            let pulls: Vec<_> = shaft.stretches.iter().map(|s| s.pull.unwrap()).collect();
            assert_eq!(
                pulls,
                if held == 0 {
                    [500.0; 3]
                } else {
                    [0.0, 0.0, 500.0]
                }
            );
        }
        let push = [along(250.0, -500.0)];
        let shaft = CarriedShaft::new([0.0, 200.0], &push, Some(0), &endless(20.0)).unwrap();
        assert_eq!(shaft.pushed_together(), Some(true));
        // Nobody says which support holds it, or none needs to.
        let shaft = CarriedShaft::new([0.0, 200.0], &loads, None, &endless(20.0)).unwrap();
        assert_eq!(
            (shaft.holds, shaft.axial_stress(), shaft.pushed_together()),
            (None, None, None)
        );
        assert!(shaft.bending_stress().is_some());
        assert_eq!(
            shaft.equivalent_stress(0.0, StressHypothesis::MaximumShear),
            None
        );
        let even = [along(20.0, 500.0), along(180.0, -500.0)];
        let shaft = CarriedShaft::new([0.0, 200.0], &even, None, &endless(20.0)).unwrap();
        assert_eq!(
            (shaft.holds, shaft.pushed_together()),
            (Some([0.0, 0.0]), Some(true))
        );
    }

    /// By hand: at the shoulder of a shaft that is 20 mm up to 40 mm and 40 mm from there on, 500 N
    /// at the first support bend it with 20 N·m, on 250π mm³ 80/π N/mm²; in the middle 50 N·m on
    /// 2000π mm³ make 25/π. The thin piece counts, not the greatest moment. A torque of 50 N·m adds
    /// 100/π in the thin piece, and a pull of 1000 N 10/π.
    #[test]
    fn the_worst_place_of_a_stepped_shaft_is_not_where_it_bends_most() {
        let piece = |from, to, d| ShaftPiece {
            from,
            to,
            section: RoundSection::new(d, 0.0).unwrap(),
        };
        let pieces = [piece(-10.0, 40.0, 20.0), piece(40.0, 210.0, 40.0)];
        let loads = [across(100.0, 1000.0), along(210.0, 1000.0)];
        let shaft = CarriedShaft::new([0.0, 200.0], &loads, Some(0), &pieces).unwrap();
        assert_eq!(shaft.greatest_moment(), (50_000.0, Some(100.0)));
        near(shaft.bending_stress().unwrap(), 80.0 / PI);
        near(shaft.axial_stress().unwrap(), 10.0 / PI);
        near(shaft.torsion_stress(-50_000.0).unwrap(), 100.0 / PI);
        let (worst, at) = shaft
            .equivalent_stress(50_000.0, StressHypothesis::MaximumShear)
            .unwrap();
        near(worst, (90.0_f64 * 90.0 + 4.0 * 100.0 * 100.0).sqrt() / PI);
        assert_eq!(at, Some(40.0));
        // Turned alone, a shaft of one section is stressed the same all along.
        let turned = CarriedShaft::new([0.0, 200.0], &[], None, &endless(20.0)).unwrap();
        let (_, at) = turned
            .equivalent_stress(50_000.0, StressHypothesis::MaximumShear)
            .unwrap();
        assert_eq!(at, None);
        // A piece without a section has no stress to name, and none to bend by.
        let gap = CarriedShaft::new([0.0, 200.0], &loads, Some(0), &pieces[..1]).unwrap();
        assert_eq!(
            (gap.bending_stress(), gap.bent(STEEL).is_some()),
            (None, false)
        );
    }

    /// The textbook's cases of a shaft of one section, `l` 200 mm: a load in the middle
    /// `F·l³/(48·E·I)` and `F·l²/(16·E·I)` at the supports; one `c` beyond the second support
    /// `F·c²·(l + c)/(3·E·I)` there, with slopes `−F·l·c/(6·E·I)` and `F·l·c/(3·E·I)`; a moment at the
    /// second support slopes of `−M·l/(6·E·I)` and `M·l/(3·E·I)`, and most `M·l²/(9√3·E·I)` at `l/√3`.
    #[test]
    fn a_shaft_of_one_section_bends_as_worked_out_by_hand() {
        let bent = |load| {
            CarriedShaft::new([0.0, 200.0], &[load], None, &endless(20.0))
                .unwrap()
                .bent(STEEL)
                .unwrap()
        };
        let middle = bent(across(100.0, 1000.0));
        near(middle.deflection, 1000.0 * 8e6 / (48.0 * STIFF));
        assert_eq!(middle.at, Some(100.0));
        near(middle.slopes[0], 1000.0 * 40_000.0 / (16.0 * STIFF));
        near(middle.slopes[1], -middle.slopes[0]);
        let beyond = bent(across(250.0, 1000.0));
        near(beyond.deflection, 1000.0 * 2500.0 * 250.0 / (3.0 * STIFF));
        assert_eq!(
            (beyond.at, beyond.deflection_at(250.0)),
            (Some(250.0), Some(beyond.deflection))
        );
        near(beyond.slopes[0], -1000.0 * 200.0 * 50.0 / (6.0 * STIFF));
        near(beyond.slopes[1], 1000.0 * 200.0 * 50.0 / (3.0 * STIFF));
        // Turned at its end, the shaft lifts between the supports.
        let turned = bent(turning(200.0, 30_000.0));
        near(turned.slopes[0], -30_000.0 * 200.0 / (6.0 * STIFF));
        near(turned.slopes[1], 30_000.0 * 200.0 / (3.0 * STIFF));
        near(
            turned.deflection,
            -30_000.0 * 40_000.0 / (9.0 * 3.0_f64.sqrt() * STIFF),
        );
        near(turned.at.unwrap(), 200.0 / 3.0_f64.sqrt());
        // Nothing bends it: it stays straight, and a pull alone doesn't bend it either.
        for still in [across(200.0, 1000.0), along(100.0, 1000.0)] {
            let still = bent(still);
            assert_eq!(
                (still.deflection, still.at, still.slopes),
                (0.0, None, [0.0, 0.0])
            );
        }
    }

    /// A shaft of 20 mm with its middle half 30 mm thick under 1000 N in the middle, by the work a
    /// unit load does: `v = F/(6E)·(50³/I₁ + (100³ − 50³)/I₂)`.
    #[test]
    fn a_stepped_shaft_bends_by_the_stiffness_of_each_piece() {
        let piece = |from, to, d| ShaftPiece {
            from,
            to,
            section: RoundSection::new(d, 0.0).unwrap(),
        };
        let pieces = [
            piece(0.0, 50.0, 20.0),
            piece(50.0, 150.0, 30.0),
            piece(150.0, 200.0, 20.0),
        ];
        let shaft =
            CarriedShaft::new([0.0, 200.0], &[across(100.0, 1000.0)], None, &pieces).unwrap();
        let bent = shaft.bent(STEEL).unwrap();
        let (thin, thick) = (2500.0 * PI, 810_000.0 / 64.0 * PI);
        near(
            bent.deflection,
            1000.0 / (6.0 * STEEL) * (125_000.0 / thin + 875_000.0 / thick),
        );
        assert_eq!(bent.at, Some(100.0));
        // Told in more pieces than there are, it is the same shaft.
        let more = [
            piece(-30.0, 20.0, 20.0),
            piece(20.0, 50.0, 20.0),
            pieces[1],
            pieces[2],
        ];
        let more = CarriedShaft::new([0.0, 200.0], &[across(100.0, 1000.0)], None, &more).unwrap();
        near(more.bent(STEEL).unwrap().slopes[1], bent.slopes[1]);
        assert_eq!(shaft.bent(0.0).map(|b| b.at), None);
    }

    /// Any mix of loads on any mix of pieces, checked against sums that know nothing of
    /// [`CarriedShaft::bent`]: the bending moment added up from one end, and the deflection as the
    /// work of a unit load, `∫M·m/(E·I)`, in small steps. No place bends or sags more than the one
    /// named.
    #[test]
    fn many_loads_on_a_stepped_shaft_agree_with_a_plain_sum() {
        let piece = |from, to, d, b| ShaftPiece {
            from,
            to,
            section: RoundSection::new(d, b).unwrap(),
        };
        let pieces = [
            piece(-60.0, 15.0, 18.0, 0.0),
            piece(15.0, 130.0, 32.0, 12.0),
            piece(130.0, 260.0, 24.0, 0.0),
        ];
        let loads = [
            across(-60.0, 350.0),
            across(70.0, -900.0),
            turning(100.0, 26_000.0),
            across(180.0, 1400.0),
            turning(260.0, -8000.0),
        ];
        for supports in [[0.0, 220.0], [220.0, 0.0], [130.0, -20.0]] {
            let shaft = CarriedShaft::new(supports, &loads, None, &pieces).unwrap();
            let moment = |supports: [f64; 2], reactions: [f64; 2], loads: &[ShaftLoad], x: f64| {
                let held: f64 = (0..2)
                    .filter(|i| supports[*i] < x)
                    .map(|i| reactions[i] * (x - supports[i]))
                    .sum();
                let acts = loads.iter().filter(|l| l.at < x);
                held + acts.map(|l| l.moment - l.force * (x - l.at)).sum::<f64>()
            };
            let bends = |x: f64| moment(supports, shaft.reactions, &loads, x);
            let steps = 32_000_u32;
            let step = 320.0 / f64::from(steps);
            let middles = || (0..steps).map(|i| -60.0 + (f64::from(i) + 0.5) * step);
            let most = middles().map(|x| bends(x).abs()).fold(0.0, f64::max);
            let (named, at) = shaft.greatest_moment();
            assert!((most - named.abs()).abs() < 20.0, "{most} is not {named}");
            assert!((-60.0..=260.0).contains(&at.unwrap()));
            assert!(bends(260.1).abs() < 1e-6, "nothing is left at the end");

            let sag = |place: f64| {
                let unit = [across(place, 1.0)];
                let by_unit = CarriedShaft::new(supports, &unit, None, &[])
                    .unwrap()
                    .reactions;
                let work = middles().map(|x| {
                    let of = pieces.iter().find(|p| x <= p.to).unwrap();
                    bends(x) * moment(supports, by_unit, &unit, x) / of.section.second_moment()
                });
                work.sum::<f64>() * step / STEEL
            };
            let bent = shaft.bent(STEEL).unwrap();
            for load in &loads {
                let (got, want) = (bent.deflection_at(load.at).unwrap(), sag(load.at));
                assert!(
                    (got - want).abs() < 1e-6 * bent.deflection.abs(),
                    "{got} is not {want} at {}",
                    load.at
                );
            }
            let at = bent.at.unwrap();
            assert!((sag(at) - bent.deflection).abs() < 1e-6 * bent.deflection.abs());
            for x in (-60..=260).step_by(5).map(f64::from) {
                assert!(sag(x).abs() <= bent.deflection.abs() * (1.0 + 1e-6), "{x}");
            }
            for (support, slope) in supports.iter().zip(bent.slopes) {
                let around = (sag(support + 0.1) - sag(support - 0.1)) / 0.2;
                assert!(
                    (around - slope).abs() < 2e-3 * bent.slopes[0].abs().max(bent.slopes[1].abs()),
                    "{around} is not {slope}"
                );
            }
        }
    }

    #[test]
    fn numbers_that_make_no_shaft_have_no_answer() {
        let load = [across(100.0, 1000.0)];
        assert!(CarriedShaft::new([40.0, 40.0], &load, None, &[]).is_none());
        assert!(CarriedShaft::new([0.0, f64::NAN], &load, None, &[]).is_none());
        assert!(CarriedShaft::new([0.0, 1e-320], &load, None, &[]).is_none());
        assert!(CarriedShaft::new([0.0, 200.0], &[across(f64::NAN, 1.0)], None, &[]).is_none());
        assert!(
            CarriedShaft::new([0.0, 200.0], &[turning(1.0, f64::INFINITY)], None, &[]).is_none()
        );
        let shaft = CarriedShaft::new([0.0, 200.0], &load, None, &endless(20.0)).unwrap();
        for modulus in [0.0, -5.0, f64::NAN, f64::INFINITY, 1e-320] {
            assert!(shaft.bent(modulus).is_none(), "{modulus}");
        }
    }
}
