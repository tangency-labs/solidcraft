//! The control cage of a profile turned about an axis in its plane, for a subdivision surface
//! that passes through the profile at every step of the turn.
//!
//! The profile is one chain of sampled curves, open or closed, in one half-plane beside the
//! axis. [`revolved`] puts stations on it as an extrusion does and turns them about the axis
//! in equal steps. Away from the axis the cage is a grid of rings: the controls of the
//! profile's curve, turned to every step, are solved along each circle the way the profile is
//! solved along itself, so every vertex of the cage has its point on the surface on a turned
//! station. Once round, a circle of `n` controls lies at `3 / (2 + cos(2 pi / n))` of the radius
//! it rounds off to; a partial turn keeps its two end rings in their planes.
//!
//! Where the profile ends on the axis the rings would fall into one point, a pole. There the
//! cage is closed by a square grid of quads for each quarter of the turn (a wedge): the pole is
//! the corner the wedges share, and their two outer sides lie on the last whole ring (the rim).
//! The only vertices where the quads do not meet four to a vertex are the corners of the wedges
//! on the rim, where three do. The nodes of the grids are put on the exact surface of
//! revolution of the profile, and all controls are then moved together until every vertex has
//! its point on the surface where it was put ([`limit::interpolate`]). So that the wedges
//! divide the rim evenly, a profile on the axis takes a number of segments around the axis that
//! is a multiple of two per wedge.
//!
//! A profile that leaves the axis at a slant makes a pointed tip, whose pole stays where it is.
//! The surface around such a pole leans toward the axis within the first cells of its grid
//! instead of ending in a cone, by a share of their length ([`LEAN_PER_CELL`]). Stations are
//! therefore added next to a pointed tip: the cells of its grid are short, and rings whose
//! spacing grows from one to the next lead on to the stations the profile has anyway. How
//! short and how fast is the caller's choice ([`TipCells`]), which goes with the tolerance it
//! finishes the cage to.
use super::{
    Chain, JOIN_TOLERANCE, MAX_SEGMENTS, Path, ProfileCage, REACH, Refused, Search, Section,
    enclosed, joined, length, limit, meets_itself, stack,
};
use crate::det;
use crate::path::rotate_about;
use crate::polyline::Measured;
use crate::prelude::*;
use crate::vec_geom::line_point_distance;
use cad_values::Vec3;
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

/// The most segments around the axis.
pub const MAX_AROUND: usize = 256;
/// The smallest turn, in degrees.
pub const MIN_ANGLE: f64 = 1e-3;
/// The share of a profile's widest radius within which one of its points lies on the axis, and
/// is moved onto it. A fixed distance would refuse the end of a large profile that misses the
/// axis by rounding alone.
const AXIS_CAPTURE: f64 = 1e-6;
/// How near the axis a point of a profile that reaches `reach` from it lies on the axis.
fn axis_capture(reach: f64) -> f64 {
    JOIN_TOLERANCE.max(AXIS_CAPTURE * reach)
}
/// The share of a profile's widest radius that an end of it off the axis, and a closed profile
/// that stays off it, keeps from the axis at the least. Nearer, the turn would leave a hole a
/// thousandth of the part across, which is not meant.
const AXIS_CLEARANCE: f64 = 1e-3;
/// How far the surface beside a pointed tip leans toward the axis at the most, as a share of
/// the length of the grid cells there. A fixed pole between four smooth edges cannot end in a
/// cone: each refinement draws its first ring in along the axis by (3 + sqrt 5) / 8 = 0.654 but
/// across it by a half, so the surface bends toward the axis within the first cells. Measured
/// on cones of 5 to 80 degrees half angle with 8, 16 and 32 segments around the axis, the lean
/// is 0.011 to 0.084 of the cells' length, the most at 45 degrees with 8 segments.
pub const LEAN_PER_CELL: f64 = 0.085;
/// The most rings added beside a pointed tip, which bounds the work. A spacing that doubles has
/// by then grown by more than any two lengths differ.
pub const TIP_RINGS: usize = 64;

/// How the cells beside a pointed tip are laid out: short in its grid, so that the surface
/// leans little off its cone there, and then growing out to the profile's own stations. These
/// are the caller's choices; they go with the tolerance it finishes the cage to. Lengths are in
/// the unit of the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipCells {
    /// How far the surface beside a pointed tip may lean off its cone, more than 0. A grid at
    /// most [`Self::coarse_depth`] cells deep takes cells of `lean / LEAN_PER_CELL`.
    pub lean: f64,
    /// The cells from a pointed tip to its rim up to which [`Self::lean`] sets the cells'
    /// length.
    pub coarse_depth: usize,
    /// The longest grid cell beside a pointed tip with a deeper grid, more than 0.
    pub fine_cell: f64,
    /// By how much the spacing of the rings beside a pointed tip grows from one to the next,
    /// from the grid's cells out to the first station the profile has anyway, more than 1. At
    /// most [`TIP_RINGS`] rings are added: with a slow growth the cells beside a long first
    /// span of the profile may stay longer than asked.
    pub growth: f64,
}

