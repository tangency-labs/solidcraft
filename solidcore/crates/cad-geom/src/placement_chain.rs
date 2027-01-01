//! Where a chain of placements ends, how much each number in it moves that end, and the range the
//! end is proved to stay in while the numbers vary (a tolerance chain, in the plane or in space).
//!
//! A [`Chain`] is a run of [`Link`]s. Each is given in the frame the link before it leaves, the
//! first in the chain's start frame: a fixed placement ([`Rigid3`]), a shift along an axis, or a
//! turn about an axis through the current origin. A shift or a turn takes its amount from a
//! numbered input, and several links may share one. Lengths are in mm and angles in radians, so a
//! turn's effect on a length is in mm per radian. A planar chain is one whose shifts lie in a plane
//! and whose turns are about its normal; it needs no code of its own.
//!
//! The chain's result is one number read at its end ([`Measure`]). Its value, effects and range
//! are computed with [`Ivl`], whose every operation rounds outward, so each interval returned here
//! holds the exact result for the inputs given. An axis stands for the exact unit vector along the
//! [`UnitVec3`] given, so a turn is a turn without the rounding of its axis.
//!
//! The range is found by dividing the box of inputs (branch and bound). On each part, an input
//! whose effect keeps one sign is set to the end that is extreme; the others are bounded by the
//! smaller of the value's own enclosure and its mean value form, `f(m) + f'(X) (X - m)`. So an
//! extreme inside a tolerance is found as well as one at its ends. The division stops at a
//! documented amount of work, and what is not proved by then is reported as not proved.
//!
//! [`Chain::project`] gives the signed linear equation near a working position, in terms of
//! the physical inputs that drive the chain. It gives no bound on the nonlinear remainder.
//!
//! Deviations: none (no upstream counterpart). No recursion.

pub mod projection;

use std::collections::BinaryHeap;

use cad_values::Vec3;

use crate::interval::box3::{self, Box3};
use crate::interval::{Ivl, cmax, cmin, round_up, sin_cos_certified};
use crate::path::rotate_about;
use crate::rigid::Rigid3;
use crate::values::UnitVec3;

pub mod round_pin;

/// The most links a chain may have.
pub const MAX_LINKS: usize = 256;
/// The most inputs a chain may have.
pub const MAX_INPUTS: usize = 64;
/// The most [`Search::work`] a search does, whatever it is asked for.
pub const MAX_WORK: usize = 1_000_000;
/// The most parts of the input box a search keeps, whatever its work: with [`MAX_INPUTS`] this
/// bounds its memory to about 16 MB.
const MAX_PARTS: usize = 16_384;

/// One step of a [`Chain`], in the frame the step before it leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    /// A placement that does not vary.
    Fixed(Rigid3),
    /// A shift along `axis` by the input numbered `input`, in mm.
    Shift {
        /// The direction of the shift.
        axis: UnitVec3,
        /// The input that gives its length.
        input: usize,
    },
    /// A right-handed turn about `axis` through the current origin by the input numbered `input`,
    /// in radians.
    Turn {
        /// The axis of the turn.
        axis: UnitVec3,
        /// The input that gives its angle.
        input: usize,
    },
}

/// The number read at the end of a chain, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measure {
    /// The end's coordinate along a direction of the start frame.
    Along(UnitVec3),
    /// The end's distance from the chain's start.
    Distance,
}

/// Why a chain, or a question about one, is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// More than [`MAX_LINKS`] links.
    TooManyLinks,
    /// More than [`MAX_INPUTS`] inputs.
    TooManyInputs,
    /// The link at this index names an input the chain does not have.
    UnknownInput(usize),
    /// The fixed placement at this index is not a rigid motion with finite numbers.
    BadPlacement(usize),
    /// Not one value or range for each input.
    InputCount {
        /// The inputs the chain has.
        expected: usize,
        /// The values or ranges given.
        given: usize,
    },
    /// The value or range of the input at this index is not finite, or its ends are out of order.
    BadInput(usize),
    /// The limits are not numbers in order.
    BadLimits,
    /// The search's gap is negative or not finite.
    BadGap,
    /// The chain may end on its start, where a distance has no derivative.
    NoDirection,
    /// The numbers are too large for a finite result.
    NotFinite,
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooManyLinks => write!(f, "the chain has more than {MAX_LINKS} links"),
            Self::TooManyInputs => write!(f, "the chain has more than {MAX_INPUTS} inputs"),
            Self::UnknownInput(link) => {
                write!(f, "link {link} uses an input the chain does not have")
            }
            Self::BadPlacement(link) => write!(f, "link {link} is not a rigid placement"),
            Self::InputCount { expected, given } => {
                write!(f, "the chain has {expected} inputs, but {given} were given")
            }
            Self::BadInput(input) => write!(f, "input {input} is not a finite value or range"),
            Self::BadLimits => f.write_str("the limits are not numbers in order"),
            Self::BadGap => f.write_str("the gap is negative or not finite"),
            Self::NoDirection => {
                f.write_str("the chain ends on its start, where a distance has no derivative")
            }
            Self::NotFinite => f.write_str("the chain's numbers are too large"),
        }
    }
}

impl std::error::Error for ChainError {}

/// How long a range is searched for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Search {
    /// Stop once an extreme is known to within this, in mm.
    pub gap: f64,
    /// Stop after about this many steps for each extreme, one step being one link or input
    /// evaluated once. At most [`MAX_WORK`] is used.
    pub work: usize,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            gap: 1e-9,
            work: 200_000,
        }
    }
}

/// A chain's result at given inputs, and how fast each input moves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Effects {
    /// Holds the result.
    pub value: Ivl,
    /// For each input, holds the result's derivative by it: mm per mm for a shift, mm per radian
    /// for a turn, summed over the links that share the input.
    pub by_input: Vec<Ivl>,
}

/// One end of a range: the exact extreme lies between `bound` and `reached`.
#[derive(Clone, Debug, PartialEq)]
pub struct Extreme {
    /// No inputs in the ranges take the result past this. Infinite when nothing is proved.
    pub bound: f64,
    /// The inputs `at` take the result at least this far.
    pub reached: f64,
    /// The inputs, inside their ranges, that reach it.
    pub at: Vec<f64>,
}

impl Extreme {
    /// How much is left open between what is proved and what is reached.
    #[must_use]
    pub fn gap(&self) -> f64 {
        round_up((self.bound - self.reached).abs())
    }
}

/// The range of a chain's result.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    /// The low end.
    pub lowest: Extreme,
    /// The high end.
    pub highest: Extreme,
}

impl Range {
    /// The interval the result is proved to stay in.
    #[must_use]
    pub fn proved(&self) -> Ivl {
        Ivl::new(self.lowest.bound, self.highest.bound)
    }
}

