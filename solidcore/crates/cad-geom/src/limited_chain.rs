//! A [`placement_chain`](crate::placement_chain) whose steps are fixed or take a multiple of an input, and whose inputs are dimensions with limits: its
//! nominal value, each input's effect, and the lowest and highest value with where each input is.
//!
//! Lengths are in mm and angles in degrees, as a drawing gives them. Each range is enclosed
//! outward on its way to the chain, so what is proved holds for the numbers given.

use std::f64::consts::PI;

use cad_values::Vec3;

use crate::interval::{Ivl, cmax, cmin, round_up};
use crate::linear_range::{self, Input as Limits, linear_range};
use crate::placement_chain::{Chain, ChainError, Extreme, Link, MAX_INPUTS, Measure, Search};
use crate::values::UnitVec3;

/// The most inputs: the chain's, less one for the fixed moves and one for the fixed turns.
pub const MAX_LIMITED_INPUTS: usize = MAX_INPUTS - 2;

/// The most [`Evaluation::rounding`] a chain may have, in mm. Rounding counts in favour of a limit
/// that is reached, so it must stay far below what anyone measures.
const MAX_ROUNDING: f64 = 1e-6;

/// What an input's numbers are in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// A length in mm.
    #[default]
    Millimetre,
    /// An angle in degrees.
    Degree,
}

/// How far a step goes: mm for a move, degrees for a turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amount {
    /// Always this far.
    Fixed(f64),
    /// As far as the input numbered `input`, times `factor`.
    Input {
        /// The input's number.
        input: usize,
        /// What it is multiplied by.
        factor: f64,
    },
}

/// One step, in the frame the step before it leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// A move along an axis.
    Move(UnitVec3, Amount),
    /// A right-handed turn about an axis through the current point.
    Turn(UnitVec3, Amount),
}

/// The unit vector along `[x, y, z]`, however long it is. None for no length or no numbers.
#[must_use]
pub fn direction(components: [f64; 3]) -> Option<UnitVec3> {
    let most = components.iter().fold(0.0, |most, c| cmax(most, c.abs()));
    if !components.iter().all(|c| c.is_finite()) || most == 0.0 {
        return None;
    }
    let [x, y, z] = components.map(|c| c / most);
    UnitVec3::new(Vec3::new(x, y, z))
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
    /// The result with every input at the place in `at`, never past `proved`. It is known to within
    /// [`Evaluation::rounding`].
    pub found: f64,
    /// Where each input is there, to within the rounding.
    pub at: Vec<Place>,
    /// How far the result comes from nominal's side to this end by each input: this end less the
    /// result with that input alone put back to nominal, in mm. In a sum these add up to the whole
    /// way; turns make them depend on each other.
    pub shares: Vec<f64>,
}

/// The straight-line estimate near nominal: `constant` plus each input times its effect. It can
/// miss the true ends either way, so it is no worst case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    /// The part no input changes, in mm.
    pub constant: f64,
    /// The estimate's lowest value over the limits.
    pub min: f64,
    /// Its highest.
    pub max: f64,
}