impl TipCells {
    /// Whether each length is a positive number and the spacing grows.
    #[must_use]
    pub fn in_range(&self) -> bool {
        let positive = |length: f64| length.is_finite() && length > 0.0;
        positive(self.lean)
            && positive(self.fine_cell)
            && self.growth.is_finite()
            && self.growth > 1.0
    }

    /// The longest grid cell beside a pointed tip whose grid is `depth` cells deep.
    fn longest(&self, depth: usize) -> f64 {
        if depth > self.coarse_depth {
            self.fine_cell
        } else {
            self.lean / LEAN_PER_CELL
        }
    }
}

/// How a profile is turned about an axis. Lengths are in the unit of the points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    /// A point of the axis, at most [`REACH`] from the origin.
    pub origin: Vec3,
    /// The direction of the axis, of any length. A positive angle turns right-handed about it,
    /// unless [`revolved`] is given the side to turn toward.
    pub direction: Vec3,
    /// The angle in degrees, 0.001 to 360 either way. 360 is a full turn, which closes on itself.
    pub angle: f64,
    /// Half of the angle to each side of the profile.
    pub symmetric: bool,
    /// Segments along the profile, 1 to [`MAX_SEGMENTS`], and at least 3 for a closed profile
    /// and for one that meets the axis at both ends. Closed ends take an even number: an odd
    /// one is raised by one.
    pub segments: usize,
    /// Segments around the axis, 1 to [`MAX_AROUND`], and at least 3 for a full turn. A profile
    /// that meets the axis takes a multiple of two for each started quarter of the turn, 8 for
    /// a full turn: the next one up, or the last one within [`MAX_AROUND`]. Each of the
    /// segments it then has spans less than a half turn, so a profile off the axis takes at
    /// least 2 from a half turn up.
    pub around: usize,
    /// The change of direction, in degrees from 1 to 180, above which the profile has a sharp
    /// corner, and above which a profile that leaves the axis makes a pointed tip with its
    /// mirror image.
    pub corner_angle: f64,
    /// Fill both ends of a partial turn of a closed profile.
    pub caps: bool,
    /// The most quads the cage may have. A turn that takes more is refused before its controls
    /// are solved.
    pub faces: usize,
    /// How the cells beside a pointed tip are laid out.
    pub tips: TipCells,
}

impl Turn {
    /// Whether the angle, both segment counts, the corner angle and the cells beside a tip are
    /// in their ranges.
    #[must_use]
    pub fn in_range(&self) -> bool {
        (MIN_ANGLE..=360.0).contains(&self.angle.abs())
            && (1..=MAX_SEGMENTS).contains(&self.segments)
            && (1..=MAX_AROUND).contains(&self.around)
            && (self.around >= 3 || !self.full())
            && (1.0..=180.0).contains(&self.corner_angle)
            && self.tips.in_range()
    }

    /// Whether the turn goes once round and closes on itself.
    #[must_use]
    pub fn full(&self) -> bool {
        self.angle.abs() >= 360.0 - 1e-9
    }

    /// The quarter turns of a grid at a pole, the segments around the axis that a profile on
    /// the axis takes, and the cells from a pole to its rim.
    pub(super) fn wedges(&self) -> (usize, usize, usize) {
        let quarters = (self.angle.abs() / 90.0 - 1e-9).ceil();
        let wedges = if self.full() || quarters >= 4.0 {
            4
        } else if quarters >= 3.0 {
            3
        } else if quarters >= 2.0 {
            2
        } else {
            1
        };
        let unit = 2 * wedges;
        let mut around = self.around.max(unit).next_multiple_of(unit);
        if around > MAX_AROUND {
            around -= unit;
        }
        (wedges, around, around / unit)
    }

    /// Whether each of `around` equal steps of the turn is less than a half turn. Between two
    /// rings a half turn apart the cage passes through the axis; further apart, its straight
    /// way from one to the next is the short way round, against the turn, and its faces point
    /// inward. A step within 1e-9 degrees of a half turn counts as one, as [`Self::full`] counts
    /// a turn within 1e-9 degrees of 360 as full.
    fn steps_forward(&self, around: usize) -> bool {
        self.angle.abs() / (around as f64) < 180.0 - 1e-9
    }
}

/// Whether every one of `points` lies on the axis through `origin` along `direction`, of any
/// length: within [`JOIN_TOLERANCE`], or a millionth of `reach`, how far the profile reaches
/// from the axis ([`reach_from_axis`]), within which [`revolved`] moves a point of the profile
/// onto the axis. A curve that does is the axis drawn beside the profile, and no part of the
/// profile. Never without points or without a direction.
#[must_use]
pub fn on_axis(points: &[Vec3], origin: Vec3, direction: Vec3, reach: f64) -> bool {
    if direction.normalized().is_none() || points.is_empty() {
        return false;
    }
    let capture = axis_capture(reach);
    let off = |point: &Vec3| line_point_distance(origin, direction, *point);
    points.iter().all(|point| off(point) <= capture)
}

