//! A [`placement_chain`](crate::placement_chain) whose inputs are dimensions with limits: its
//! nominal value, each input's effect, and the lowest and highest value with where each input is.
//!
//! Lengths are in mm and angles in degrees, as a drawing gives them. Each range is enclosed
//! outward on its way to the chain, so what is proved holds for the numbers given.

use std::f64::consts::PI;

use crate::interval::{Ivl, cmax, cmin, norm3_upper, round_up};
use crate::linear_range::Input as Limits;
use crate::placement_chain::{Chain, ChainError, Extreme, Link, Measure, Search};

/// What an input's numbers are in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// A length in mm.
    #[default]
    Millimetre,
    /// An angle in degrees.
    Degree,
}

/// One input of the chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    /// Its nominal value and deviations, in `unit`.
    pub limits: Limits,
    /// What its numbers are in.
    pub unit: Unit,
}

/// Where in its limits an input is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// At the lower limit.
    Lower,
    /// At the upper limit.
    Upper,
    /// Between the limits, at this value in the input's unit.
    Inside(f64),
}

/// The lowest or the highest value.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    /// No inputs within their limits take the result past this.
    pub proved: f64,
    /// Some inputs within their limits take the result at least this far.
    pub reached: f64,
    /// Where each input is there, to within the rounding.
    pub at: Vec<Place>,
    /// How far each input alone, moved from nominal to that place, moves the result, in mm. The
    /// result need not be linear, so these need not add up to its whole way.
    pub alone: Vec<f64>,
}

/// A chain evaluated over its inputs' limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    /// The result with every input at nominal.
    pub nominal: f64,
    /// How far an end may be off because decimals were stored as doubles. The search goes on
    /// until `proved` and `reached` are this close, or its work is spent.
    pub rounding: f64,
    /// The result's derivative by each input at nominal: mm per mm, or mm per radian.
    pub effects: Vec<f64>,
    /// The lowest value.
    pub lowest: End,
    /// The highest value.
    pub highest: End,
}

/// `value` in the chain's own unit: mm, or radians.
fn enclosed(value: Ivl, unit: Unit) -> Ivl {
    match unit {
        Unit::Millimetre => value,
        // The double nearest to pi is below it.
        Unit::Degree => value
            .mul_ulp(Ivl::new(PI, round_up(PI)))
            .div_ulp(Ivl::from(180.0)),
    }
}

/// An input as the chain takes it.
struct Enclosed {
    nominal: f64,
    lower: Ivl,
    upper: Ivl,
}

impl Enclosed {
    fn new(input: &Input) -> Self {
        let Limits {
            nominal,
            lower,
            upper,
        } = input.limits;
        let at = |deviation: f64| {
            let value = if deviation == 0.0 {
                Ivl::from(nominal)
            } else {
                Ivl::from(nominal).add_ulp(Ivl::from(deviation))
            };
            enclosed(value, input.unit)
        };
        Self {
            nominal: at(0.0).mid(),
            lower: at(lower),
            upper: at(upper),
        }
    }

    fn range(&self) -> Ivl {
        Ivl::new(self.lower.lo, self.upper.hi)
    }

    fn place(&self, at: f64, unit: Unit) -> Place {
        if at <= self.lower.hi {
            Place::Lower
        } else if at >= self.upper.lo {
            Place::Upper
        } else {
            Place::Inside(match unit {
                Unit::Millimetre => at,
                Unit::Degree => at.to_degrees(),
            })
        }
    }
}

/// The result at one choice of inputs, enclosed.
fn value_at(chain: &Chain, measure: Measure, values: &[f64]) -> Result<Ivl, ChainError> {
    let point: Vec<Ivl> = values.iter().copied().map(Ivl::from).collect();
    let once = Search { gap: 0.0, work: 0 };
    let range = chain.range(measure, &point, once)?;
    Ok(Ivl::new(range.highest.reached, range.lowest.reached))
}