/// Whether a chain's result stays within limits.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Proved: every choice of inputs keeps the result within the limits.
    Within(Range),
    /// Proved: the inputs `at`, inside their ranges, take the result out of the limits.
    Outside {
        /// The inputs.
        at: Vec<f64>,
        /// Holds the result there.
        value: Ivl,
    },
    /// Neither is proved: the work ran out, or the result comes closer to a limit than rounding
    /// can tell. The range says what is known.
    Undecided(Range),
}

/// A run of placements whose end depends on numbered inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    links: Vec<Link>,
    inputs: usize,
}

/// A link's numbers on one part of the input box.
#[derive(Clone, Copy)]
enum Step {
    Fixed {
        axes: [Box3; 3],
        shift: Box3,
    },
    Shift {
        axis: Box3,
        by: Ivl,
        input: usize,
    },
    Turn {
        axis: Box3,
        sin: Ivl,
        cos: Ivl,
        input: usize,
    },
}

/// The exact unit vector along `v`, enclosed.
fn unit(v: UnitVec3) -> Box3 {
    let [x, y, z]: [f64; 3] = v.vec().into();
    let v = [x, y, z].map(Ivl::from);
    let length = box3::norm(v);
    v.map(|c| c.div_ulp(length))
}

/// The part two enclosures of one quantity share.
fn both(a: Ivl, b: Ivl) -> Ivl {
    Ivl::new(cmax(a.lo, b.lo), cmin(a.hi, b.hi))
}

fn negated(x: Ivl) -> Ivl {
    Ivl::new(-x.hi, -x.lo)
}

/// The middle of `x`, inside it.
fn middle(x: Ivl) -> f64 {
    (x.lo * 0.5 + x.hi * 0.5).max(x.lo).min(x.hi)
}

/// The sine and cosine over `x`. Both change no faster than the angle, which bounds them well on
/// a wide interval, where the Taylor form is loose or refuses.
fn sin_cos(x: Ivl) -> (Ivl, Ivl) {
    let one = Ivl::new(-1.0, 1.0);
    let (sin, cos) = sin_cos_certified(x);
    let (sin, cos) = (both(sin, one), both(cos, one));
    if x.lo == x.hi {
        return (sin, cos);
    }
    let m = middle(x);
    let reach = cmax(round_up(m - x.lo), round_up(x.hi - m));
    let slack = Ivl::new(-reach, reach);
    let (sin_m, cos_m) = sin_cos_certified(Ivl::from(m));
    (both(sin, sin_m + slack), both(cos, cos_m + slack))
}

/// `v` turned about the unit `axis`: what two forms of Rodrigues' formula share, `v` being either
/// scaled by the cosine or moved by its difference from 1. The first is tight for a `v` square to
/// the axis, the second for one along it, which no turn moves.
fn turned(v: Box3, axis: Box3, sin: Ivl, cos: Ivl) -> Box3 {
    let across = box3::cross(axis, v);
    let sideways = box3::scale(across, sin);
    let versed = Ivl::from(1.0) - cos;
    let along = box3::scale(axis, box3::dot(axis, v) * versed);
    let [ax, ay, az] = box3::add(box3::add(box3::scale(v, cos), sideways), along);
    let inward = box3::scale(box3::cross(axis, across), versed);
    let [bx, by, bz] = box3::add(box3::add(v, sideways), inward);
    [both(ax, bx), both(ay, by), both(az, bz)]
}

impl Step {
    fn new(link: &Link, inputs: &[Ivl]) -> Self {
        // The chain's constructor checked every index; the whole line proves nothing.
        let of = |input: usize| inputs.get(input).copied().unwrap_or(Ivl::whole());
        match *link {
            Link::Fixed(place) => Self::Fixed {
                axes: [place.x, place.y, place.z].map(|v| box3::boxed(v.into())),
                shift: box3::boxed(place.shift.into()),
            },
            Link::Shift { axis, input } => Self::Shift {
                axis: unit(axis),
                by: of(input),
                input,
            },
            Link::Turn { axis, input } => {
                let (sin, cos) = sin_cos(of(input));
                Self::Turn {
                    axis: unit(axis),
                    sin,
                    cos,
                    input,
                }
            }
        }
    }

    /// The point `p` of the frame after this step, in the frame before it.
    fn point(&self, p: Box3) -> Box3 {
        match *self {
            Self::Fixed {
                axes: [x, y, z],
                shift,
            } => {
                let [px, py, pz] = p;
                let xy = box3::add(box3::scale(x, px), box3::scale(y, py));
                box3::add(box3::add(xy, box3::scale(z, pz)), shift)
            }
            Self::Shift { axis, by, .. } => box3::add(p, box3::scale(axis, by)),
            Self::Turn { axis, sin, cos, .. } => turned(p, axis, sin, cos),
        }
    }

    /// The result's gradient by a point of the frame after this step, from its gradient `g` by a
    /// point of the frame before it: the turn undone.
    fn gradient(&self, g: Box3) -> Box3 {
        match *self {
            Self::Fixed { axes, .. } => axes.map(|axis| box3::dot(axis, g)),
            Self::Shift { .. } => g,
            Self::Turn { axis, sin, cos, .. } => turned(g, axis, negated(sin), cos),
        }
    }
}

/// A result and its derivatives over a part of the input box.
struct Reading {
    value: Ivl,
    by_input: Vec<Ivl>,
}

/// A part of the input box still to be searched. Parts order by their bound.
struct Part {
    bound: f64,
    inputs: Vec<Ivl>,
    /// The input to halve next, the one its bound is loosest in; none when the part is a point.
    split: Option<usize>,
}

impl PartialEq for Part {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Part {}
impl PartialOrd for Part {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Part {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.bound.total_cmp(&other.bound)
    }
}

/// Which way a search looks for the extreme; it looks for the highest of the result's `signed`.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Lowest,
    Highest,
}

impl End {
    fn signed(self, x: Ivl) -> Ivl {
        match self {
            Self::Highest => x,
            Self::Lowest => negated(x),
        }
    }

    fn signed_f64(self, x: f64) -> f64 {
        match self {
            Self::Highest => x,
            Self::Lowest => -x,
        }
    }
}

impl Chain {
    /// The chain of `links`, whose inputs are numbered from 0 to below `inputs`. A chain of no
    /// links ends where it starts.
    ///
    /// # Errors
    /// [`ChainError`]: too many links or inputs, an input that does not exist, or a fixed
    /// placement that is not a rigid motion.
    pub fn new(links: Vec<Link>, inputs: usize) -> Result<Self, ChainError> {
        if links.len() > MAX_LINKS {
            return Err(ChainError::TooManyLinks);
        }
        if inputs > MAX_INPUTS {
            return Err(ChainError::TooManyInputs);
        }
        for (i, link) in links.iter().enumerate() {
            match link {
                Link::Fixed(place) => {
                    // The third axis must be the one the first two give, or the map reflects.
                    let right = Rigid3::frame(place.shift, place.x, place.y).is_some_and(|made| {
                        let [x, y, z]: [f64; 3] = (made.z - place.z).into();
                        [x, y, z].iter().all(|c| c.abs() <= 1e-9)
                    });
                    if !right {
                        return Err(ChainError::BadPlacement(i));
                    }
                }
                Link::Shift { input, .. } | Link::Turn { input, .. } => {
                    if *input >= inputs {
                        return Err(ChainError::UnknownInput(i));
                    }
                }
            }
        }
        Ok(Self { links, inputs })
    }

