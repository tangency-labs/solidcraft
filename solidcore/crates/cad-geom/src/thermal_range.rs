//! The range of a sum `c + c1 x1 + c2 x2 + ...` of lengths that grow with temperature, each a member
//! of a group that has one temperature between two ends.
//!
//! A length `x` at the reference temperature is `x (1 + a (T - T0))` at `T`, with its linear
//! coefficient `a`. This holds for its nominal value and for its limits. As long as every such
//! factor is above 0, the deviations at which the sum is lowest do not depend on the temperatures,
//! and with them fixed the sum is a straight line in each group's temperature. So its ends lie at
//! ends of the groups' temperature ranges, one choice a group, and no search is needed.

use crate::linear_range::{Input, LinearRange, Term, linear_range};

/// A length that grows with temperature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalInput {
    /// The length at the reference temperature.
    pub length: Input,
    /// Linear coefficient of expansion, per kelvin.
    pub expansion: f64,
    /// The index of its group.
    pub group: usize,
}

/// The lowest and the highest temperature of a group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    /// The lowest temperature.
    pub min: f64,
    /// The highest temperature.
    pub max: f64,
}

/// Lengths, the temperature they are given at, and their groups.
#[derive(Clone, Debug, PartialEq)]
pub struct ThermalLengths {
    /// The lengths at `reference`.
    pub inputs: Vec<ThermalInput>,
    /// The temperature at which the lengths hold.
    pub reference: f64,
    /// The groups' temperatures, in the same unit as `reference`.
    pub groups: Vec<Span>,
    /// How far any of these temperatures may be from the one meant, such as after a conversion of
    /// units. It only widens the bound on rounding.
    pub temperature_error: f64,
}

/// One end of the sum's range.
#[derive(Clone, Debug, PartialEq)]
pub struct ThermalEnd {
    /// Each group's temperature at this end.
    pub temperatures: Vec<f64>,
    /// The lengths at these temperatures.
    pub lengths: Vec<Input>,
    /// The sum over these lengths. Its `min` is the low end's value, its `max` the high end's.
    pub sum: LinearRange,
    /// How far this end moves for each degree of a group. `None` for a group that does not move
    /// it: none of its lengths is in the sum, or their movements cancel.
    pub slopes: Vec<Option<f64>>,
    /// The same for the sum of the nominal lengths.
    pub nominal_slopes: Vec<Option<f64>>,
}

/// Both ends of the sum's range.
#[derive(Clone, Debug, PartialEq)]
pub struct ThermalRange {
    /// Where the sum is lowest.
    pub low: ThermalEnd,
    /// Where the sum is highest.
    pub high: ThermalEnd,
}

/// The factor a length grows by from `reference` to `temperature`. `None` when it is not a finite
/// number above 0, where the linear law has lost its meaning.
#[must_use]
pub fn growth(expansion: f64, reference: f64, temperature: f64) -> Option<f64> {
    let factor = 1.0 + expansion * (temperature - reference);
    (factor.is_finite() && factor > 0.0).then_some(factor)
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Low,
    High,
}

impl ThermalLengths {
    /// The range of `constant`, which does not grow, plus the sum of `terms` over all temperatures and deviations. `None` when a term or
    /// a group does not exist, a length would shrink to nothing, or a number is not finite.
    #[must_use]
    pub fn range(&self, constant: f64, terms: &[Term]) -> Option<ThermalRange> {
        // Growth is linear in the temperature, so it is above 0 between two ends where it is.
        for input in &self.inputs {
            let span = self.groups.get(input.group)?;
            growth(input.expansion, self.reference, span.min)?;
            growth(input.expansion, self.reference, span.max)?;
        }
        let cold: Vec<Input> = self.inputs.iter().map(|input| input.length).collect();
        let cold = linear_range(constant, &cold, terms)?;
        Some(ThermalRange {
            low: self.end(constant, terms, &cold, Side::Low)?,
            high: self.end(constant, terms, &cold, Side::High)?,
        })
    }