/// How far decimals stored as doubles may move the result: a shift by a rounding of itself, a turn
/// by a rounding of its angle times what follows it, and an axis by a few roundings of its length.
/// 4 units in the last place a step hold these; the chain's enclosures add up to about 20 more a
/// step (every turn is two cross products and three sums, each rounded outward), and the search
/// can end only once both fit.
fn rounding(chain: &Chain, inputs: &[Input]) -> f64 {
    let size = |input: usize| {
        inputs.get(input).map_or(0.0, |i| {
            i.limits.nominal.abs() + cmax(i.limits.lower.abs(), i.limits.upper.abs())
        })
    };
    let (mut reach, mut steps) = (0.0, 2.0);
    for link in chain.links() {
        steps += 1.0;
        match *link {
            Link::Fixed(place) => reach += norm3_upper(place.shift.into()),
            Link::Shift { input, .. } => reach += size(input),
            Link::Turn { input, .. } => steps += size(input).to_radians(),
        }
    }
    32.0 * f64::EPSILON * steps * reach
}

/// The farthest the chain can end from its start: its shifts laid out straight, rounded up. Turns
/// keep lengths, so this bounds every result, also where the search's own bounds grow loose.
fn reach(chain: &Chain, ranges: &[Ivl]) -> f64 {
    chain.links().iter().fold(0.0, |sum, link| {
        let length = match *link {
            Link::Fixed(place) => norm3_upper(place.shift.into()),
            Link::Shift { input, .. } => {
                ranges.get(input).map_or(f64::INFINITY, |range| range.mag())
            }
            Link::Turn { .. } => 0.0,
        };
        round_up(sum + length)
    })
}

/// Which inputs turn the whole chain about its start and do nothing else. No distance from the
/// start depends on them, which rounded slopes cannot show: a search would divide them in vain.
fn idle(chain: &Chain, measure: Measure, inputs: usize) -> Vec<bool> {
    let mut idle = vec![measure == Measure::Distance; inputs];
    let mut leading = true;
    for link in chain.links() {
        leading &= matches!(link, Link::Turn { .. });
        if let Link::Turn { input, .. } | Link::Shift { input, .. } = *link
            && !leading
            && let Some(idle) = idle.get_mut(input)
        {
            *idle = false;
        }
    }
    idle
}