/// A chain evaluated over its inputs' limits.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    /// The result with every input at nominal.
    pub nominal: f64,
    /// How far an end may be off because decimals were stored as doubles. The search goes on
    /// until what is proved and what is found are about this close, or its work is spent. No value
    /// here is known less well.
    pub rounding: f64,
    /// The result's derivative by each input at nominal: mm per mm, or mm per radian. None for a
    /// distance that is 0 at nominal, which has no direction to change in.
    pub effects: Option<Vec<f64>>,
    /// The estimate these effects give. None without them.
    pub estimate: Option<Estimate>,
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
    /// Holds the exact nominal value, which an angle in radians is not as a double.
    around: Ivl,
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
            around: at(0.0),
            lower: at(lower),
            upper: at(upper),
        }
    }

    fn range(&self) -> Ivl {
        Ivl::new(self.lower.lo, self.upper.hi)
    }

    /// The nominal value, or the limit next to it where the limits leave it out.
    fn nearest_nominal(&self) -> f64 {
        if self.nominal < self.lower.lo {
            self.lower.mid()
        } else if self.nominal > self.upper.hi {
            self.upper.mid()
        } else {
            self.nominal
        }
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

/// The result at one choice of inputs and how wide its enclosure is. Every turn widens the box it
/// carries, by up to sqrt 2 in a plane, so a long chain can end up knowing nothing.
fn known_at(chain: &Chain, measure: Measure, values: &[f64]) -> Result<(f64, f64), ChainError> {
    let value = value_at(chain, measure, values)?;
    let width = round_up(value.hi - value.lo);
    if !value.is_finite() || !width.is_finite() {
        Err(ChainError::NotFinite)
    } else if width > MAX_ROUNDING {
        Err(ChainError::TooCoarse)
    } else {
        Ok((value.mid(), width))
    }
}

/// The chain of `steps`, with `inputs` followed by 1 mm and 1° for the fixed moves and turns to take
/// a multiple of. Those are enclosed like any input, where a stored rotation would be rounded.
fn chain_of(steps: &[Step], inputs: &[Input]) -> Result<(Chain, Vec<f64>, Vec<Input>), ChainError> {
    let one = |unit| Input {
        limits: Limits {
            nominal: 1.0,
            lower: 0.0,
            upper: 0.0,
        },
        unit,
    };
    // Said before those two join the inputs, or a step could name them.
    let unknown = |step: &Step| {
        let (Step::Move(_, by) | Step::Turn(_, by)) = step;
        matches!(by, Amount::Input { input, .. } if *input >= inputs.len())
    };
    if let Some(step) = steps.iter().position(unknown) {
        return Err(ChainError::UnknownInput(step));
    }
    let mut all = inputs.to_vec();
    all.extend([one(Unit::Millimetre), one(Unit::Degree)]);
    let mut factors = Vec::with_capacity(steps.len());
    let mut take = |amount, unit: usize| match amount {
        Amount::Fixed(factor) => {
            factors.push(factor);
            inputs.len() + unit
        }
        Amount::Input { input, factor } => {
            factors.push(factor);
            input
        }
    };
    let links = steps.iter().map(|step| match *step {
        Step::Move(axis, by) => Link::Shift {
            axis,
            input: take(by, 0),
        },
        Step::Turn(axis, by) => Link::Turn {
            axis,
            input: take(by, 1),
        },
    });
    let chain = Chain::new(links.collect(), all.len())?.with_factors(factors.clone())?;
    Ok((chain, factors, all))
}

/// How far decimals stored as doubles may move the result: a shift by a rounding of itself, a turn
/// by a rounding of its angle times what follows it, and an axis by a few roundings of its length.
/// 4 units in the last place a step hold these. The rest is room for the enclosures of a chain
/// with few turns off the axes, so that its search can end; what they really add is measured
/// ([`known_at`]) and counted where it is more.
fn rounding(chain: &Chain, factors: &[f64], inputs: &[Input]) -> f64 {
    let size = |input: usize| {
        inputs.get(input).map_or(0.0, |i| {
            i.limits.nominal.abs() + cmax(i.limits.lower.abs(), i.limits.upper.abs())
        })
    };
    let (mut reach, mut steps) = (0.0, 2.0);
    for (link, factor) in chain.links().iter().zip(factors) {
        steps += 1.0;
        match *link {
            Link::Fixed(_) => {}
            Link::Shift { input, .. } => reach += size(input) * factor.abs(),
            Link::Turn { input, .. } => steps += size(input).to_radians() * factor.abs(),
        }
    }
    32.0 * f64::EPSILON * steps * reach
}

/// The farthest the chain can end from its start: its shifts laid out straight, rounded up. Turns
/// keep lengths, so this bounds every result, also where the search's own bounds grow loose.
fn reach(chain: &Chain, factors: &[f64], ranges: &[Ivl]) -> f64 {
    chain
        .links()
        .iter()
        .zip(factors)
        .fold(0.0, |sum, (link, factor)| match *link {
            Link::Shift { input, .. } => {
                let farthest = ranges.get(input).map_or(f64::INFINITY, |range| range.mag());
                round_up(sum + round_up(farthest * factor.abs()))
            }
            Link::Fixed(_) | Link::Turn { .. } => sum,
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

/// The straight-line estimate from the effects of the first `inputs.len()` inputs of the chain.
fn estimate(nominal: f64, effects: &[f64], inputs: &[Input]) -> Option<Estimate> {
    let limits: Vec<Limits> = inputs.iter().map(|i| i.limits).collect();
    let terms: Vec<linear_range::Term> = inputs
        .iter()
        .zip(effects)
        .enumerate()
        .map(|(input, (i, effect))| linear_range::Term {
            input,
            coefficient: match i.unit {
                Unit::Millimetre => *effect,
                // Per degree, as the input's own numbers are.
                Unit::Degree => effect.to_radians(),
            },
        })
        .collect();
    let sum = linear_range(0.0, &limits, &terms)?;
    let constant = nominal - sum.nominal;
    Some(Estimate {
        constant: if constant.abs() <= sum.rounding {
            0.0
        } else {
            constant
        },
        min: constant + sum.min,
        max: constant + sum.max,
    })
}

/// What is read at the end of `steps` over `inputs`, each with `lower <= upper`. A turn takes an
/// angle and a move a length; the caller sees to it.
///
/// # Errors
/// [`ChainError`]: too many steps or inputs, an input there is not, or numbers too large, also
/// where rounding could then move the result by more than a millionth of a mm.
pub fn evaluate(
    steps: &[Step],
    measure: Measure,
    inputs: &[Input],
    work: usize,
) -> Result<Evaluation, ChainError> {
    if inputs.len() > MAX_LIMITED_INPUTS {
        return Err(ChainError::TooManyInputs);
    }
    let given = inputs;
    let (chain, factors, inputs) = &chain_of(steps, given)?;
    let taken: Vec<Enclosed> = inputs.iter().map(Enclosed::new).collect();
    let nominal_at: Vec<f64> = taken.iter().map(|i| i.nominal).collect();
    let rounding = rounding(chain, factors, inputs);
    if !rounding.is_finite() {
        return Err(ChainError::NotFinite);
    }
    if rounding > MAX_ROUNDING {
        return Err(ChainError::TooCoarse);
    }
    let (nominal, _) = known_at(chain, measure, &nominal_at)?;
    // The box an exact chain is searched over, so that its range is no wider than its rounding.
    let around: Vec<Ivl> = taken.iter().map(|i| i.around).collect();
    let once = Search { gap: 0.0, work: 0 };
    let around = chain.range(measure, &around, once)?.proved();
    let width = round_up(around.hi - around.lo);
    if width > MAX_ROUNDING {
        return Err(ChainError::TooCoarse);
    }
    let rounding = cmax(rounding, width);
    let effects = match chain.effects(measure, &nominal_at) {
        _ if measure == Measure::Distance && nominal <= rounding => None,
        Err(ChainError::NoDirection) => None,
        // The fixed amounts come last and are nobody's input.
        effects => Some(
            effects?
                .by_input
                .iter()
                .take(given.len())
                .map(|e| e.mid())
                .collect::<Vec<f64>>(),
        ),
    };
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
    // The search tries the middles of what it divides. The nominal sizes, where the limits allow
    // them, and the ends the effects point to are real builds as well, and may go farther.
    let effect = |i: usize| {
        let effects = effects.as_deref();
        effects.and_then(|e| e.get(i).copied()).unwrap_or(0.0)
    };
    let nominals: Vec<f64> = taken.iter().map(Enclosed::nearest_nominal).collect();
    for (end, way) in [(&mut range.lowest, -1.0), (&mut range.highest, 1.0)] {
        let towards = taken.iter().zip(&nominals).enumerate();
        let corner = towards.map(|(i, (input, nominal))| match effect(i) * way {
            e if e > 0.0 => input.upper.mid(),
            e if e < 0.0 => input.lower.mid(),
            _ => *nominal,
        });
        for at in [nominals.clone(), corner.collect()] {
            let value = value_at(chain, measure, &at)?;
            let (reached, farther) = if way < 0.0 {
                (value.hi, value.hi < end.reached)
            } else {
                (value.lo, value.lo > end.reached)
            };
            if farther {
                (end.reached, end.at) = (reached, at);
            }
        }
    }
    let reach = reach(chain, factors, &ranges);
    let least = if measure == Measure::Distance {
        0.0
    } else {
        -reach
    };
    range.lowest.bound = cmax(range.lowest.bound, least);
    range.highest.bound = cmin(range.highest.bound, reach);
    let range_proved = range.proved();
    if !range_proved.is_finite() {
        return Err(ChainError::NotFinite);
    }

    // The search ends anywhere on a flat top. Where the nominal value or a limit does as well, it
    // is the answer someone can use. A search that ran out of work has no such top.
    let settle = |extreme: Extreme, lowest: bool| -> Result<(End, f64), ChainError> {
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
        let (here, width) = known_at(chain, measure, &at)?;
        let rounding = cmax(rounding, width);
        let mut shares = Vec::with_capacity(given.len());
        for (i, input) in taken.iter().enumerate().take(given.len()) {
            let mut back = at.clone();
            if let Some(value) = back.get_mut(i) {
                *value = input.nominal;
            }
            let share = here - known_at(chain, measure, &back)?.0;
            shares.push(if share.abs() <= rounding { 0.0 } else { share });
        }
        let place = |((input, given), value): ((&Enclosed, &Input), &f64)| match given.limits {
            Limits {
                nominal,
                lower,
                upper,
            } if lower < 0.0 && 0.0 < upper && *value == input.nominal => Place::Inside(nominal),
            _ => input.place(*value, given.unit),
        };
        let end = End {
            proved: bound,
            found: cmin(cmax(here, range_proved.lo), range_proved.hi),
            at: taken.iter().zip(given).zip(&at).map(place).collect(),
            shares,
        };
        Ok((end, rounding))
    };
    let (mut lowest, low) = settle(range.lowest, true)?;
    let (mut highest, high) = settle(range.highest, false)?;
    // An exact chain has one value, found twice a few roundings apart.
    if lowest.found > highest.found {
        let one = lowest.found * 0.5 + highest.found * 0.5;
        (lowest.found, highest.found) = (one, one);
    }
    Ok(Evaluation {
        nominal,
        rounding: cmax(rounding, cmax(low, high)),
        estimate: effects.as_deref().and_then(|e| estimate(nominal, e, given)),
        effects,
        lowest,
        highest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn by(input: usize) -> Amount {
        Amount::Input { input, factor: 1.0 }
    }

    fn shift(axis: UnitVec3, input: usize) -> Step {
        Step::Move(axis, by(input))
    }

    fn turn(axis: UnitVec3, input: usize) -> Step {
        Step::Turn(axis, by(input))
    }

    fn run(steps: &[Step], measure: Measure, inputs: &[Input]) -> Evaluation {
        evaluate(steps, measure, inputs, 200_000).unwrap()
    }

    fn assert_near(value: f64, exact: f64) {
        assert!((value - exact).abs() < 1e-11, "{value} is not {exact}");
    }

    fn assert_closed(e: &Evaluation) {
        for end in [&e.lowest, &e.highest] {
            assert!((end.proved - end.found).abs() <= e.rounding, "{e:?}");
        }
        assert!(e.rounding < 1e-10, "{e:?}");
    }

    /// 100 mm at 0° ±1°: 100 cos a is highest at 0°, inside, and lowest at both ends;
    /// 100 sin 1° is 1.7452406437.
    #[test]
    fn a_turning_link_is_longest_inside_its_tolerance() {
        let links = vec![turn(UnitVec3::Z, 0), shift(UnitVec3::X, 1)];
        let inputs = [degrees(0.0, 1.0), mm(100.0, 0.0)];
        let x = run(&links, Measure::Along(UnitVec3::X), &inputs);
        assert_closed(&x);
        assert!((x.highest.proved - 100.0).abs() < 1e-11);
        assert_eq!(x.highest.at[0], Place::Inside(0.0));
        assert_eq!(x.highest.shares, [0.0, 0.0]);
        assert!((x.lowest.proved - 99.984_769_515_639_12).abs() < 1e-11);
        assert!((x.lowest.shares[0] + 0.015_230_484_360_88).abs() < 1e-11);
        let y = run(&links, Measure::Along(UnitVec3::Y), &inputs);
        assert_closed(&y);
        assert!((y.lowest.proved + 1.745_240_643_728_351).abs() < 1e-11);
        assert!((y.highest.proved - 1.745_240_643_728_351).abs() < 1e-11);
        assert_eq!(
            (y.lowest.at[0], y.highest.at[0]),
            (Place::Lower, Place::Upper)
        );
        assert!((y.effects.as_ref().unwrap()[0] - 100.0).abs() < 1e-11);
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
        let e = run(
            &links,
            Measure::Along(UnitVec3::X),
            &[angle, mm(100.0, 0.0)],
        );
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
            assert_closed(&run(&links, measure, &inputs));
        }
    }

    /// Three arms of 10 ± 0.5 mm that turn freely end at most 31.5 mm away, however little work is
    /// allowed, and no nearer than 0.
    #[test]
    fn an_unfinished_search_keeps_to_the_chains_length() {
        let links = (0..3).flat_map(|i| [turn(UnitVec3::Z, i), shift(UnitVec3::X, 3)]);
        let links: Vec<Step> = links.collect();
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
            let e = evaluate(&links, measure, &inputs, 0).unwrap();
            assert!((e.lowest.proved - least).abs() < 1e-12, "{e:?}");
            assert!((e.highest.proved - 31.5).abs() < 1e-12, "{e:?}");
        }
    }

    /// The two arms of #36601: 3 ± 0.1 and 4 ± 0.1 mm at 90 ± 1°. By the law of cosines the free
    /// ends are sqrt(a² + b² - 2ab cos(180° - w)) apart: 4.819256 mm for short arms at 91° and
    /// 5.183015 mm for long ones at 89°. The estimate is 5 ± (0.06 + 0.08 + 2.4 rad(1°)).
    #[test]
    fn two_arms_reach_their_farthest_at_a_corner_past_the_estimate() {
        let arms = [
            shift(UnitVec3::X, 0),
            turn(UnitVec3::Z, 1),
            shift(UnitVec3::X, 2),
        ];
        let e = run(
            &arms,
            Measure::Distance,
            &[mm(3.0, 0.1), degrees(90.0, 1.0), mm(4.0, 0.1)],
        );
        assert_closed(&e);
        // cos 89°, and cos 91° with the other sign.
        let cos = 0.017_452_406_437_283_512;
        let apart = |a: f64, b: f64, cos: f64| (a * a + b * b + 2.0 * a * b * cos).sqrt();
        assert_near(e.nominal, 5.0);
        assert_near(e.lowest.proved, apart(2.9, 3.9, -cos));
        assert_near(e.highest.proved, apart(3.1, 4.1, cos));
        assert!((e.lowest.proved - 4.819_256).abs() < 1e-6);
        assert!((e.highest.proved - 5.183_015).abs() < 1e-6);
        assert_eq!(e.lowest.at, [Place::Lower, Place::Upper, Place::Lower]);
        assert_eq!(e.highest.at, [Place::Upper, Place::Lower, Place::Upper]);
        let wide = 0.14 + 2.4_f64 * 1.0_f64.to_radians();
        let estimate = e.estimate.unwrap();
        assert_near(estimate.min, 5.0 - wide);
        assert_near(estimate.max, 5.0 + wide);
        // 5 - 0.6 * 3 - 0.8 * 4 + 2.4 * pi / 2
        assert_near(estimate.constant, 1.2 * PI);
    }

    /// 100 mm along x turned by 1° about y ends at z = -100 sin 1°, -100 mm per radian at 0°. With
    /// the pivot at the measured point the turn does nothing. Turn then move is not move then turn.
    #[test]
    fn a_turn_acts_about_its_pivot() {
        let arm = |fixed: f64| Step::Move(UnitVec3::X, Amount::Fixed(fixed));
        let tilt = turn(UnitVec3::Y, 0);
        let z = Measure::Along(UnitVec3::Z);
        let at = |steps: &[Step], angle: f64| run(steps, z, &[degrees(angle, 0.0)]);
        assert_near(at(&[tilt, arm(100.0)], 1.0).nominal, -1.745_240_643_728_351);
        assert_near(at(&[tilt, arm(100.0)], 0.0).effects.unwrap()[0], -100.0);
        let e = at(&[arm(100.0), tilt], 1.0);
        assert_near(e.nominal, 0.0);
        assert_near(e.effects.unwrap()[0], 0.0);
    }

    /// Moving and turning the whole chain together with the direction it is read along changes
    /// nothing but by what the move adds along that direction.
    #[test]
    fn a_common_placement_leaves_the_reading() {
        let inputs = [mm(20.0, 0.2), degrees(35.0, 0.5), mm(12.0, 0.1)];
        let arms = [
            shift(UnitVec3::X, 0),
            turn(UnitVec3::Y, 1),
            shift(UnitVec3::X, 2),
        ];
        let alone = run(&arms, Measure::Along(UnitVec3::X), &inputs);
        // A quarter turn about z takes x to y; 7 mm along z is square to both.
        let mut moved = vec![
            Step::Move(UnitVec3::Z, Amount::Fixed(7.0)),
            Step::Turn(UnitVec3::Z, Amount::Fixed(90.0)),
        ];
        moved.extend(arms);
        let moved = run(&moved, Measure::Along(UnitVec3::Y), &inputs);
        assert_near(moved.nominal, alone.nominal);
        assert_near(moved.lowest.proved, alone.lowest.proved);
        assert_near(moved.highest.proved, alone.highest.proved);
    }

    /// Twelve arms of 10 mm at 0° -1°/+5° lie straight at nominal, 120 mm along x, which is the
    /// farthest there is: found, though it is not in the middle of the limits.
    #[test]
    fn the_nominal_sizes_are_always_tried() {
        let mut inputs = vec![degrees(0.0, 0.0); 12];
        for input in &mut inputs {
            (input.limits.lower, input.limits.upper) = (-1.0, 5.0);
        }
        let arm = Step::Move(UnitVec3::X, Amount::Fixed(10.0));
        let steps: Vec<Step> = (0..12).flat_map(|i| [turn(UnitVec3::Z, i), arm]).collect();
        let e = run(&steps, Measure::Along(UnitVec3::X), &inputs);
        assert_near(e.highest.found, 120.0);
        assert_near(e.highest.proved, 120.0);
        assert_eq!(e.highest.at, vec![Place::Inside(0.0); 12]);
    }

    /// An eccentricity of 0 to 0.1 mm turned by ±180° reaches x = -0.1, which takes both: put back
    /// to nominal, the turn leaves +0.1 and the eccentricity 0.
    #[test]
    fn inputs_that_only_act_together_both_have_a_share() {
        let mut offset = mm(0.0, 0.1);
        offset.limits.lower = 0.0;
        let steps = [turn(UnitVec3::Z, 0), shift(UnitVec3::X, 1)];
        let e = run(
            &steps,
            Measure::Along(UnitVec3::X),
            &[degrees(0.0, 180.0), offset],
        );
        assert_near(e.lowest.found, -0.1);
        assert_near(e.lowest.shares[0], -0.2);
        assert_near(e.lowest.shares[1], -0.1);
    }

    /// Rounding speaks for a limit that is reached, so it may not grow with the numbers: 10 mm,
    /// 1e16 turns of a nominal 1° held to 0°, 10 mm is refused, and so is a length of 1e200 mm.
    #[test]
    fn numbers_too_large_to_compare_are_refused() {
        let mut held = degrees(1.0, 0.0);
        (held.limits.lower, held.limits.upper) = (-1.0, -1.0);
        let arm = Step::Move(UnitVec3::X, Amount::Fixed(10.0));
        let far = Amount::Input {
            input: 0,
            factor: 1e16,
        };
        let ask = |steps: &[Step], input| {
            evaluate(steps, Measure::Distance, &[input], 1_000).map(|e| e.nominal)
        };
        let refused = ask(&[arm, Step::Turn(UnitVec3::Z, far), arm], held);
        assert_eq!(refused, Err(ChainError::TooCoarse));
        let mut long = mm(0.0, 0.0);
        (long.limits.lower, long.limits.upper) = (1e200, 2e200);
        let up = Step::Move(UnitVec3::Y, Amount::Fixed(1.0));
        assert_eq!(
            ask(&[shift(UnitVec3::X, 0), up], long),
            Err(ChainError::TooCoarse)
        );
    }

    /// A chain of `n` arms of 10 mm, each turned by `angle` degrees against the one before.
    fn curl(n: usize, angle: f64) -> Vec<Step> {
        let turned = Step::Turn(UnitVec3::Z, Amount::Fixed(angle));
        let arm = Step::Move(UnitVec3::X, Amount::Fixed(10.0));
        (0..n).flat_map(|_| [turned, arm]).collect()
    }

    /// A ring of 24 arms at 15° closes, and its rounding covers what the enclosures add to 0.
    #[test]
    fn a_closed_ring_is_zero_to_within_its_rounding() {
        let e = evaluate(&curl(24, 15.0), Measure::Distance, &[], 100_000).unwrap();
        assert!(
            e.nominal <= e.rounding && e.highest.proved <= e.rounding,
            "{e:?}"
        );
        assert!(e.rounding < 1e-8 && e.effects.is_none(), "{e:?}");
        assert!(
            0.0 <= e.lowest.found && e.lowest.found <= e.highest.found,
            "{e:?}"
        );
    }

    /// Each turn of 45° widens an enclosure by sqrt 2. 40 arms go five times round and are known
    /// well enough; 100 arms, 10 / sin 22.5° = 26.131 mm away, are not, and must not be answered.
    #[test]
    fn a_chain_whose_enclosure_grows_too_wide_is_refused() {
        let ask = |n| evaluate(&curl(n, 45.0), Measure::Distance, &[], 100_000);
        assert!(ask(40).unwrap().nominal < 1e-6);
        assert_eq!(ask(100).map(|e| e.nominal), Err(ChainError::TooCoarse));
        // Straight arms widen nothing.
        let straight = evaluate(&curl(100, 0.0), Measure::Distance, &[], 100_000).unwrap();
        assert!((straight.nominal - 1000.0).abs() < 1e-9, "{straight:?}");
    }

    /// 3 mm, 90° and 4 mm, all exact: both ends are found at the one distance there is.
    #[test]
    fn an_exact_chain_finds_one_value() {
        let arms = [
            shift(UnitVec3::X, 0),
            turn(UnitVec3::Z, 1),
            shift(UnitVec3::X, 2),
        ];
        let e = run(
            &arms,
            Measure::Distance,
            &[mm(3.0, 0.0), degrees(90.0, 0.0), mm(4.0, 0.0)],
        );
        assert!(
            e.lowest.proved <= e.lowest.found && e.lowest.found <= e.highest.found,
            "{e:?}"
        );
        assert!(e.highest.found <= e.highest.proved, "{e:?}");
        assert_near(e.lowest.found, 5.0);
        assert_near(e.highest.found, 5.0);
    }

    #[test]
    fn a_direction_may_have_any_length() {
        for length in [1e-320, 1e-10, 1.0, 1e200, f64::MAX] {
            let unit = direction([length, 0.0, -length]).unwrap();
            assert!(
                (unit.x - 0.5_f64.sqrt()).abs() < 1e-3 && unit.z == -unit.x,
                "{length}"
            );
        }
        for none in [[0.0; 3], [f64::NAN, 1.0, 0.0], [f64::INFINITY, 0.0, 0.0]] {
            assert_eq!(direction(none), None);
        }
    }

    /// One input at two scales is one quantity: 2 a - a / 2 over 10 ± 1 is 15 ± 1.5.
    #[test]
    fn an_input_keeps_its_factors() {
        let take = |factor| Step::Move(UnitVec3::X, Amount::Input { input: 0, factor });
        let e = run(
            &[take(2.0), take(-0.5)],
            Measure::Along(UnitVec3::X),
            &[mm(10.0, 1.0)],
        );
        assert_near(e.lowest.proved, 13.5);
        assert_near(e.highest.proved, 16.5);
        assert_near(e.effects.unwrap()[0], 1.5);
        assert_eq!(e.estimate.unwrap().constant, 0.0);
    }

    /// The 1 mm and 1° that fixed steps take a multiple of are not the caller's to name.
    #[test]
    fn a_step_names_only_the_inputs_given() {
        let ask = |steps: &[Step], inputs: &[Input]| {
            evaluate(steps, Measure::Distance, inputs, 0).map(|e| e.nominal)
        };
        let (to, about) = (shift(UnitVec3::X, 0), turn(UnitVec3::Z, 1));
        assert_eq!(ask(&[to], &[]), Err(ChainError::UnknownInput(0)));
        let one = [mm(1.0, 0.0)];
        assert_eq!(ask(&[to, about], &one), Err(ChainError::UnknownInput(1)));
        let fixed = Step::Move(UnitVec3::X, Amount::Fixed(2.0));
        assert_near(ask(&[fixed], &[]).unwrap(), 2.0);
    }

    /// Out and back by 0.3 ± 0.1 mm each ends 0 to 0.2 mm away. At 0 a distance has no direction, so
    /// no effects, but it has its range.
    #[test]
    fn a_closed_chain_has_a_range_and_no_effects() {
        let back = UnitVec3::new(Vec3::new(-1.0, 0.0, 0.0)).unwrap();
        let ask = |measure, size: f64| {
            let steps = [shift(UnitVec3::X, 0), shift(back, 1)];
            evaluate(&steps, measure, &[mm(size, 0.1), mm(size, 0.1)], 10_000)
        };
        let e = ask(Measure::Distance, 0.3).unwrap();
        assert_eq!((&e.effects, &e.estimate), (&None, &None));
        assert!(e.nominal.abs() < 1e-12 && e.lowest.proved == 0.0, "{e:?}");
        assert_near(e.highest.found, 0.2);
        assert!(e.highest.proved >= 0.2 && e.highest.proved < 0.2 + 1e-9);
        assert_eq!(ask(Measure::Along(UnitVec3::X), 0.3).unwrap().nominal, 0.0);
        assert!(ask(Measure::Along(UnitVec3::X), 1.7e308).is_err());
        // A chain that goes nowhere has no size to round either.
        let still = evaluate(&[], Measure::Distance, &[], 0).unwrap();
        assert!(still.effects.is_none() && still.rounding < 1e-100);
        assert!(still.nominal < 1e-100 && still.highest.proved < 1e-100);
        let many = vec![mm(1.0, 0.0); MAX_LIMITED_INPUTS + 1];
        let refused = evaluate(&[], Measure::Distance, &many, 0).map(|e| e.nominal);
        assert_eq!(refused, Err(ChainError::TooManyInputs));
    }
}