    fn end(
        &self,
        constant: f64,
        terms: &[Term],
        cold: &LinearRange,
        side: Side,
    ) -> Option<ThermalEnd> {
        // Per group: the slope, the nominal one, and the sum of the parts' sizes for their rounding.
        let mut slopes = vec![[0.0_f64; 3]; self.groups.len()];
        for share in &cold.shares {
            let input = self.inputs.get(share.input)?;
            let at_lower = (share.coefficient < 0.0) == (side == Side::High);
            let deviation = if at_lower {
                input.length.lower
            } else {
                input.length.upper
            };
            let [slope, nominal, _] = slopes.get_mut(input.group)?;
            *slope += share.coefficient * (input.length.nominal + deviation) * input.expansion;
            *nominal += share.coefficient * input.length.nominal * input.expansion;
        }
        for term in terms {
            let input = self.inputs.get(term.input)?;
            let [_, _, weight] = slopes.get_mut(input.group)?;
            *weight += term.coefficient.abs() * reach(&input.length) * input.expansion.abs();
        }
        if !slopes.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let temperatures: Vec<f64> = self
            .groups
            .iter()
            .zip(&slopes)
            .map(|(span, &[slope, ..])| {
                if (slope < 0.0) == (side == Side::Low) {
                    span.max
                } else {
                    span.min
                }
            })
            .collect();
        let mut lengths = Vec::with_capacity(self.inputs.len());
        for input in &self.inputs {
            let at = *temperatures.get(input.group)?;
            let factor = growth(input.expansion, self.reference, at)?;
            lengths.push(Input {
                nominal: input.length.nominal * factor,
                lower: input.length.lower * factor,
                upper: input.length.upper * factor,
            });
        }
        let mut sum = linear_range(constant, &lengths, terms)?;
        sum.rounding += self.growth_rounding(terms, &temperatures)?;
        let noise = (terms.len() as f64 + 8.0) * f64::EPSILON;
        let noticeable = |slope: f64, weight: f64| (slope.abs() > noise * weight).then_some(slope);
        let worst = |&[slope, _, weight]: &[f64; 3]| noticeable(slope, weight);
        let nominal = |&[_, slope, weight]: &[f64; 3]| noticeable(slope, weight);
        sum.rounding.is_finite().then(|| ThermalEnd {
            temperatures,
            lengths,
            sum,
            slopes: slopes.iter().map(worst).collect(),
            nominal_slopes: slopes.iter().map(nominal).collect(),
        })
    }

    /// What scaling the lengths adds to the sum's rounding. With `u = 2^-53`, the coefficient (a
    /// decimal, perhaps divided once), both temperatures, their difference and the product put
    /// `a (T - T0)` off by at most `5 u |a| (|T| + |T0|)`; adding 1 and scaling round twice more.
    /// `8 u` covers both with the higher orders. `temperature_error` counts for both temperatures.
    fn growth_rounding(&self, terms: &[Term], temperatures: &[f64]) -> Option<f64> {
        let (mut weight, mut meant) = (0.0, 0.0);
        for term in terms {
            let input = self.inputs.get(term.input)?;
            let at = temperatures.get(input.group)?;
            let warmth = input.expansion.abs() * (at.abs() + self.reference.abs());
            let size = term.coefficient.abs() * reach(&input.length);
            weight += size * (1.0 + warmth);
            meant += size * input.expansion.abs() * 2.0 * self.temperature_error;
        }
        Some(4.0 * f64::EPSILON * weight + meant)
    }

    /// The temperature of `group` at which a value that `end` has, and that moves by `slope` a
    /// degree of this group, becomes `target`. Every other group keeps its temperature at that
    /// end. `None` when the law has lost its meaning there.
    #[must_use]
    pub fn crossing(
        &self,
        end: &ThermalEnd,
        (value, slope): (f64, f64),
        group: usize,
        target: f64,
    ) -> Option<f64> {
        let at = end.temperatures.get(group)? + (target - value) / slope;
        let lawful = self
            .inputs
            .iter()
            .filter(|input| input.group == group)
            .all(|input| growth(input.expansion, self.reference, at).is_some());
        (at.is_finite() && lawful).then_some(at)
    }
}