/// How far `points` reach from the axis through `origin` along `direction`, of any length, at
/// the most. Zero for no points and for no direction.
#[must_use]
pub fn reach_from_axis(points: &[Vec3], origin: Vec3, direction: Vec3) -> f64 {
    if direction.normalized().is_none() {
        return 0.0;
    }
    let off = |point: &Vec3| line_point_distance(origin, direction, *point);
    points.iter().map(off).fold(0.0, f64::max)
}

/// An axis: a point of it and its unit direction.
#[derive(Clone, Copy)]
struct Axis {
    origin: Vec3,
    direction: Vec3,
}

impl Axis {
    /// How far along the axis `point` lies from its origin, and the vector to it from the axis.
    fn split(self, point: Vec3) -> (f64, Vec3) {
        let offset = point - self.origin;
        let height = offset.dot(self.direction);
        (height, offset - self.direction * height)
    }

    /// The point of the axis nearest to `point`.
    fn foot(self, point: Vec3) -> Vec3 {
        self.origin + self.direction * self.split(point).0
    }

    /// `point` turned right-handed about the axis by `angle` radians.
    fn turned(self, point: Vec3, angle: f64) -> Vec3 {
        rotate_about(point, self.origin, self.direction, angle)
    }
}

/// A profile as its stations are put on it.
struct Profile {
    /// Its points from end to end, or once round.
    chain: Vec<Vec3>,
    /// How far it turns at each point, in radians.
    turns: Vec<f64>,
    closed: bool,
    /// Whether its first and its last point lie on the axis.
    poles: [bool; 2],
    /// A closed chain that lost its side on the axis.
    opened: bool,
    /// The unit direction from the axis to the profile's side of it.
    side: Vec3,
    /// The directions in which an open profile leaves its first point and arrives at its last,
    /// of any length: zero where no smooth piece starts or ends, and its chord there is the
    /// direction.
    ends: [Vec3; 2],
}

/// The chain cut where it runs along the axis, with its ends there moved onto the axis.
///
/// A closed chain stays off the axis, or has one side on it: two or more points in a row,
/// which are left out but for the two that the rest of the chain then starts and ends on. An
/// open chain may start and end with points on the axis, of which the last one before it
/// leaves the axis and the first one on which it returns are kept.
fn trimmed(chain: Chain, axis: Axis) -> Result<Profile, Refused> {
    let Chain {
        points: chain,
        mut turns,
        ways,
        closed,
    } = chain;
    let count = chain.len();
    let radial: Vec<Vec3> = chain.iter().map(|&point| axis.split(point).1).collect();
    let wider = |best: Vec3, radial: &Vec3| {
        if radial.len() > best.len() {
            *radial
        } else {
            best
        }
    };
    let widest = radial.iter().fold(Vec3::ZERO, wider);
    let reach = widest.len();
    let Some(side) = widest.normalized().filter(|_| reach > JOIN_TOLERANCE) else {
        return Err(Refused::OnAxis);
    };
    let capture = axis_capture(reach);
    let clearance = AXIS_CLEARANCE * reach;
    let beside = |radial: &Vec3| {
        let out = radial.dot(side);
        (*radial - side * out).len() <= 1e-6 * (1.0 + reach) && out >= -capture
    };
    if !radial.iter().all(beside) {
        return Err(Refused::OffPlane);
    }
    let on: Vec<bool> = radial
        .iter()
        .map(|radial| radial.len() <= capture)
        .collect();
    let touching = on.iter().filter(|on| **on).count();
    let profile = |chain, turns, closed, poles, opened, ends| Profile {
        chain,
        turns,
        closed,
        poles,
        opened,
        side,
        ends,
    };
    let (kept, poles, opened) = if closed {
        if touching == 0 {
            if radial.iter().any(|radial| radial.len() < clearance) {
                return Err(Refused::NearAxis);
            }
            let whole = profile(chain, turns, true, [false; 2], false, [Vec3::ZERO; 2]);
            return Ok(whole);
        }
        // A run of points on the axis starts where the point before it lies off the axis.
        let before = on.iter().cycle().skip(count.saturating_sub(1));
        let mut starts = (0..count)
            .zip(on.iter().zip(before))
            .filter(|(_, (on, before))| **on && !**before)
            .map(|(index, _)| index);
        let (Some(start), None) = (starts.next(), starts.next()) else {
            return Err(Refused::Touches);
        };
        if touching < 2 {
            return Err(Refused::Touches);
        }
        // From the last point of the run round the chain to the first point of the run.
        (
            (start + touching - 1, count + 2 - touching),
            [true; 2],
            true,
        )
    } else {
        let leading = on.iter().take_while(|on| **on).count();
        let trailing = on.iter().rev().take_while(|on| **on).count();
        if touching > leading + trailing {
            return Err(Refused::Touches);
        }
        let first = leading.saturating_sub(1);
        let last = count.saturating_sub(trailing.max(1));
        let near = |index: usize| {
            let radius = radial.get(index).map_or(0.0, |radial| radial.len());
            radius > capture && radius < clearance
        };
        if near(first) || near(last) {
            return Err(Refused::NearAxis);
        }
        (
            (first, (last + 1).saturating_sub(first)),
            [leading > 0, trailing > 0],
            false,
        )
    };
    let (first, length) = kept;
    let mut chain: Vec<Vec3> = chain.into_iter().cycle().skip(first).take(length).collect();
    turns = turns.into_iter().cycle().skip(first).take(length).collect();
    let way = |index: usize| ways.get(index.checked_rem(count)?).copied();
    let leaves = way(first).map_or(Vec3::ZERO, |[_, leaves]| leaves);
    let last = first + length.saturating_sub(1);
    let arrives = way(last).map_or(Vec3::ZERO, |[arrives, _]| arrives);
    // An end on the axis is moved onto it, and is no corner of the profile.
    let [starts, ends] = poles;
    if let (Some(point), Some(turn), true) = (chain.first_mut(), turns.first_mut(), starts) {
        *point = axis.foot(*point);
        *turn = 0.0;
    }
    if let (Some(point), Some(turn), true) = (chain.last_mut(), turns.last_mut(), ends) {
        *point = axis.foot(*point);
        *turn = 0.0;
    }
    Ok(profile(
        chain,
        turns,
        false,
        poles,
        opened,
        [leaves, arrives],
    ))
}