    /// The chain's links.
    #[must_use]
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The frame each link leaves, in the chain's start frame, with the inputs at `values`. The
    /// last one's shift is where the chain ends.
    ///
    /// # Errors
    /// [`ChainError`]: not one finite value for each input, or numbers too large.
    pub fn placements(&self, values: &[f64]) -> Result<Vec<Rigid3>, ChainError> {
        self.points(values)?;
        let of = |input: usize| values.get(input).copied().unwrap_or(f64::NAN);
        let mut frame = Rigid3::IDENTITY;
        self.links
            .iter()
            .map(|link| {
                let step = match *link {
                    Link::Fixed(place) => place,
                    Link::Shift { axis, input } => Rigid3 {
                        shift: axis.vec() * of(input),
                        ..Rigid3::IDENTITY
                    },
                    Link::Turn { axis, input } => {
                        let turn = |v| rotate_about(v, Vec3::ZERO, axis.vec(), of(input));
                        Rigid3 {
                            x: turn(Vec3::X),
                            y: turn(Vec3::Y),
                            z: turn(Vec3::Z),
                            shift: Vec3::ZERO,
                        }
                    }
                };
                frame = step.then(&frame);
                let finite = [frame.x, frame.y, frame.z, frame.shift]
                    .iter()
                    .all(|v| v.is_finite());
                finite.then_some(frame).ok_or(ChainError::NotFinite)
            })
            .collect()
    }

    /// The result with the inputs at `values`, and the effect of each input on it.
    ///
    /// # Errors
    /// [`ChainError`]: not one finite value for each input, numbers too large, or a distance
    /// measured where the chain ends on its start.
    pub fn effects(&self, measure: Measure, values: &[f64]) -> Result<Effects, ChainError> {
        let Reading { value, by_input } = self.read(measure, &self.points(values)?);
        if !value.is_finite() {
            return Err(ChainError::NotFinite);
        }
        if measure == Measure::Distance && value.lo <= 0.0 {
            return Err(ChainError::NoDirection);
        }
        if !by_input.iter().all(|effect| effect.is_finite()) {
            return Err(ChainError::NotFinite);
        }
        Ok(Effects { value, by_input })
    }

    /// The range of the result while each input takes any value in its range, all independent.
    /// What is proved always holds; [`Extreme::gap`] says how close the search came.
    ///
    /// # Errors
    /// [`ChainError`]: not one finite, ordered range for each input, or a bad gap.
    pub fn range(
        &self,
        measure: Measure,
        inputs: &[Ivl],
        search: Search,
    ) -> Result<Range, ChainError> {
        self.check_ranges(inputs, search)?;
        Ok(Range {
            lowest: self.extreme(measure, inputs, search, End::Lowest, None),
            highest: self.extreme(measure, inputs, search, End::Highest, None),
        })
    }

    /// Whether the result stays within `limits`, ends included, while each input takes any value
    /// in its range. An infinite end of the limits is no limit. The search stops as soon as a
    /// limit is proved kept or broken, so the range returned may be wider than
    /// [`range`](Self::range) gives. An extreme that lies on a limit, but for a few roundings, is
    /// undecided: a caller that means to accept it gives limits wider by what it accepts.
    ///
    /// # Errors
    /// [`ChainError`]: as [`range`](Self::range), or limits that are not numbers in order.
    pub fn verdict(
        &self,
        measure: Measure,
        inputs: &[Ivl],
        limits: Ivl,
        search: Search,
    ) -> Result<Verdict, ChainError> {
        self.check_ranges(inputs, search)?;
        if limits.lo.is_nan() || limits.hi.is_nan() || limits.lo > limits.hi {
            return Err(ChainError::BadLimits);
        }
        let outside = |at: Vec<f64>| {
            let point: Vec<Ivl> = at.iter().copied().map(Ivl::from).collect();
            let value = self.read(measure, &point).value;
            Verdict::Outside { at, value }
        };
        let highest = self.extreme(measure, inputs, search, End::Highest, Some(limits.hi));
        if highest.reached > limits.hi {
            return Ok(outside(highest.at));
        }
        let lowest = self.extreme(measure, inputs, search, End::Lowest, Some(limits.lo));
        if lowest.reached < limits.lo {
            return Ok(outside(lowest.at));
        }
        let kept = highest.bound <= limits.hi && lowest.bound >= limits.lo;
        let range = Range { lowest, highest };
        Ok(if kept {
            Verdict::Within(range)
        } else {
            Verdict::Undecided(range)
        })
    }

    fn check_count(&self, given: usize) -> Result<(), ChainError> {
        if given == self.inputs {
            Ok(())
        } else {
            Err(ChainError::InputCount {
                expected: self.inputs,
                given,
            })
        }
    }

    fn points(&self, values: &[f64]) -> Result<Vec<Ivl>, ChainError> {
        self.check_count(values.len())?;
        match values.iter().position(|v| !v.is_finite()) {
            Some(input) => Err(ChainError::BadInput(input)),
            None => Ok(values.iter().copied().map(Ivl::from).collect()),
        }
    }

    fn check_ranges(&self, inputs: &[Ivl], search: Search) -> Result<(), ChainError> {
        self.check_count(inputs.len())?;
        if let Some(input) = inputs.iter().position(|range| !range.is_finite()) {
            return Err(ChainError::BadInput(input));
        }
        if search.gap.is_finite() && search.gap >= 0.0 {
            Ok(())
        } else {
            Err(ChainError::BadGap)
        }
    }

    /// The result and its derivatives over the box `inputs`. The end is carried back to the start
    /// link by link, then the result's gradient by a point forward, so an input's effect is that
    /// gradient along the way its link moves the end. Where a distance may be 0 its gradient is
    /// taken as every vector no longer than 1, which holds all its slopes there.
    fn read(&self, measure: Measure, inputs: &[Ivl]) -> Reading {
        let mut end = box3::boxed([0.0; 3]);
        let mut steps: Vec<(Step, Box3)> = self
            .links
            .iter()
            .rev()
            .map(|link| {
                let step = Step::new(link, inputs);
                end = step.point(end);
                (step, end)
            })
            .collect();
        steps.reverse();
        let (value, mut gradient) = match measure {
            Measure::Along(direction) => {
                let direction = unit(direction);
                (box3::dot(direction, end), direction)
            }
            Measure::Distance => {
                let length = box3::norm(end);
                let one = Ivl::new(-1.0, 1.0);
                (length, end.map(|c| both(c / length, one)))
            }
        };
        let mut by_input = vec![Ivl::from(0.0); self.inputs];
        for (step, before) in steps {
            let effect = match step {
                Step::Fixed { .. } => None,
                Step::Shift { axis, input, .. } => Some((input, box3::dot(gradient, axis))),
                // One triple product read two ways: the second is tight where the axis
                // is the way the result is read, which such a turn does not change.
                Step::Turn { axis, input, .. } => {
                    let moved = box3::dot(gradient, box3::cross(axis, before));
                    let lever = box3::dot(box3::cross(gradient, axis), before);
                    Some((input, both(moved, lever)))
                }
            };
            if let Some((input, effect)) = effect
                && let Some(sum) = by_input.get_mut(input)
            {
                *sum = sum.add_ulp(effect);
            }
            gradient = step.gradient(gradient);
        }
        // Past the largest number the outward rounding has no number for the near end.
        let value = if value.lo.is_nan() || value.hi.is_nan() {
            Ivl::whole()
        } else {
            value
        };
        Reading { value, by_input }
    }

