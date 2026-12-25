//! A closing dimension read at the end of a chain of shifts and turns, in a plane or in space.

use std::collections::BTreeMap;

use cad_geom::limited_chain::{self, End, Input};
use cad_geom::linear_range;
use cad_geom::placement_chain::{self as placed, ChainError};
use cad_geom::values::UnitVec3;
use cad_values::Vec3;

use super::EquationKind;
use crate::study::{Closing, ClosingRefusal, Influence, Limit, Place, Range, Unit, Variable};

/// Most links of one chain.
pub const MAX_LINKS: usize = placed::MAX_LINKS;
/// Most different variables of one chain.
pub const MAX_CHAIN_VARIABLES: usize = placed::MAX_INPUTS;
/// The steps spent on each end of the range before a limit may stay undecided.
const WORK: usize = 100_000;

/// A direction by its three components. It need not have length 1.
pub type Direction = [f64; 3];

/// What a link does with its variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Moves along the axis by a length.
    Shift,
    /// Turns about the axis by an angle, right-handed.
    Turn,
}

/// One step of the chain, in the frame the step before it leaves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub motion: Motion,
    /// The variable's index in the study.
    pub variable: usize,
    pub axis: Direction,
}

/// The length read at the chain's end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measure {
    /// The end's distance from the start.
    Distance,
    /// The end's coordinate along a direction of the start frame.
    Along(Direction),
}

/// A run of links. One whose shifts lie in a plane and whose turns are about its normal is flat;
/// it needs no kind of its own. A variable in several links is one dimension of one part.
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    pub links: Vec<Link>,
    pub measure: Measure,
}

fn unit([x, y, z]: Direction) -> Option<UnitVec3> {
    UnitVec3::new(Vec3::new(x, y, z))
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
    Some((place, *end.alone.get(index)?))
}

impl Chain {
    /// The chain for the maths, and the study's index of each of its inputs.
    fn placed(&self, variables: &[Variable]) -> Result<(placed::Chain, Vec<usize>), ClosingRefusal> {
        match self.links.len() {
            0 => return Err(ClosingRefusal::NoLinks),
            1..=MAX_LINKS => {}
            _ => return Err(ClosingRefusal::TooManyLinks),
        }
        let mut used: Vec<usize> = Vec::new();
        let mut numbers: BTreeMap<usize, usize> = BTreeMap::new();
        let mut links = Vec::with_capacity(self.links.len());
        for (link, l) in self.links.iter().enumerate() {
            let variable = variables.get(l.variable).ok_or(ClosingRefusal::NoSuchLinkVariable { link })?;
            let axis = unit(l.axis).ok_or(ClosingRefusal::LinkAxis { link })?;
            let input = *numbers.entry(l.variable).or_insert_with(|| {
                used.push(l.variable);
                used.len() - 1
            });
            links.push(match (l.motion, variable.unit) {
                (Motion::Shift, Unit::Millimetre) => placed::Link::Shift { axis, input },
                (Motion::Turn, Unit::Degree) => placed::Link::Turn { axis, input },
                (Motion::Shift, Unit::Degree) => return Err(ClosingRefusal::ShiftByAngle { link }),
                (Motion::Turn, Unit::Millimetre) => return Err(ClosingRefusal::TurnByLength { link }),
            });
        }
        let chain = placed::Chain::new(links, used.len()).map_err(refusal)?;
        Ok((chain, used))
    }
}

/// The links, axes and counts are checked before the maths sees them, so what is left is size.
fn refusal(why: ChainError) -> ClosingRefusal {
    match why {
        ChainError::NoDirection => ClosingRefusal::NoDirection,
        ChainError::TooManyInputs => ClosingRefusal::TooManyChainVariables,
        _ => ClosingRefusal::Overflow,
    }
}

impl EquationKind for Chain {
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal> {
        let (chain, used) = self.placed(variables)?;
        let measure = match self.measure {
            Measure::Distance => placed::Measure::Distance,
            Measure::Along(direction) => placed::Measure::Along(unit(direction).ok_or(ClosingRefusal::MeasureDirection)?),
        };
        let inputs: Vec<Input> = used.iter().filter_map(|&v| variables.get(v).map(input)).collect();
        let found = limited_chain::evaluate(&chain, measure, &inputs, WORK).map_err(refusal)?;
        let influences = used.iter().zip(&found.effects).enumerate().filter_map(|(i, (&variable, &sensitivity))| {
            let ((min_at, to_min), (max_at, to_max)) = (part(&found.lowest, i)?, part(&found.highest, i)?);
            Some(Influence { variable, sensitivity, min_at, max_at, to_min, to_max })
        });
        Ok(Closing {
            nominal: found.nominal,
            range: Range { min: found.lowest.proved, max: found.highest.proved },
            reached: Range { min: found.lowest.reached, max: found.highest.reached },
            rounding: found.rounding,
            influences: influences.collect(),
        })
    }
}