/// Turns the profile round so that its faces come to point outward: a closed chain runs
/// anticlockwise about the normal of its plane that is its side of the axis crossed with the
/// axis, and an open chain does with the piece of the axis between its ends. An open chain
/// that encloses no area with the axis, as one square to it, stays as it is drawn. `Err` for a
/// closed chain that encloses none.
fn oriented(profile: &mut Profile, axis: Axis) -> Result<(), Refused> {
    let meridian = |point: &Vec3| {
        let (height, radial) = axis.split(*point);
        [radial.dot(profile.side), height]
    };
    let mut outline: Vec<[f64; 2]> = profile.chain.iter().map(meridian).collect();
    if !profile.closed {
        let feet =
            [outline.last(), outline.first()].map(|end| end.map(|&[_, height]| [0.0, height]));
        outline.extend(feet.into_iter().flatten());
    }
    let after = outline.iter().cycle().skip(1);
    let twice: f64 = outline
        .iter()
        .zip(after)
        .map(|([x, y], [u, v])| x * v - u * y)
        .sum();
    let long = length(&profile.chain);
    if profile.closed && enclosed(&profile.chain).is_none() {
        return Err(Refused::NotFlat);
    }
    if twice < 0.0 && (profile.closed || twice.abs() > 2e-9 * long * long) {
        profile.chain.reverse();
        profile.turns.reverse();
        profile.poles.reverse();
        let [leaves, arrives] = profile.ends;
        profile.ends = [-arrives, -leaves];
    }
    Ok(())
}

/// Whether a profile that leaves the axis along `tangent` makes a pointed tip. The curve that
/// arrives as the profile's mirror image across the axis and leaves as the profile turns there
/// by a half turn less twice the angle between the profile and the axis: by nothing where the
/// profile leaves square to the axis.
fn pointed(tangent: Vec3, axis: Axis, corner_angle: f64) -> bool {
    let up = tangent.dot(axis.direction);
    let across = (tangent - axis.direction * up).len();
    PI - 2.0 * det::atan2(across, up.abs()) > corner_angle.to_radians()
}

/// The stations to add next to a pointed pole, each with its arc length along the profile, in
/// the profile's order: `depth` equal cells of the pole's grid, no longer than `tips` lets a
/// cell be, and then rings whose spacing grows by `tips.growth` from one to the next, the last
/// of which ends on the station next to the pole. None when that station is no further from
/// the pole than a cell may be long. `last` is the pole at the profile's end.
fn tip_stations(
    section: &Section,
    chain: &Measured,
    last: bool,
    depth: usize,
    tips: &TipCells,
) -> Vec<(Vec3, f64)> {
    let lengths = &section.lengths;
    let mut ends = lengths.iter().copied();
    let (pole, next) = if last {
        (ends.next_back(), ends.next_back())
    } else {
        (ends.next(), ends.next())
    };
    let (Some(pole), Some(next)) = (pole, next) else {
        return Vec::new();
    };
    let gap = (next - pole).abs();
    let longest = tips.longest(depth);
    if gap <= longest {
        return Vec::new();
    }
    // With `rings` rings beyond the rim the way to the next station is as long as
    // `depth + g + g^2 + ... + g^rings` cells.
    let (mut widths, mut step, mut rings) = (depth as f64, 1.0, 0);
    while gap / widths > longest && rings < TIP_RINGS {
        step *= tips.growth;
        widths += step;
        rings += 1;
    }
    let cell = gap / widths;
    let mut distances: Vec<f64> = (1..depth).map(|cells| cell * cells as f64).collect();
    let (mut out, mut spacing) = (cell * depth as f64, cell);
    for _ in 0..rings {
        distances.push(out);
        spacing *= tips.growth;
        out += spacing;
    }
    if last {
        distances.reverse();
    }
    let lengths = distances.into_iter().map(|distance| {
        if last {
            pole - distance
        } else {
            pole + distance
        }
    });
    lengths
        .filter_map(|length| Some((chain.along(length)?, length)))
        .collect()
}