/// The chain's result over `inputs`, one for each input the chain has, with `lower <= upper`. A
/// turn takes an angle and a shift a length; the caller sees to it.
///
/// # Errors
/// [`ChainError`]: as [`Chain::effects`] and [`Chain::range`]. A chain that ends on its start at
/// nominal but for rounding is [`ChainError::NoDirection`] for a distance.
pub fn evaluate(
    chain: &Chain,
    measure: Measure,
    inputs: &[Input],
    work: usize,
) -> Result<Evaluation, ChainError> {
    let taken: Vec<Enclosed> = inputs.iter().map(Enclosed::new).collect();
    let nominal_at: Vec<f64> = taken.iter().map(|i| i.nominal).collect();
    let effects = chain.effects(measure, &nominal_at)?;
    let nominal = effects.value.mid();
    let rounding = rounding(chain, inputs);
    if !rounding.is_finite() {
        return Err(ChainError::NotFinite);
    }
    if measure == Measure::Distance && nominal <= rounding {
        return Err(ChainError::NoDirection);
    }
    let idle = idle(chain, measure, inputs.len());
    let ranges: Vec<Ivl> = taken
        .iter()
        .zip(&idle)
        .map(|(input, idle)| {
            if *idle {
                Ivl::from(input.nominal)
            } else {
                input.range()
            }
        })
        .collect();
    let search = Search {
        gap: rounding,
        work,
    };
    let mut range = chain.range(measure, &ranges, search)?;
    let reach = reach(chain, &ranges);
    let least = if measure == Measure::Distance {
        0.0
    } else {
        -reach
    };
    range.lowest.bound = cmax(range.lowest.bound, least);
    range.highest.bound = cmin(range.highest.bound, reach);
    if !range.proved().is_finite() {
        return Err(ChainError::NotFinite);
    }

    // The search ends anywhere on a flat top. Where the nominal value or a limit does as well, it
    // is the answer someone can use. A search that ran out of work has no such top.
    let settle = |extreme: Extreme, lowest: bool| -> Result<End, ChainError> {
        let Extreme {
            bound,
            reached,
            mut at,
        } = extreme;
        let closed = (bound - reached).abs() <= rounding;
        for (i, input) in taken.iter().enumerate().filter(|_| closed) {
            let Some(&found) = at.get(i) else { continue };
            if found <= input.lower.hi || found >= input.upper.lo {
                continue;
            }
            for candidate in [input.nominal, input.lower.mid(), input.upper.mid()] {
                let mut tried = at.clone();
                if let Some(value) = tried.get_mut(i) {
                    *value = candidate;
                }
                let inside = input.lower.lo <= candidate && candidate <= input.upper.hi;
                let value = value_at(chain, measure, &tried)?;
                let as_far = if lowest {
                    value.hi <= reached + rounding
                } else {
                    value.lo >= reached - rounding
                };
                if inside && as_far {
                    at = tried;
                    break;
                }
            }
        }
        let mut alone = Vec::with_capacity(at.len());
        for (i, value) in at.iter().enumerate() {
            let mut moved = nominal_at.clone();
            if let Some(input) = moved.get_mut(i) {
                *input = *value;
            }
            let shift = value_at(chain, measure, &moved)?.mid() - nominal;
            alone.push(if shift.abs() <= rounding { 0.0 } else { shift });
        }
        let place = |((input, given), value): ((&Enclosed, &Input), &f64)| match given.limits {
            Limits {
                nominal,
                lower,
                upper,
            } if lower < 0.0 && 0.0 < upper && *value == input.nominal => Place::Inside(nominal),
            _ => input.place(*value, given.unit),
        };
        Ok(End {
            proved: bound,
            reached,
            at: taken.iter().zip(inputs).zip(&at).map(place).collect(),
            alone,
        })
    };
    Ok(Evaluation {
        nominal,
        rounding,
        effects: effects.by_input.iter().map(|effect| effect.mid()).collect(),
        lowest: settle(range.lowest, true)?,
        highest: settle(range.highest, false)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::UnitVec3;
    use cad_values::Vec3;

    fn mm(nominal: f64, tolerance: f64) -> Input {
        let limits = Limits {
            nominal,
            lower: -tolerance,
            upper: tolerance,
        };
        Input {
            limits,
            unit: Unit::Millimetre,
        }
    }

    fn degrees(nominal: f64, tolerance: f64) -> Input {
        Input {
            unit: Unit::Degree,
            ..mm(nominal, tolerance)
        }
    }

    fn shift(axis: UnitVec3, input: usize) -> Link {
        Link::Shift { axis, input }
    }

    fn turn(axis: UnitVec3, input: usize) -> Link {
        Link::Turn { axis, input }
    }

    fn run(links: Vec<Link>, measure: Measure, inputs: &[Input]) -> Evaluation {
        let chain = Chain::new(links, inputs.len()).unwrap();
        evaluate(&chain, measure, inputs, 200_000).unwrap()
    }

    fn assert_closed(e: &Evaluation) {
        for end in [&e.lowest, &e.highest] {
            assert!((end.proved - end.reached).abs() <= e.rounding, "{e:?}");
        }
        assert!(e.rounding < 1e-10, "{e:?}");
    }

    /// 100 mm at 0° ±1°: 100 cos a is highest at 0°, inside, and lowest at both ends;
    /// 100 sin 1° is 1.7452406437.
    #[test]
    fn a_turning_link_is_longest_inside_its_tolerance() {
        let links = vec![turn(UnitVec3::Z, 0), shift(UnitVec3::X, 1)];
        let inputs = [degrees(0.0, 1.0), mm(100.0, 0.0)];
        let x = run(links.clone(), Measure::Along(UnitVec3::X), &inputs);
        assert_closed(&x);
        assert!((x.highest.proved - 100.0).abs() < 1e-11);
        assert_eq!(x.highest.at[0], Place::Inside(0.0));
        assert_eq!(x.highest.alone, [0.0, 0.0]);
        assert!((x.lowest.proved - 99.984_769_515_639_12).abs() < 1e-11);
        assert!((x.lowest.alone[0] + 0.015_230_484_360_88).abs() < 1e-11);
        let y = run(links, Measure::Along(UnitVec3::Y), &inputs);
        assert_closed(&y);
        assert!((y.lowest.proved + 1.745_240_643_728_351).abs() < 1e-11);
        assert!((y.highest.proved - 1.745_240_643_728_351).abs() < 1e-11);
        assert_eq!(
            (y.lowest.at[0], y.highest.at[0]),
            (Place::Lower, Place::Upper)
        );
        assert!((y.effects[0] - 100.0).abs() < 1e-11);
    }

    /// Off centre, 100 cos a over -1° to 2.5° is highest at 0°, which is neither nominal nor a limit.
    #[test]
    fn an_inside_extreme_away_from_nominal_keeps_its_angle() {
        let links = vec![turn(UnitVec3::Z, 0), shift(UnitVec3::X, 1)];
        let limits = Limits {
            nominal: 1.0,
            lower: -2.0,
            upper: 1.5,
        };
        let angle = Input {
            limits,
            unit: Unit::Degree,
        };
        let e = run(links, Measure::Along(UnitVec3::X), &[angle, mm(100.0, 0.0)]);
        assert_closed(&e);
        let Place::Inside(at) = e.highest.at[0] else {
            panic!("{e:?}")
        };
        assert!(at.abs() < 1e-4, "{at}");
        assert_eq!(e.lowest.at[0], Place::Upper);
    }

    /// Six turns about three axes with an arm after each, every one with a tolerance: the search
    /// still ends within its work.
    #[test]
    fn a_spatial_chain_of_twelve_inputs_is_closed() {
        let axes = [UnitVec3::Z, UnitVec3::Y, UnitVec3::X];
        let (mut links, mut inputs) = (Vec::new(), Vec::new());
        for i in 0..6 {
            links.push(turn(axes[i % 3], 2 * i));
            links.push(shift(axes[(i + 2) % 3], 2 * i + 1));
            inputs.extend([degrees(20.0 + 5.0 * i as f64, 0.2), mm(30.0, 0.05)]);
        }
        let skew = UnitVec3::new(Vec3::new(1.0, 2.0, 0.5)).unwrap();
        for measure in [Measure::Along(skew), Measure::Distance] {
            assert_closed(&run(links.clone(), measure, &inputs));
        }
    }

    /// Three arms of 10 ± 0.5 mm that turn freely end at most 31.5 mm away, however little work is
    /// allowed, and no nearer than 0.
    #[test]
    fn an_unfinished_search_keeps_to_the_chains_length() {
        let links = (0..3).flat_map(|i| [turn(UnitVec3::Z, i), shift(UnitVec3::X, 3)]);
        let chain = Chain::new(links.collect(), 4).unwrap();
        let inputs = [
            degrees(0.0, 180.0),
            degrees(0.0, 180.0),
            degrees(0.0, 180.0),
            mm(10.0, 0.5),
        ];
        for (measure, least) in [
            (Measure::Distance, 0.0),
            (Measure::Along(UnitVec3::X), -31.5),
        ] {
            let e = evaluate(&chain, measure, &inputs, 0).unwrap();
            assert!((e.lowest.proved - least).abs() < 1e-12, "{e:?}");
            assert!((e.highest.proved - 31.5).abs() < 1e-12, "{e:?}");
        }
    }

    #[test]
    fn a_closed_chain_has_no_direction_and_huge_numbers_are_refused() {
        let back = UnitVec3::new(Vec3::new(-1.0, 0.0, 0.0)).unwrap();
        let chain = Chain::new(vec![shift(UnitVec3::X, 0), shift(back, 1)], 2).unwrap();
        let ask = |measure, size: f64| {
            evaluate(&chain, measure, &[mm(size, 0.1), mm(size, 0.1)], 1_000).map(|e| e.nominal)
        };
        assert_eq!(ask(Measure::Distance, 0.3), Err(ChainError::NoDirection));
        assert_eq!(ask(Measure::Along(UnitVec3::X), 0.3), Ok(0.0));
        assert!(ask(Measure::Along(UnitVec3::X), 1.7e308).is_err());
    }
}
