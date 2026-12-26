//! A closing dimension read at the end of a chain of moves and turns, in a plane or in space.

use std::collections::BTreeMap;
use std::fmt;

use cad_geom::limited_chain::{self, End, Input};
use cad_geom::linear_range;
use cad_geom::placement_chain::{self as placed, ChainError};
use cad_geom::values::UnitVec3;

use super::{EquationKind, Term};
use crate::study::{Closing, ClosingRefusal, Estimate, Influence, Limit, MAX_ANGLE, Place, Range, Unit, Variable};

/// Most steps of one chain, a move counted once for each axis it goes along.
pub const MAX_STEPS: usize = placed::MAX_LINKS;
/// Most different variables of one chain.
pub const MAX_CHAIN_VARIABLES: usize = limited_chain::MAX_LIMITED_INPUTS;
/// The work spent on each end of the range before a limit may stay undecided.
const WORK: usize = 100_000;

/// An axis of the frame a step starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

    fn unit(self) -> UnitVec3 {
        match self {
            Self::X => UnitVec3::X,
            Self::Y => UnitVec3::Y,
            Self::Z => UnitVec3::Z,
        }
    }
}

impl fmt::Display for Axis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
        })
    }
}

/// The plane a flat chain keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plane {
    Xy,
    Yz,
    Zx,
}

impl Plane {
    fn normal(self) -> Axis {
        match self {
            Self::Xy => Axis::Z,
            Self::Yz => Axis::X,
            Self::Zx => Axis::Y,
        }
    }
}

impl fmt::Display for Plane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Xy => "xy",
            Self::Yz => "yz",
            Self::Zx => "zx",
        })
    }
}

/// How far a step goes: mm for a move, degrees for a turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Amount {
    Fixed(f64),
    /// A variable times its coefficient.
    Variable(Term),
}

impl Amount {
    /// Whether a step by it stays where it is, and so in every plane.
    fn is_nothing(self) -> bool {
        matches!(self, Self::Fixed(size) if size == 0.0)
    }
}

/// One step of a chain, in the frame the steps before it lead to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Moves along x, y and z. An axis without an amount is not moved along.
    Move([Option<Amount>; 3]),
    /// Turns about an axis through the current point, right-handed.
    Turn { about: Axis, by: Amount },
}

/// What is read at the chain's end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Read {
    /// The distance from the base.
    Distance,
    /// The position along a direction of the base's frame, whose length does not matter.
    Along([f64; 3]),
}

/// A run of steps from a base to the measured point. A variable in several steps is one dimension
/// of one part.
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    /// The plane every step must keep to. Without one the chain is free in space.
    pub plane: Option<Plane>,
    pub steps: Vec<Step>,
    pub read: Read,
}

/// The steps for the maths, and which variable each of its inputs is.
struct Placed<'a> {
    variables: &'a [Variable],
    steps: Vec<limited_chain::Step>,
    used: Vec<usize>,
    numbers: BTreeMap<usize, usize>,
}

impl Placed<'_> {
    /// Adds a move or a turn. `step` is the row it came from.
    fn add(&mut self, step: usize, axis: Axis, amount: Amount, unit: Unit) -> Result<(), ClosingRefusal> {
        let by = match amount {
            Amount::Fixed(size) => {
                if !size.is_finite() {
                    return Err(ClosingRefusal::StepSize { step });
                }
                self.check_turn(step, unit, size)?;
                if size == 0.0 {
                    return Ok(());
                }
                limited_chain::Amount::Fixed(size)
            }
            Amount::Variable(Term { variable: index, coefficient }) => {
                let variable = self.variables.get(index).ok_or(ClosingRefusal::NoSuchStepVariable { step })?;
                if !coefficient.is_finite() || coefficient == 0.0 {
                    return Err(ClosingRefusal::StepCoefficient { step });
                }
                match (unit, variable.unit) {
                    (Unit::Millimetre, Unit::Degree) => return Err(ClosingRefusal::MoveByAngle { step }),
                    (Unit::Degree, Unit::Millimetre) => return Err(ClosingRefusal::TurnByLength { step }),
                    _ => {}
                }
                for size in [variable.at(Limit::Lower), variable.nominal, variable.at(Limit::Upper)] {
                    self.check_turn(step, unit, size * coefficient)?;
                }
                let input = *self.numbers.entry(index).or_insert_with(|| {
                    self.used.push(index);
                    self.used.len() - 1
                });
                limited_chain::Amount::Input { input, factor: coefficient }
            }
        };
        if self.steps.len() >= MAX_STEPS {
            return Err(ClosingRefusal::TooManySteps);
        }
        self.steps.push(match unit {
            Unit::Millimetre => limited_chain::Step::Move(axis.unit(), by),
            Unit::Degree => limited_chain::Step::Turn(axis.unit(), by),
        });
        Ok(())
    }

    fn check_turn(&self, step: usize, unit: Unit, size: f64) -> Result<(), ClosingRefusal> {
        if unit == Unit::Degree && size.abs() > MAX_ANGLE { Err(ClosingRefusal::TurnTooFar { step }) } else { Ok(()) }
    }
}