/// Whether the curve through the stations of `section` comes within `capture` of the axis
/// anywhere but at a pole. A profile beside the axis keeps its stations off it, but the curve
/// swings a little past them, and where they lie close to the axis it can reach or cross it.
/// The surface at each step of the turn is that curve turned, so it would pass through the
/// axis too.
///
/// The curve is a uniform cubic B-spline, and how far it lies from the axis toward `side` is
/// the same spline over how far its controls do. A span lies among its four controls; beside a
/// held control, which takes the mirror image of its neighbour across it as the control beyond
/// it, the span lies among the held control and the next two on its side all the same. So when
/// every control but a pole lies further out than `capture`, so does the curve. Otherwise each
/// span is measured where it is nearest: its ends are stations, which lie on the profile, and
/// between them its distance, a cubic, is least where its derivative is zero.
fn reaches_axis(section: &Section, axis: Axis, side: Vec3, poles: [bool; 2], capture: f64) -> bool {
    let out: Vec<f64> = section
        .controls
        .iter()
        .map(|&control| (control - axis.origin).dot(side))
        .collect();
    let (count, closed) = (out.len(), section.closed);
    let last = count.saturating_sub(1);
    let [first_pole, last_pole] = poles;
    let pole =
        |index: usize| !closed && ((index == 0 && first_pole) || (index == last && last_pole));
    let clear = |(index, out): (usize, &f64)| pole(index) || *out > capture;
    if out.iter().enumerate().all(clear) {
        return false;
    }
    // A sharp station, and each end of an open profile, is its own control.
    let held = |index: usize| {
        section.sharp.get(index) == Some(&true) || (!closed && (index == 0 || index == last))
    };
    // Round a closed profile the last span ends on the first station.
    let wrapped = |index: usize| index.checked_rem(count).unwrap_or(index);
    let at = |index: usize| out.get(wrapped(index)).copied();
    let spans = if closed { count } else { last };
    (0..spans).any(|from| {
        let to = wrapped(from + 1);
        let (Some(near), Some(far)) = (at(from), at(to)) else {
            return false;
        };
        let before = if held(from) {
            Some(2.0 * near - far)
        } else {
            at(from + last)
        };
        let after = if held(to) {
            Some(2.0 * far - near)
        } else {
            at(to + 1)
        };
        let (Some(before), Some(after)) = (before, after) else {
            return false;
        };
        dips([before, near, far, after], capture)
    })
}

/// Whether the span of a uniform cubic B-spline whose four controls have the values `controls`
/// comes to `capture` or below strictly between its ends.
pub(super) fn dips(controls: [f64; 4], capture: f64) -> bool {
    let [p0, p1, p2, p3] = controls;
    // a + b t + c t^2 + d t^3 from t = 0 at the second control to t = 1 at the third.
    let a = (p0 + 4.0 * p1 + p2) / 6.0;
    let b = 0.5 * (p2 - p0);
    let c = 0.5 * (p0 - 2.0 * p1 + p2);
    let d = (p3 - p0 + 3.0 * (p1 - p2)) / 6.0;
    let value = |t: f64| a + t * (b + t * (c + t * d));
    // The roots of the derivative b + 2 c t + 3 d t^2, in the form that loses no digits when
    // one of them is small; without a square term the second is the root of the line.
    let discriminant = 4.0 * c * c - 12.0 * b * d;
    if discriminant < 0.0 {
        return false;
    }
    let q = -(c + c.signum() * 0.5 * discriminant.sqrt());
    let inside = |t: &f64| *t > 0.0 && *t < 1.0;
    [q / (3.0 * d), b / q]
        .iter()
        .filter(|t| inside(t))
        .any(|&t| value(t) <= capture)
}