    /// Bound the result, signed for `end`, on the box `inputs`; also a point of the box and the
    /// result's lower bound there.
    fn bound(&self, measure: Measure, mut inputs: Vec<Ivl>, end: End) -> (Part, f64, Vec<f64>) {
        let mut over = self.read(measure, &inputs);
        let mut set = false;
        for (range, effect) in inputs.iter_mut().zip(&over.by_input) {
            let effect = end.signed(*effect);
            if range.lo == range.hi {
                continue;
            }
            if effect.lo >= 0.0 {
                *range = Ivl::from(range.hi);
                set = true;
            } else if effect.hi <= 0.0 {
                *range = Ivl::from(range.lo);
                set = true;
            }
        }
        if set {
            over = self.read(measure, &inputs);
        }
        let at: Vec<f64> = inputs.iter().copied().map(middle).collect();
        let point: Vec<Ivl> = at.iter().copied().map(Ivl::from).collect();
        let there = end.signed(self.read(measure, &point).value);
        let mut mean = there;
        let mut split: Option<(usize, f64)> = None;
        for (i, ((range, m), effect)) in inputs.iter().zip(&point).zip(&over.by_input).enumerate() {
            let middle = m.lo;
            if range.lo == range.hi {
                continue;
            }
            mean = mean + end.signed(*effect) * (*range - *m);
            let spread = effect.mag() * (range.hi - range.lo);
            let divides = range.lo < middle && middle < range.hi;
            if divides && spread > split.map_or(0.0, |(_, most)| most) {
                split = Some((i, spread));
            }
        }
        let part = Part {
            bound: cmin(end.signed(over.value).hi, mean.hi),
            inputs,
            split: split.map(|(i, _)| i),
        };
        (part, there.lo, at)
    }