impl Chain {
    fn placed<'a>(&self, variables: &'a [Variable]) -> Result<Placed<'a>, ClosingRefusal> {
        match self.steps.len() {
            0 => return Err(ClosingRefusal::NoSteps),
            1..=MAX_STEPS => {}
            _ => return Err(ClosingRefusal::TooManySteps),
        }
        let normal = self.plane.map(|plane| (plane, plane.normal()));
        let mut placed = Placed { variables, steps: Vec::new(), used: Vec::new(), numbers: BTreeMap::new() };
        for (step, s) in self.steps.iter().enumerate() {
            match *s {
                Step::Move(amounts) => {
                    if amounts.iter().all(Option::is_none) {
                        return Err(ClosingRefusal::EmptyMove { step });
                    }
                    for (axis, amount) in Axis::ALL.into_iter().zip(amounts) {
                        let Some(amount) = amount else { continue };
                        if let Some((plane, _)) = normal.filter(|(_, normal)| *normal == axis && !amount.is_nothing()) {
                            return Err(ClosingRefusal::MoveLeavesPlane { step, axis, plane });
                        }
                        placed.add(step, axis, amount, Unit::Millimetre)?;
                    }
                }
                Step::Turn { about, by } => {
                    if let Some((plane, _)) = normal.filter(|(_, normal)| *normal != about && !by.is_nothing()) {
                        return Err(ClosingRefusal::TurnLeavesPlane { step, axis: about, plane });
                    }
                    placed.add(step, about, by, Unit::Degree)?;
                }
            }
        }
        Ok(placed)
    }

    fn measure(&self) -> Result<placed::Measure, ClosingRefusal> {
        let Read::Along([x, y, z]) = self.read else { return Ok(placed::Measure::Distance) };
        let direction = limited_chain::direction([x, y, z]).ok_or(ClosingRefusal::ReadDirection)?;
        if let Some(plane) = self.plane {
            let across = match plane.normal() {
                Axis::X => x,
                Axis::Y => y,
                Axis::Z => z,
            };
            if across != 0.0 {
                return Err(ClosingRefusal::ReadLeavesPlane { plane });
            }
        }
        Ok(placed::Measure::Along(direction))
    }
}

fn input(variable: &Variable) -> Input {
    let limits = linear_range::Input { nominal: variable.nominal, lower: variable.limits.lower, upper: variable.limits.upper };
    Input { limits, unit: variable.unit }
}

/// Where and how far `end` has the input numbered `index`.
fn part(end: &End, index: usize) -> Option<(Place, f64)> {
    let place = match *end.at.get(index)? {
        limited_chain::Place::Lower => Place::At(Limit::Lower),
        limited_chain::Place::Upper => Place::At(Limit::Upper),
        limited_chain::Place::Inside(size) => Place::Inside(size),
    };
    Some((place, *end.shares.get(index)?))
}

/// The steps, axes and counts are checked before the maths sees them, so what is left is size.
fn refusal(why: ChainError) -> ClosingRefusal {
    match why {
        ChainError::TooManyInputs => ClosingRefusal::TooManyChainVariables,
        ChainError::TooCoarse => ClosingRefusal::TooCoarse,
        _ => ClosingRefusal::Overflow,
    }
}

impl EquationKind for Chain {
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal> {
        let Placed { steps, used, .. } = self.placed(variables)?;
        let measure = self.measure()?;
        let inputs: Vec<Input> = used.iter().filter_map(|&v| variables.get(v).map(input)).collect();
        let found = limited_chain::evaluate(&steps, measure, &inputs, WORK).map_err(refusal)?;
        let influences = used.iter().enumerate().filter_map(|(i, &variable)| {
            let ((min_at, to_min), (max_at, to_max)) = (part(&found.lowest, i)?, part(&found.highest, i)?);
            let sensitivity = found.effects.as_ref().and_then(|effects| effects.get(i).copied());
            Some(Influence { variable, sensitivity, min_at, max_at, to_min, to_max })
        });
        Ok(Closing {
            nominal: found.nominal,
            range: Range { min: found.lowest.proved, max: found.highest.proved },
            found: Range { min: found.lowest.found, max: found.highest.found },
            rounding: found.rounding,
            influences: influences.collect(),
            estimate: found.estimate.map(|e| Estimate { constant: e.constant, range: Range { min: e.min, max: e.max } }),
        })
    }
}