/// The first and the last station of the grid of rings. A pole's grid reaches `depth`
/// stations along the profile, or to the first sharp corner when that comes sooner, or to the
/// profile's other end; the grids of two poles leave a segment between their rims.
fn rims(sharp: &[bool], poles: [bool; 2], depth: usize) -> [usize; 2] {
    let last = sharp.len().saturating_sub(1);
    let corner = |index: &usize| sharp.get(*index) == Some(&true);
    let [first, second] = poles;
    let mut low = if first {
        depth.min((1..last).find(corner).unwrap_or(last))
    } else {
        0
    };
    let mut high = if second {
        depth.min((1..last).rev().find(corner).map_or(last, |at| last - at))
    } else {
        0
    };
    while first && second && low + high + 1 > last && low + high > 0 {
        if low >= high {
            low -= 1;
        } else {
            high -= 1;
        }
    }
    [low, last - high.min(last)]
}

/// Where the node `(x, y)` of a wedge's unit square lies in its sector: the share of the way
/// from the pole to the rim, and the share of the wedge's angle. The pole is `(0, 0)`, and the
/// sides `x = 1` and `y = 1` are the rim, which the nodes divide evenly by angle. The way out
/// is the smooth `sqrt(x^2 + y^2 - x^2 y^2)`: square near the pole, and 1 on both outer sides.
fn wedge_map(x: f64, y: f64) -> [f64; 2] {
    if x <= 0.0 && y <= 0.0 {
        return [0.0, 0.0];
    }
    let out = (x * x + y * y - x * x * y * y).max(0.0).sqrt();
    let turn = if x >= y {
        0.5 * y / x
    } else {
        1.0 - 0.5 * x / y
    };
    [out, turn]
}

/// The steps of a turn and the grids at its poles.
#[derive(Clone, Copy)]
struct Steps {
    axis: Axis,
    /// The angle of the first ring and the angle from there to the last, in radians.
    start: f64,
    angle: f64,
    /// The turn closes on itself: its last ring is its first.
    full: bool,
    /// Segments around the axis.
    around: usize,
    /// The grids at a pole, one to each quarter turn or part of one.
    wedges: usize,
    /// The cells from a pole to its rim.
    depth: usize,
    /// The controls of one ring.
    columns: usize,
}

impl Steps {
    /// The angle of ring `ring`.
    fn angle_at(&self, ring: usize) -> f64 {
        self.start + self.angle * ring as f64 / self.around as f64
    }

    /// How many rings of controls there are: a full turn does not repeat its first.
    fn rings(&self) -> usize {
        self.around + usize::from(!self.full)
    }
}

/// A pole and its rim.
struct Pole {
    /// The column of the rim's controls in each ring.
    column: usize,
    /// How far along the profile the pole lies, and its rim.
    lengths: [f64; 2],
    /// Whether the grid's quads face outward as they are, or turned over.
    keep: bool,
}

/// Closes the cage at a pole with a square grid for each wedge. A node is a control of the
/// cage and has its point on the surface in `targets`: the pole, the nodes of the rim, which
/// are controls of the rings, and the new ones, which are put on the surface of revolution of
/// `chain`. Returns the pole's control.
fn add_pole(
    cage: &mut ProfileCage,
    targets: &mut Vec<Vec3>,
    chain: &Measured,
    steps: &Steps,
    pole: &Pole,
) -> Option<usize> {
    let (wedges, depth, rings) = (steps.wedges, steps.depth, steps.rings());
    let [at_pole, at_rim] = pole.lengths;
    let centre = cage.points.len();
    let tip = chain.along(at_pole)?;
    cage.points.push(tip);
    targets.push(tip);
    let mut inner = BTreeMap::<[usize; 3], usize>::new();
    let mut node = |cage: &mut ProfileCage, wedge: usize, a: usize, b: usize| -> Option<usize> {
        if a == 0 && b == 0 {
            return Some(centre);
        }
        // A wedge's first side is the second side of the wedge before it.
        let [wedge, a, b] = if b == 0 && (wedge > 0 || steps.full) {
            let before = if wedge == 0 { wedges } else { wedge };
            [before.saturating_sub(1), 0, a]
        } else {
            [wedge, a, b]
        };
        if a == depth || b == depth {
            let step = if a == depth { b } else { 2 * depth - a };
            let ring = (wedge * 2 * depth + step).checked_rem(rings)?;
            return Some(ring * steps.columns + pole.column);
        }
        if let Some(&id) = inner.get(&[wedge, a, b]) {
            return Some(id);
        }
        let [out, turn] = wedge_map(a as f64 / depth as f64, b as f64 / depth as f64);
        let angle = steps.start + steps.angle * (wedge as f64 + turn) / wedges as f64;
        let source = chain.along(at_pole + (at_rim - at_pole) * out)?;
        let point = steps.axis.turned(source, angle);
        let id = cage.points.len();
        cage.points.push(point);
        targets.push(point);
        inner.insert([wedge, a, b], id);
        Some(id)
    };
    for wedge in 0..wedges {
        for a in 0..depth {
            for b in 0..depth {
                let mut face = vec![
                    node(cage, wedge, a, b)?,
                    node(cage, wedge, a + 1, b)?,
                    node(cage, wedge, a + 1, b + 1)?,
                    node(cage, wedge, a, b + 1)?,
                ];
                if !pole.keep {
                    face.reverse();
                }
                cage.faces.push(face);
            }
        }
    }
    Some(centre)
}