/// The largest size a length can have, without its sign.
fn reach(length: &Input) -> f64 {
    length.nominal.abs() + length.lower.abs().max(length.upper.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scatter::SplitMix64;

    fn length(nominal: f64, tolerance: f64, expansion: f64, group: usize) -> ThermalInput {
        let length = Input {
            nominal,
            lower: -tolerance,
            upper: tolerance,
        };
        ThermalInput {
            length,
            expansion,
            group,
        }
    }

    fn span(min: f64, max: f64) -> Span {
        Span { min, max }
    }

    const GAP: [Term; 2] = [
        Term {
            input: 0,
            coefficient: 1.0,
        },
        Term {
            input: 1,
            coefficient: -1.0,
        },
    ];

    /// #36599: 100 (1 + 12e-6 50) = 100.06 and 99.95 (1 + 23e-6 50) = 100.0649425. The gap falls
    /// by 99.95 23e-6 - 100 12e-6 = 0.00109885 a degree, so 0.05 is gone after 45.502 degrees.
    #[test]
    fn a_bore_and_a_shaft_by_hand() {
        let inputs = vec![length(100.0, 0.0, 12e-6, 0), length(99.95, 0.0, 23e-6, 0)];
        let hot = ThermalLengths {
            inputs,
            reference: 20.0,
            groups: vec![span(70.0, 70.0)],
            temperature_error: 0.0,
        };
        let r = hot.range(0.0, &GAP).unwrap();
        assert!((r.low.lengths[0].nominal - 100.06).abs() < 1e-12);
        assert!((r.low.lengths[1].nominal - 100.064_942_5).abs() < 1e-12);
        assert!((r.low.sum.min + 0.004_942_5).abs() <= r.low.sum.rounding);
        assert!((r.low.slopes[0].unwrap() + 0.001_098_85).abs() < 1e-15);
        assert_eq!(r.low.nominal_slopes, r.low.slopes);
        let falling = (r.low.sum.min, r.low.slopes[0].unwrap());
        let zero = hot.crossing(&r.low, falling, 0, 0.0).unwrap();
        assert!((zero - (20.0 + 0.05 / 0.001_098_85)).abs() < 1e-9, "{zero}");
    }

    /// Lengths that move alike leave the sum where it is, whatever rounding makes of the slope.
    #[test]
    fn movements_that_cancel_have_no_slope() {
        let inputs = vec![
            length(0.3, 0.0, 12e-6, 0),
            length(0.1, 0.0, 12e-6, 0),
            length(0.2, 0.0, 12e-6, 0),
        ];
        let all = ThermalLengths {
            inputs,
            reference: 20.0,
            groups: vec![span(-40.0, 90.0), span(0.0, 50.0)],
            temperature_error: 0.0,
        };
        let terms = [(0, 1.0), (1, -1.0), (2, -1.0)]
            .map(|(input, coefficient)| Term { input, coefficient });
        let r = all.range(0.0, &terms).unwrap();
        assert_eq!(r.low.slopes, [None, None]);
        assert_eq!(r.low.nominal_slopes, [None, None]);
    }

    #[test]
    fn what_has_no_meaning_is_refused() {
        let with = |expansion, group| ThermalLengths {
            inputs: vec![length(1.0, 0.0, expansion, group), length(1.0, 0.0, 0.0, 0)],
            reference: 20.0,
            groups: vec![span(-80.0, 70.0)],
            temperature_error: 0.0,
        };
        assert!(with(1e-5, 0).range(0.0, &GAP).is_some());
        // 1 - 0.01 100 = 0 at the cold end.
        assert_eq!(with(0.01, 0).range(0.0, &GAP), None);
        assert_eq!(with(f64::NAN, 0).range(0.0, &GAP), None);
        assert_eq!(with(1e-5, 1).range(0.0, &GAP), None);
    }

    /// Random sums against every corner of temperatures and deviations, and points between them.
    #[test]
    fn no_corner_and_no_point_between_lies_outside() {
        let mut rng = SplitMix64::new(36_599);
        let mut draw = |low: f64, high: f64| {
            low + (high - low) * ((rng.next_u64() % 1_000_001) as f64 / 1_000_000.0)
        };
        for _ in 0..300 {
            let all = ThermalLengths {
                inputs: (0..4)
                    .map(|i| length(draw(-50.0, 100.0), draw(0.0, 0.5), draw(-1e-4, 3e-4), i % 2))
                    .collect(),
                reference: 20.0,
                groups: vec![
                    span(draw(-50.0, 20.0), draw(20.0, 120.0)),
                    span(draw(-50.0, 20.0), draw(20.0, 120.0)),
                ],
                temperature_error: 0.0,
            };
            let terms: Vec<Term> = [0, 1, 2, 3, 0]
                .map(|input| Term {
                    input,
                    coefficient: draw(-2.0, 2.0),
                })
                .to_vec();
            let r = all.range(0.0, &terms).unwrap();
            let at = |warm: [f64; 2], stretch: [f64; 4]| -> f64 {
                terms
                    .iter()
                    .map(|t| {
                        let x = &all.inputs[t.input];
                        let g = all.groups[x.group];
                        let temperature = g.min + (g.max - g.min) * warm[x.group];
                        let cold = x.length.nominal + x.length.upper * stretch[t.input];
                        t.coefficient * cold * (1.0 + x.expansion * (temperature - 20.0))
                    })
                    .sum()
            };
            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
            for corner in 0_u32..64 {
                let bit = |i: u32| f64::from((corner >> i) & 1);
                let v = at([bit(0), bit(1)], [2, 3, 4, 5].map(|i| 2.0 * bit(i) - 1.0));
                low = low.min(v);
                high = high.max(v);
            }
            let (low_room, high_room) = (r.low.sum.rounding, r.high.sum.rounding);
            assert!((r.low.sum.min - low).abs() <= low_room, "{r:?}");
            assert!((r.high.sum.max - high).abs() <= high_room, "{r:?}");
            for _ in 0..20 {
                let v = at(
                    [draw(0.0, 1.0), draw(0.0, 1.0)],
                    [0; 4].map(|_: i32| draw(-1.0, 1.0)),
                );
                assert!(v >= low - low_room && v <= high + high_room);
            }
        }
    }
}