    /// One extreme over the box `inputs`, dividing the part with the farthest bound until the gap
    /// is closed, `limit` is decided, or the work is spent.
    fn extreme(
        &self,
        measure: Measure,
        inputs: &[Ivl],
        search: Search,
        end: End,
        limit: Option<f64>,
    ) -> Extreme {
        let limit = limit.map(|limit| end.signed_f64(limit));
        // A part is read at most three times.
        let cost = 3 * (self.links.len() + self.inputs + 1);
        let most = search.work.min(MAX_WORK);
        let mut spent = cost;
        let (first, mut reached, mut at) = self.bound(measure, inputs.to_vec(), end);
        // The farthest bound of the parts that can't be divided.
        let mut settled = f64::NEG_INFINITY;
        let mut bound = first.bound;
        let mut parts = BinaryHeap::from([first]);
        while let Some(part) = parts.pop() {
            bound = cmax(part.bound, settled);
            let decided = limit.is_some_and(|limit| bound <= limit || reached > limit);
            let spent_out = spent + 2 * cost > most || parts.len() + 2 > MAX_PARTS;
            // The gap's own rounding only matters to when the search stops.
            if decided || bound - reached <= search.gap || part.bound <= settled || spent_out {
                break;
            }
            let halves = part.split.and_then(|i| {
                let range = part.inputs.get(i).copied()?;
                let m = middle(range);
                Some([Ivl::new(range.lo, m), Ivl::new(m, range.hi)].map(|half| {
                    let mut inputs = part.inputs.clone();
                    if let Some(range) = inputs.get_mut(i) {
                        *range = half;
                    }
                    inputs
                }))
            });
            let Some(halves) = halves else {
                settled = part.bound;
                continue;
            };
            for half in halves {
                spent += cost;
                let (mut half, there, inside) = self.bound(measure, half, end);
                // What bounds the whole bounds its half.
                half.bound = cmin(half.bound, part.bound);
                if there > reached {
                    (reached, at) = (there, inside);
                }
                parts.push(half);
            }
        }
        Extreme {
            bound: end.signed_f64(bound),
            reached: end.signed_f64(reached),
            at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::projection::{Coordinate, ProjectionError, Unit};
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI};

    const X: UnitVec3 = UnitVec3::X;
    const Y: UnitVec3 = UnitVec3::Y;
    const Z: UnitVec3 = UnitVec3::Z;

    #[test]
    fn round_pin_seating_selects_a_position_without_narrowing_the_travel() {
        use round_pin::{Location, Seating, locate};

        let limits = Ivl::new(-0.05, 0.05);
        for (rule, expected) in [
            (Seating::Free, None),
            (Seating::Centered, Some(0.0)),
            (Seating::PositiveStop, Some(0.1)),
            (Seating::NegativeStop, Some(-0.1)),
        ] {
            let Location::Fits { travel, seated } = locate(9.8, 10.0, rule, limits).unwrap() else {
                panic!("the pin fits with 0.2 mm diametral clearance");
            };
            // Half a rounding step of the 9.8 mm input is less than 1e-15 mm.
            assert!((travel.range.lo + 0.1).abs() < 1e-15);
            assert!((travel.range.hi - 0.1).abs() < 1e-15);
            assert!(!travel.within_limits);
            match expected {
                None => assert_eq!(seated, None),
                Some(x) => {
                    let at = seated.expect("the rule selects a position");
                    assert!((at.range.lo - x).abs() < 1e-15 && (at.range.hi - x).abs() < 1e-15);
                    assert_eq!(at.within_limits, rule == Seating::Centered);
                }
            }
        }
    }

    #[test]
    fn round_pin_offsets_feed_the_same_shift_in_a_placement_chain() {
        use round_pin::{Location, Seating, locate};

        // A feature 20 mm from the pin must lie at least 20 mm from the bore centre.
        let limits = Ivl::new(0.0, f64::INFINITY);
        let Location::Fits {
            travel,
            seated: Some(stop),
        } = locate(9.75, 10.0, Seating::PositiveStop, limits).unwrap()
        else {
            panic!("the pin can reach its positive stop");
        };
        assert!(stop.within_limits && !travel.within_limits);
        let feature = chain(&[shift(X, 0), shift(X, 1)], 2);
        let check = |offset| {
            feature.verdict(
                Measure::Along(X),
                &[offset, Ivl::from(20.0)],
                Ivl::new(20.0, f64::INFINITY),
                Search::default(),
            )
        };
        assert!(matches!(check(stop.range), Ok(Verdict::Within(_))));
        assert!(matches!(check(travel.range), Ok(Verdict::Outside { .. })));
    }

    #[test]
    fn round_pin_distinguishes_zero_clearance_from_interference_and_bad_input() {
        use round_pin::{Location, Offset, Refusal, Seating, locate};

        let zero = Ivl::from(0.0);
        let fixed = Offset {
            range: zero,
            within_limits: true,
        };
        assert_eq!(
            locate(10.0, 10.0, Seating::PositiveStop, zero),
            Ok(Location::Fits {
                travel: fixed,
                seated: Some(fixed)
            })
        );
        assert_eq!(
            locate(10.1, 10.0, Seating::Centered, zero),
            Ok(Location::Interference)
        );
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                locate(bad, 10.0, Seating::Free, zero),
                Err(Refusal::Diameter)
            );
            assert_eq!(
                locate(9.8, bad, Seating::Free, zero),
                Err(Refusal::Diameter)
            );
        }
        for bad in [Ivl::new(1.0, 0.0), Ivl::from(f64::NAN)] {
            assert_eq!(locate(9.8, 10.0, Seating::Free, bad), Err(Refusal::Limits));
        }
    }

    #[test]
    fn round_pin_checks_inclusive_limits_without_rounding_away_clearance() {
        use round_pin::{Location, Seating, locate};

        let limits = Ivl::new(-0.125, 0.125);
        let Location::Fits { travel, .. } = locate(9.75, 10.0, Seating::Free, limits).unwrap()
        else {
            panic!("both stops are on the limits");
        };
        assert_eq!(travel.range, limits);
        assert!(travel.within_limits);

        // 1 - 2^-55 rounds to 1. The positive stop falls just short of 0.5 mm.
        let Location::Fits {
            seated: Some(at), ..
        } = locate(
            f64::EPSILON / 8.0,
            1.0,
            Seating::PositiveStop,
            Ivl::from(0.5),
        )
        .unwrap()
        else {
            panic!("the pin can reach its positive stop");
        };
        assert_eq!(at.range, Ivl::new(crate::interval::next_down(0.5), 0.5));
        assert!(!at.within_limits);

        // The smallest positive diametral clearance halves to less than one f64 step.
        let step = f64::from_bits(1);
        let Location::Fits { travel, .. } =
            locate(step, 2.0 * step, Seating::Free, Ivl::from(0.0)).unwrap()
        else {
            panic!("a smaller pin fits");
        };
        assert_eq!(travel.range, Ivl::new(-step, step));
        assert!(!travel.within_limits);
    }

    fn shift(axis: UnitVec3, input: usize) -> Link {
        Link::Shift { axis, input }
    }

    fn turn(axis: UnitVec3, input: usize) -> Link {
        Link::Turn { axis, input }
    }

    fn chain(links: &[Link], inputs: usize) -> Chain {
        Chain::new(links.to_vec(), inputs).expect("a valid chain")
    }

    /// An arm along X, a turn in the plane, and a second arm along the turned X.
    fn two_arms() -> Chain {
        chain(&[shift(X, 0), turn(Z, 1), shift(X, 2)], 3)
    }

    fn assert_holds(range: Ivl, exact: f64, width: f64) {
        assert!(range.lo <= exact && exact <= range.hi, "{range:?}: {exact}");
        assert!(range.hi - range.lo <= width, "{range:?} is too wide");
    }

    /// `extreme` holds the closed form `exact` (known to `rounding`) and closed its gap.
    fn assert_extreme(extreme: &Extreme, exact: f64, rounding: f64) {
        let (lo, hi) = (
            extreme.bound.min(extreme.reached),
            extreme.bound.max(extreme.reached),
        );
        assert!(
            lo - rounding <= exact && exact <= hi + rounding,
            "{extreme:?}: {exact}"
        );
        assert!(extreme.gap() <= 2e-9, "{extreme:?}");
    }

    fn degrees(lo: f64, hi: f64) -> Ivl {
        Ivl::new(lo * PI / 180.0, hi * PI / 180.0)
    }

    /// 3 mm, then 4 mm at a right angle: the end is (3, 4), 5 mm away. The unit vector to it is
    /// (0.6, 0.8), which the arms move along by 0.6 and 0.8; the turn moves the end by
    /// 4 (-1, 0), so by -2.4 mm per radian.
    #[test]
    fn two_arms_at_a_right_angle_end_at_three_and_four() {
        let arms = two_arms();
        let at = [3.0, FRAC_PI_2, 4.0];
        let end = arms.placements(&at).expect("placements")[2].shift;
        assert!((end - Vec3::new(3.0, 4.0, 0.0)).is_finite());
        assert!((end.x - 3.0).abs() < 1e-14 && (end.y - 4.0).abs() < 1e-14 && end.z == 0.0);
        let distance = arms.effects(Measure::Distance, &at).expect("effects");
        // The right angle is rounded by 6e-17, which moves the results by less than a rounding.
        assert_holds(distance.value, 5.0, 1e-13);
        for (effect, exact) in distance.by_input.iter().zip([0.6, -2.4, 0.8]) {
            assert_holds(*effect, exact, 1e-13);
        }
        let along_x = arms.effects(Measure::Along(X), &at).expect("effects");
        assert_holds(along_x.value, 3.0, 1e-13);
        for (effect, exact) in along_x.by_input.iter().zip([1.0, -4.0, 0.0]) {
            assert!((effect.mid() - exact).abs() < 1e-14, "{effect:?}: {exact}");
        }
    }

    fn coordinate(id: &str, unit: Unit, value: f64) -> Coordinate<&str> {
        Coordinate {
            id,
            unit,
            value,
            scale: 1.0,
        }
    }

    #[test]
    fn projection_keeps_the_two_arms_and_the_turn_in_their_own_units() {
        let arms = two_arms();
        let at = [
            coordinate("first", Unit::Millimetre, 3.0),
            coordinate("knee", Unit::Radian, FRAC_PI_2),
            coordinate("second", Unit::Millimetre, 4.0),
        ];
        let line = arms.project(Measure::Distance, &at).unwrap();
        let reading = arms
            .effects(Measure::Distance, &at.map(|c| c.value))
            .unwrap();
        assert_eq!(line.value, reading.value);
        assert_holds(line.value, 5.0, 1e-13);
        // 5 - (0.6 × 3 + 0.8 × 4 - 2.4 × π/2) = 1.2π mm.
        assert_holds(line.constant, 1.2 * PI, 1e-12);
        assert_eq!(line.terms.len(), 3);
        let mut sum = line.constant;
        for ((term, input), slope) in line.terms.iter().zip(at).zip([0.6, -2.4, 0.8]) {
            assert_eq!(
                (term.id, term.unit, term.at),
                (input.id, input.unit, input.value)
            );
            assert_holds(term.coefficient, slope, 1e-13);
            sum = sum.add_ulp(term.coefficient.mul_ulp(Ivl::from(term.at)));
        }
        assert_holds(sum, 5.0, 1e-12);
        let evaluate = |angle: f64| {
            line.evaluate(|&id, unit| match (id, unit) {
                ("second", Unit::Millimetre) => Some(4.0),
                ("knee", Unit::Radian) => Some(angle.to_radians()),
                ("first", Unit::Millimetre) => Some(3.0),
                _ => None,
            })
        };
        assert_eq!(evaluate(90.0), Some(reading.value));
        assert_holds(evaluate(91.0).unwrap(), 5.0 - 2.4 * PI / 180.0, 1e-12);
    }

    #[test]
    fn projection_counts_a_shared_input_once_and_keeps_the_reference_offset() {
        let wall = Link::Fixed(Rigid3 {
            shift: Vec3::X * 7.0,
            ..Rigid3::IDENTITY
        });
        let path = chain(
            &[wall, shift(X, 0), shift(-X, 0), shift(X, 1), shift(X, 2)],
            3,
        );
        let inside = coordinate("inside", Unit::Millimetre, 12.0);
        let width = coordinate("width", Unit::Millimetre, 12.0);
        // The shared interior dimension cancels. The same width drives two
        // coordinates, one to the far wall and one back to the midplane.
        let at = [
            inside,
            width,
            Coordinate {
                scale: -0.5,
                ..width
            },
        ];
        for (axis, sign) in [(X, 1.0), (-X, -1.0)] {
            let measure = Measure::Along(axis);
            let line = path.project(measure, &at).unwrap();
            assert_eq!(line.terms.len(), 2);
            assert_eq!(line.terms[0].id, "inside");
            assert_holds(line.terms[0].coefficient, 0.0, 1e-13);
            assert_eq!(line.terms[1].id, "width");
            assert_holds(line.terms[1].coefficient, 0.5 * sign, 1e-13);
            assert_holds(line.constant, 7.0 * sign, 1e-12);
            for w in [12.0, 12.2] {
                let original = path.effects(measure, &[12.0, w, -w / 2.0]).unwrap();
                let projected = line
                    .evaluate(|&id, _| match id {
                        "width" => Some(w),
                        "inside" => Some(12.0),
                        _ => None,
                    })
                    .unwrap();
                assert_holds(original.value, sign * (7.0 + w / 2.0), 1e-12);
                assert_holds(projected, sign * (7.0 + w / 2.0), 1e-12);
            }
        }
    }

    #[test]
    fn projection_follows_the_working_position_of_a_tilting_arm() {
        // A right-handed turn about Y carries X towards -Z.
        let arm = chain(&[turn(Y, 0), shift(X, 1)], 2);
        for (angle, slope, height) in [(0.0, -100.0, 0.0), (FRAC_PI_2, 0.0, -100.0)] {
            let at = [
                coordinate("pitch", Unit::Radian, angle),
                coordinate("arm", Unit::Millimetre, 100.0),
            ];
            let measure = Measure::Along(Z);
            let values = [angle, 100.0];
            let line = arm.project(measure, &at).expect("projection");
            let original = arm.effects(measure, &values).expect("effects");
            let end = arm.placements(&values).expect("placements")[1].shift;
            let projected = line
                .evaluate(|&id, _| match id {
                    "pitch" => Some(angle),
                    "arm" => Some(100.0),
                    _ => None,
                })
                .expect("both physical inputs");
            // At the working position the projection must preserve both original bounds.
            assert_eq!(projected, original.value);
            assert!(projected.lo <= end.z && end.z <= projected.hi);
            assert!((end.z - height).abs() < 1e-12);
            assert!((line.terms[0].coefficient.mid() - slope).abs() < 1e-12);
        }
    }

    #[test]
    fn projection_refuses_an_undefined_direction_and_inconsistent_inputs() {
        let size = coordinate("size", Unit::Millimetre, 2.0);
        let path = chain(&[shift(X, 0), shift(-X, 1)], 2);
        assert_eq!(
            path.project(Measure::Distance, &[size, size]),
            Err(ProjectionError::Chain(ChainError::NoDirection))
        );
        let along = Measure::Along(X);
        let line = path.project(along, &[size, size]).unwrap();
        assert_eq!(line.terms.len(), 1);
        assert_holds(line.terms[0].coefficient, 0.0, 1e-13);
        assert_eq!(line.evaluate(|_, _| None), None);
        assert_eq!(line.evaluate(|_, _| Some(f64::NAN)), None);
        assert_eq!(
            path.project(along, &[size, Coordinate { value: 3.0, ..size }]),
            Err(ProjectionError::ConflictingInput(1))
        );
        let mixed = chain(&[shift(X, 0), turn(Z, 0)], 1);
        assert_eq!(
            mixed.project(along, &[size]),
            Err(ProjectionError::WrongUnit(0))
        );
        assert!(matches!(
            path.project(along, &[size]),
            Err(ProjectionError::Chain(ChainError::InputCount { .. }))
        ));
        let bad = Coordinate {
            scale: f64::INFINITY,
            ..size
        };
        assert_eq!(
            path.project(along, &[size, bad]),
            Err(ProjectionError::Chain(ChainError::BadInput(1)))
        );
        // Both coordinates are finite at zero, but their summed slope overflows.
        let twice = chain(&[shift(X, 0), shift(X, 1)], 2);
        let scaled = Coordinate {
            value: 0.0,
            scale: f64::MAX,
            ..size
        };
        assert_eq!(
            twice.project(along, &[scaled, scaled]),
            Err(ProjectionError::Chain(ChainError::NotFinite))
        );
    }

    /// 100 cos a over ±1°: the highest is 100 at a = 0, inside; the lowest is 100 cos 1° at an end.
    #[test]
    fn a_turned_point_reaches_farthest_inside_its_tolerance() {
        let arm = chain(&[turn(Z, 0), shift(X, 1)], 2);
        let inputs = [degrees(-1.0, 1.0), Ivl::from(100.0)];
        let along = Measure::Along(X);
        let range = arm.range(along, &inputs, Search::default()).expect("range");
        assert_extreme(&range.highest, 100.0, 0.0);
        assert!(range.highest.at[0].abs() < 1e-5, "{:?}", range.highest);
        assert_extreme(&range.lowest, 99.984_769_515_639_12, 1e-13);
        assert_eq!(range.lowest.at[0].abs(), inputs[0].hi);
        // The ends alone would claim a highest of 99.985.
        let limits = Ivl::new(99.0, 99.99);
        let verdict = arm.verdict(along, &inputs, limits, Search::default());
        assert!(
            matches!(&verdict, Ok(Verdict::Outside { value, .. }) if value.lo > 99.99),
            "{verdict:?}"
        );
    }

    /// The same tolerance off centre: the extreme is not the first middle the search tries.
    #[test]
    fn an_inside_extreme_is_found_off_the_middle() {
        let arm = chain(&[turn(Z, 0), shift(X, 1)], 2);
        let inputs = [degrees(-1.0, 2.5), Ivl::new(99.9, 100.1)];
        let range = arm
            .range(Measure::Along(X), &inputs, Search::default())
            .expect("range");
        assert_extreme(&range.highest, 100.1, 0.0);
        assert!(range.highest.at[0].abs() < 1e-5 && range.highest.at[1] == 100.1);
        // 99.9 cos 2.5°
        assert_extreme(&range.lowest, 99.804_917_336_027_59, 1e-13);
    }

    /// Two 5 mm arms folded to within 10° of closed: 10 |cos(a / 2)| apart, 0 at 180°, where a
    /// distance has no derivative, and 10 sin 5° at the ends.
    #[test]
    fn a_distance_that_closes_to_nothing_keeps_its_range() {
        let arms = two_arms();
        let inputs = [Ivl::from(5.0), degrees(170.0, 190.0), Ivl::from(5.0)];
        let range = arms
            .range(Measure::Distance, &inputs, Search::default())
            .expect("range");
        assert_extreme(&range.highest, 0.871_557_427_476_581_7, 1e-13);
        assert!(range.lowest.bound <= 0.0 && range.lowest.reached >= 0.0);
        assert!(range.lowest.gap() < 1e-6, "{:?}", range.lowest);
        assert_eq!(
            arms.effects(Measure::Distance, &[0.0, 1.0, 0.0]),
            Err(ChainError::NoDirection)
        );
    }

    #[test]
    fn a_result_that_is_not_proved_is_undecided() {
        let along = Measure::Along(X);
        // The highest is exactly the limit: no rounded proof can tell it from one just past it.
        let arm = chain(&[turn(Z, 0), shift(X, 1)], 2);
        let inputs = [degrees(-1.0, 1.0), Ivl::from(100.0)];
        let check = |hi: f64, work: usize| {
            let search = Search { gap: 0.0, work };
            arm.verdict(along, &inputs, Ivl::new(0.0, hi), search)
                .expect("a verdict")
        };
        let Verdict::Undecided(range) = check(100.0, 200_000) else {
            panic!("the limit itself is not proved");
        };
        assert!(range.highest.bound > 100.0 && range.highest.reached <= 100.0);
        assert!(range.highest.gap() < 1e-9, "{range:?}");
        assert!(matches!(check(100.001, 200_000), Verdict::Within(_)));
        // 100 cos(a - 45°) over 45° ± 5°, a micrometre inside its limit: proved by dividing the
        // tolerance, and not proved when no work is allowed.
        let across = Measure::Along(UnitVec3::new(Vec3::new(1.0, 1.0, 0.0)).expect("unit"));
        let inputs = [degrees(40.0, 50.0), Ivl::from(100.0)];
        let check = |work: usize| {
            let limits = Ivl::new(99.0, 100.001);
            arm.verdict(across, &inputs, limits, Search { gap: 0.0, work })
                .expect("a verdict")
        };
        assert!(matches!(check(0), Verdict::Undecided(_)));
        assert!(matches!(check(200_000), Verdict::Within(_)));
        // A turn too large to reduce proves only that the end stays on its circle.
        let far = [Ivl::from(1e300), Ivl::from(100.0)];
        let verdict = arm.verdict(along, &far, Ivl::new(-50.0, 50.0), Search::default());
        assert!(matches!(verdict, Ok(Verdict::Undecided(_))), "{verdict:?}");
    }

    /// The point (1.1, 1.1, 1.1) 1e308 lies 1.1 sqrt 3 = 1.9 times 1e308 along the diagonal, past the
    /// largest number, 1.8e308: no bound is proved, and none is NaN.
    #[test]
    fn a_result_past_the_largest_number_has_no_bounds() {
        let far = Rigid3 {
            shift: Vec3::new(1.1e308, 1.1e308, 1.1e308),
            ..Rigid3::IDENTITY
        };
        let chain = chain(&[Link::Fixed(far)], 0);
        for way in [1.0, -1.0] {
            let diagonal = UnitVec3::new(Vec3::new(way, way, way)).expect("unit");
            let along = Measure::Along(diagonal);
            let range = chain.range(along, &[], Search::default()).expect("range");
            assert_eq!(range.proved(), Ivl::whole());
            assert_eq!(chain.effects(along, &[]), Err(ChainError::NotFinite));
            let verdict = chain.verdict(along, &[], Ivl::new(-1.0, 1.0), Search::default());
            assert!(matches!(verdict, Ok(Verdict::Undecided(_))), "{verdict:?}");
        }
    }

    /// A straight stack: 10 ± 0.1 and 20 ± 0.2 less 5 ± 0.05 is 25 ± 0.35.
    #[test]
    fn a_straight_stack_adds_its_tolerances() {
        let stack = chain(
            &[
                shift(X, 0),
                shift(X, 1),
                shift(UnitVec3::new(-Vec3::X).expect("unit"), 2),
            ],
            3,
        );
        let inputs = [
            Ivl::new(9.9, 10.1),
            Ivl::new(19.8, 20.2),
            Ivl::new(4.95, 5.05),
        ];
        let along = Measure::Along(X);
        let range = stack
            .range(along, &inputs, Search::default())
            .expect("range");
        assert_extreme(&range.lowest, 24.65, 1e-14);
        assert_extreme(&range.highest, 25.35, 1e-14);
        assert_eq!(range.highest.at, [10.1, 20.2, 4.95]);
        let limits = Ivl::new(24.6, 25.4);
        let verdict = stack.verdict(along, &inputs, limits, Search::default());
        assert!(matches!(verdict, Ok(Verdict::Within(_))), "{verdict:?}");
    }

    /// One input in two links counts twice: 2 a along X, and a distance of a √2 across a corner.
    #[test]
    fn links_that_share_an_input_add_their_effects() {
        let twice = chain(&[shift(X, 0), shift(X, 0)], 1);
        let effects = twice.effects(Measure::Along(X), &[7.0]).expect("effects");
        assert_holds(effects.value, 14.0, 1e-13);
        assert_holds(effects.by_input[0], 2.0, 1e-14);
        let corner = chain(&[shift(X, 0), shift(Y, 0)], 1);
        let effects = corner.effects(Measure::Distance, &[7.0]).expect("effects");
        assert!((effects.by_input[0].mid() - std::f64::consts::SQRT_2).abs() < 1e-14);
    }

    /// 10 mm along X, a quarter turn about Y (X goes to -Z), 5 mm along the turned X, then a fixed
    /// placement 2 mm along Y: the end is (10, 2, -5).
    #[test]
    fn a_chain_leaves_the_plane() {
        let place = Rigid3::frame(Vec3::new(0.0, 2.0, 0.0), Vec3::Y, -Vec3::X).expect("frame");
        let links = [shift(X, 0), turn(Y, 1), shift(X, 2), Link::Fixed(place)];
        let bracket = chain(&links, 3);
        let at = [10.0, FRAC_PI_2, 5.0];
        let last = bracket.placements(&at).expect("placements")[3];
        for (axis, exact, effects) in [
            (X, 10.0, [1.0, -5.0, 0.0]),
            (Y, 2.0, [0.0, 0.0, 0.0]),
            (Z, -5.0, [0.0, 0.0, -1.0]),
        ] {
            let read = bracket.effects(Measure::Along(axis), &at).expect("effects");
            assert!((read.value.mid() - exact).abs() < 1e-14, "{read:?}");
            for (effect, exact) in read.by_input.iter().zip(effects) {
                assert!((effect.mid() - exact).abs() < 1e-14, "{read:?}");
            }
        }
        assert!((last.shift.x - 10.0).abs() < 1e-14 && (last.shift.z + 5.0).abs() < 1e-14);
        // The fixed placement turns the last frame's x to Y.
        assert!((last.x.y - 1.0).abs() < 1e-14);
    }

    /// Two independent readings of a chain with turns about skew axes: central differences of the
    /// placements for the effects, and a grid of the inputs, each result inside the range.
    #[test]
    fn effects_and_range_agree_with_the_placements_in_space() {
        let skew = UnitVec3::new(Vec3::new(1.0, 2.0, -0.5)).expect("unit");
        let place = Rigid3::frame(Vec3::new(1.0, -2.0, 3.0), Vec3::Y, Vec3::Z).expect("frame");
        let links = [
            shift(X, 0),
            turn(skew, 1),
            Link::Fixed(place),
            shift(skew, 2),
            turn(X, 3),
            shift(Y, 0),
        ];
        let arm = chain(&links, 4);
        let end = |at: &[f64]| arm.placements(at).expect("placements")[5].shift;
        let read = |measure: Measure, at: &[f64]| {
            let e = end(at);
            match measure {
                Measure::Along(d) => e.x * d.x + e.y * d.y + e.z * d.z,
                Measure::Distance => (e.x * e.x + e.y * e.y + e.z * e.z).sqrt(),
            }
        };
        let nominal = [20.0, 0.4, 12.0, -0.7];
        let inputs = [
            Ivl::new(19.5, 20.5),
            Ivl::new(0.1, 0.7),
            Ivl::new(11.0, 13.0),
            Ivl::new(-1.0, -0.4),
        ];
        for measure in [Measure::Along(skew), Measure::Along(Z), Measure::Distance] {
            let effects = arm.effects(measure, &nominal).expect("effects");
            assert_holds(effects.value, read(measure, &nominal), 1e-11);
            for (i, effect) in effects.by_input.iter().enumerate() {
                let (mut up, mut down) = (nominal, nominal);
                up[i] += 1e-5;
                down[i] -= 1e-5;
                let slope = (read(measure, &up) - read(measure, &down)) / 2e-5;
                assert!((effect.mid() - slope).abs() < 1e-7, "{i}: {effect:?}");
            }
            let range = arm
                .range(measure, &inputs, Search::default())
                .expect("range");
            for corner in 0..5_usize.pow(4) {
                let at: [f64; 4] = std::array::from_fn(|i| {
                    let step = corner / 5_usize.pow(u32::try_from(i).expect("small")) % 5;
                    inputs[i].lo + (inputs[i].hi - inputs[i].lo) * step as f64 / 4.0
                });
                let value = read(measure, &at);
                let proved = range.proved();
                assert!(proved.lo - 1e-12 <= value && value <= proved.hi + 1e-12);
            }
            for extreme in [&range.lowest, &range.highest] {
                assert!(extreme.gap() <= 2e-9, "{extreme:?}");
                assert!((read(measure, &extreme.at) - extreme.reached).abs() < 1e-11);
            }
        }
    }

    #[test]
    fn hostile_chains_are_refused_or_stay_unproved() {
        let too_many = Chain::new(vec![shift(X, 0); MAX_LINKS + 1], 1);
        assert_eq!(too_many, Err(ChainError::TooManyLinks));
        assert_eq!(
            Chain::new(Vec::new(), usize::MAX),
            Err(ChainError::TooManyInputs)
        );
        assert_eq!(
            Chain::new(vec![shift(X, 0), turn(Z, 1)], 1),
            Err(ChainError::UnknownInput(1))
        );
        let identity = Rigid3::IDENTITY;
        for place in [
            Rigid3 {
                x: Vec3::X * 2.0,
                ..identity
            },
            Rigid3 {
                z: -Vec3::Z,
                ..identity
            },
            Rigid3 {
                z: Vec3::new(f64::NAN, 0.0, 1.0),
                ..identity
            },
            Rigid3 {
                shift: Vec3::new(f64::INFINITY, 0.0, 0.0),
                ..identity
            },
        ] {
            let made = Chain::new(vec![Link::Fixed(place)], 0);
            assert_eq!(made, Err(ChainError::BadPlacement(0)), "{place:?}");
        }

        let arms = two_arms();
        let along = Measure::Along(X);
        let ask = |inputs: &[Ivl], gap: f64| {
            let search = Search {
                gap,
                work: usize::MAX,
            };
            arms.range(along, inputs, search)
        };
        let one = Ivl::from(1.0);
        let count = ChainError::InputCount {
            expected: 3,
            given: 1,
        };
        assert_eq!(ask(&[one], 0.0), Err(count));
        assert_eq!(arms.placements(&[1.0]), Err(count));
        for bad in [Ivl::whole(), Ivl::new(1.0, 0.0), Ivl::from(f64::NAN)] {
            assert_eq!(ask(&[one, bad, one], 0.0), Err(ChainError::BadInput(1)));
        }
        for gap in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(ask(&[one; 3], gap), Err(ChainError::BadGap));
        }
        for limits in [Ivl::new(1.0, 0.0), Ivl::new(f64::NAN, 1.0)] {
            let verdict = arms.verdict(along, &[one; 3], limits, Search::default());
            assert_eq!(verdict, Err(ChainError::BadLimits));
        }
        let huge = [f64::MAX, 0.0, f64::MAX];
        assert_eq!(arms.effects(along, &huge), Err(ChainError::NotFinite));
        assert_eq!(arms.placements(&huge), Err(ChainError::NotFinite));

        // The widest finite ranges: nothing is proved, and the work stays bounded.
        let widest = [Ivl::new(-f64::MAX, f64::MAX); 3];
        let search = Search::default();
        let range = arms.range(along, &widest, search).expect("range");
        assert_eq!(range.proved(), Ivl::whole());
        let verdict = arms.verdict(along, &widest, Ivl::new(-1.0, 1.0), search);
        assert!(!matches!(verdict, Ok(Verdict::Within(_))), "{verdict:?}");
    }

    #[test]
    fn a_chain_of_no_links_ends_where_it_starts() {
        let none = chain(&[], 0);
        assert_eq!(none.placements(&[]), Ok(Vec::new()));
        let range = none
            .range(Measure::Distance, &[], Search::default())
            .expect("range");
        assert!(range.proved().lo <= 0.0 && range.proved().hi < 1e-100);
    }
}