/// The cage of the single chain `paths` turned about the axis of `turn`. One path ends where
/// the next starts. The chain is open, or closed when the last path ends where the first
/// starts; it lies in one half-plane beside the axis, and does not cross or touch itself.
///
/// A positive angle turns the profile right-handed about the axis as `turn` gives it. With
/// `toward`, the normal of the plane the profile is drawn in, it turns the profile to the side
/// of its plane that `toward` points to, whichever way the axis points.
///
/// An end of the chain on the axis is a pole; a closed chain with one whole side on the axis
/// loses that side and has two. Once round, a closed chain makes a ring, an open one with
/// both ends on the axis a closed surface, and any other a sheet. A partial turn of a closed
/// chain that stays off the axis is closed at both ends with `turn.caps`, each end with the
/// grid an extrusion's end takes; any other partial turn is a sheet whose corners stay where
/// they are. Faces point out of a closed surface and away from the axis.
///
/// The cage has the controls ring by ring from the start of the turn, each ring from the
/// profile's first station off the grids at the axis to its last, then the controls of those
/// grids or of two closed ends; the quads, facing outward from a solid and away from the axis
/// on a sheet; the sharp edges and the fixed controls.
pub fn revolved(paths: &[Path], toward: Option<Vec3>, turn: &Turn) -> Result<ProfileCage, Refused> {
    if !turn.in_range() {
        return Err(Refused::Settings);
    }
    let mut axis = match turn.direction.normalized() {
        Some(direction) if turn.origin.is_finite() && turn.origin.len() <= REACH => Axis {
            origin: turn.origin,
            direction,
        },
        _ => return Err(Refused::Axis),
    };
    let full = turn.full();
    let angle = if full {
        TAU.copysign(turn.angle)
    } else {
        turn.angle.to_radians()
    };
    // A closed chain of fewer than three points goes out and back along one line.
    let no_area = |refused| match refused {
        Refused::Open => Refused::NotFlat,
        other => other,
    };
    let chain = joined(paths).map_err(no_area)?;
    let drawn = chain.closed.then(|| chain.points.clone());
    let mut profile = trimmed(chain, axis)?;
    // Turned right-handed about the axis, the profile sets out along the axis crossed with its
    // side of the axis.
    let sets_out = axis.direction.cross(profile.side);
    if toward.is_some_and(|toward| sets_out.dot(toward) < 0.0) {
        axis.direction = -axis.direction;
    }
    // A closed chain as it is drawn, with a side it has on the axis; an open one from where it
    // leaves the axis to where it returns.
    let outline = drawn.as_deref().unwrap_or(&profile.chain);
    let normal = profile.side.cross(axis.direction);
    let tolerance = paths.iter().map(|path| path.tolerance).fold(0.0, f64::max);
    let mut search = Search::default();
    if meets_itself(outline, drawn.is_some(), normal, tolerance, &mut search)? {
        return Err(Refused::MeetsItself);
    }
    oriented(&mut profile, axis)?;
    let Profile {
        chain,
        turns,
        closed,
        poles,
        opened,
        side,
        ends,
    } = profile;
    if opened && !full && turn.caps {
        return Err(Refused::PoleCaps);
    }
    let capped = closed && !full && turn.caps;
    let segments = turn.segments + usize::from(capped && turn.segments % 2 == 1);
    if closed && segments < 3 {
        return Err(Refused::Settings);
    }
    if poles == [true; 2] && segments < 3 {
        return Err(Refused::TwoPoles);
    }
    let corner_angle = turn.corner_angle.to_radians();
    let mut section = Section::new(&chain, &turns, closed, corner_angle, segments)?;
    let pole_count = poles.iter().filter(|pole| **pole).count();
    let (wedges, around, depth) = if pole_count > 0 {
        turn.wedges()
    } else {
        (0, turn.around, 0)
    };
    if !turn.steps_forward(around) {
        return Err(Refused::WideStep);
    }
    // A pole stays where it is at a pointed tip, and on the edge of a sheet, which would
    // otherwise round it off. The profile leaves a pole the way its curve does there: along
    // its first chord only where no smooth piece ends on the pole.
    let [leaves, arrives] = ends;
    let tips = [
        (leaves, chain.first(), chain.get(1)),
        (arrives, chain.last(), chain.iter().rev().nth(1)),
    ];
    let tips = tips.map(|(way, end, inner)| {
        let chord = end.zip(inner).map(|(&end, &inner)| inner - end);
        let tangent = if way.len() > 0.0 { Some(way) } else { chord };
        tangent.is_some_and(|tangent| pointed(tangent, axis, turn.corner_angle))
    });
    let measured = Measured::new(&chain);
    for (last, (pole, tip)) in [false, true].into_iter().zip(poles.into_iter().zip(tips)) {
        if pole && tip {
            let new = tip_stations(&section, &measured, last, depth, &turn.tips);
            let at = if last {
                section.stations.len().saturating_sub(1)
            } else {
                1
            };
            section.insert(at, &new)?;
        }
    }
    // The stations are final: the curve through them stays off the axis, as the profile does.
    let reach = reach_from_axis(&chain, axis.origin, axis.direction);
    let capture = axis_capture(reach);
    if reaches_axis(&section, axis, side, poles, capture) {
        return Err(Refused::CurveMeetsAxis);
    }
    let last = section.stations.len().saturating_sub(1);
    let [low, high] = if closed {
        [0, last]
    } else {
        rims(&section.sharp, poles, depth)
    };
    let band = |values: &[Vec3]| -> Vec<Vec3> {
        let band = values.iter().skip(low).take(high + 1 - low);
        band.copied().collect()
    };
    let (controls, stations) = (band(&section.controls), band(&section.stations));
    let steps = Steps {
        axis,
        start: if turn.symmetric { -0.5 * angle } else { 0.0 },
        angle,
        full,
        around,
        wedges,
        depth,
        columns: controls.len(),
    };
    // Two neighbouring rings lie a chord of one step apart at each station, the least at the
    // station nearest the axis.
    let radius = |station: &Vec3| axis.split(*station).1.len();
    let nearest = stations.iter().map(radius).fold(f64::INFINITY, f64::min);
    let gap = 2.0 * nearest * det::sin(0.5 * angle.abs() / around as f64);
    if gap.is_nan() || gap <= JOIN_TOLERANCE {
        return Err(Refused::Crowded);
    }
    let carried = |points: &[Vec3], ring: usize| -> Vec<Vec3> {
        let angle = steps.angle_at(ring);
        let turned = points.iter().map(|&point| axis.turned(point, angle));
        turned.collect()
    };
    let sharp: Vec<bool> = section
        .sharp
        .iter()
        .skip(low)
        .take(high + 1 - low)
        .copied()
        .collect();
    // With the profile running anticlockwise about its side of the axis crossed with the axis,
    // the quad from one station and ring to the next station, then to the next ring, faces the
    // axis when the turn is right-handed.
    let mut cage = stack::stacked(stack::Stack {
        rings: (0..steps.rings())
            .map(|ring| carried(&controls, ring))
            .collect(),
        sharp: &sharp,
        creased: &[],
        columns: if closed {
            stack::Columns::Closed
        } else {
            stack::Columns::Open(poles.map(|pole| !pole))
        },
        closed: full,
        solve: true,
        keep: angle < 0.0,
    });
    if capped {
        // The profile's ring runs anticlockwise about this normal, which points out of the
        // solid at the start of a right-handed turn and into it at its end.
        let normal = side.cross(axis.direction);
        stack::capped(
            &mut cage,
            &section.controls,
            &section.sharp,
            normal,
            [(0, angle > 0.0), (around, angle < 0.0)],
            |ring, point| axis.turned(point, steps.angle_at(ring)),
        )?;
    }
    // The point on the surface of every control of a profile on the axis.
    let mut targets = Vec::<Vec3>::new();
    if pole_count > 0 {
        targets = (0..steps.rings())
            .flat_map(|ring| carried(&stations, ring))
            .collect();
        let total = section.lengths.last().copied().unwrap_or(0.0);
        let at = |station: usize| section.lengths.get(station).copied().unwrap_or(0.0);
        // The grid's first side runs away from the pole: along the profile at its start, and
        // against it at its end, where the quads face the other way round.
        let grids = [
            (poles[0], tips[0], 0, [0.0, at(low)], angle < 0.0),
            (
                poles[1],
                tips[1],
                steps.columns.saturating_sub(1),
                [total, at(high)],
                angle > 0.0,
            ),
        ];
        for (pole, tip, column, lengths, keep) in grids {
            if !pole {
                continue;
            }
            let pole = Pole {
                column,
                lengths,
                keep,
            };
            let centre = add_pole(&mut cage, &mut targets, &measured, &steps, &pole);
            let centre = centre.ok_or(Refused::Settle)?;
            if tip || !full {
                cage.corners.push(centre);
            }
        }
    }
    // The cage has all its quads; what follows only moves controls.
    if cage.faces.len() > turn.faces {
        return Err(Refused::Faces(cage.faces.len()));
    }
    if pole_count > 0 {
        // The size of the cage that the solve is exact to: how far it reaches from the axis,
        // wherever along the axis its origin is.
        let reach = reach_from_axis(&targets, axis.origin, axis.direction);
        let ProfileCage {
            points,
            faces,
            creases,
            corners,
            ..
        } = &mut cage;
        limit::interpolate(points, faces, creases, corners, &targets, reach)?;
    }
    if cage.points.iter().any(|point| !point.is_finite()) {
        return Err(Refused::Settle);
    }
    Ok(cage)
}
