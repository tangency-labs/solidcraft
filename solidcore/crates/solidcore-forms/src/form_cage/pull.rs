//! Pull: where a Form point lands when it is pulled onto a target body.
//!
//! The caller measures the target on its exact geometry. For any point it reports a [`Probe`]:
//! the target's nearest point (the foot), the side of the target's material the point lies on,
//! and the target's outward normal there when the point lies on the target. From probes this
//! module works out the signed distance from the material and the direction in which it grows
//! fastest (its gradient), and lands points where that distance is the offset:
//!
//! - A point pulled to its nearest target point first goes the offset off its foot, on the side
//!   it lies on next to the foot ([`first_guess`]), then follows the distance field
//!   ([`land`]) until its measured distance is the offset. Off a convex edge it keeps the offset
//!   from the edge (the rounded offset); next to a concave edge or in an inner corner, where the
//!   first place lies nearer another face, it moves on until it is the offset from all of them.
//! - A point pulled along a line starts where the line crosses the target, on the side the
//!   offset lies on ([`line_start`], [`sheet_line_start`]), and walks the line to a place at
//!   the offset. Where the line meets the distance's gradient squarely enough it takes Newton's
//!   step; where it grazes (the distance hardly changes along it) it takes the distance still
//!   missing, then twice, four times and so on as much while the offset stays ahead, so a place
//!   far along a grazing line is reached in a few steps. A step that passes the offset brackets
//!   the place. Where the line runs along the target (at the distance's slope along it the
//!   offset lies farther on than two points of a Form can be apart) the steps do not grow.
//!
//!   A walk measures only where it stops. Between two stops short of the offset it sees neither
//!   a place where the distance comes to the offset and falls back, nor that the line went
//!   through the target (a wall thinner than the step). So the place it finds is the nearest one
//!   wherever the distance keeps growing along the line up to it.
//!
//! - No walk knows the target's faces, only distances. A place it finds can lie behind a part
//!   of the target thinner than a step, or thinner than the offset a point pulled to its nearest
//!   place begins off its foot ([`first_guess`]). So the caller looks for the target's faces
//!   between the place on the target the point is pulled to (its foot, or the line's crossing)
//!   and the place found ([`way_between`], [`crosses_target`]): a place behind one is not the
//!   point's.
//!
//! Every landing is measured. A place at the offset the walk cannot find (a gap narrower than
//! twice the offset, a line that runs along a face at less than the offset for good) is reported
//! as [`Landing::Missed`], with the distance the point came to, never guessed.
//!
//! An open target (a surface body) has no inside: its caller reports every point off it as
//! outside, so a point keeps its own side of the sheet.

use super::{bad, control_normals, finite, unit};
use solidcore_kernel::{Result, Vec3};

/// Largest offset from the target a pull accepts, in mm.
pub const MAX_OFFSET: f64 = 1_000.0;
/// Largest coordinate of a pulled point, in mm: the Form coordinate budget, each coordinate on
/// its own as the cage checks it.
const COORDINATE_LIMIT: f64 = 100_000.0;
/// Most measuring steps one landing takes.
const MAX_STEPS: usize = 64;
/// A line meeting the distance's gradient at a smaller cosine than this grazes: it is walked in
/// steps of the distance still missing, each in a row twice as many times it ([`step`]), not
/// in Newton's, and a raise along it moves at most `1 / GRAZING` times the raise.
const GRAZING: f64 = 0.05;
/// The farthest two points within the coordinate budget are apart (mm): the budget's diagonal,
/// with sqrt(3) rounded up to 1.75. A place farther along a line than this is none a walk can
/// land at.
const LONGEST_WAY: f64 = 2.0 * 1.75 * COORDINATE_LIMIT;
/// How far on (mm) a landed point is looked at again for another face as near.
const LOOK_ON: f64 = 0.01;

/// Which side of the target's material a measured point lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Outside the material (for an open target: off it).
    Outside,
    /// In the material.
    Inside,
    /// On the target, within its modelling tolerance.
    On,
}

/// What the caller measured at a point against the target's exact geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// The target's point nearest the measured point.
    pub foot: Vec3,
    /// The side of the material the measured point lies on.
    pub side: Side,
    /// The target's outward normal at the foot, where the caller has it. A point
    /// [`Side::On`] the target needs it.
    pub normal: Option<Vec3>,
}

/// The signed distance of a point from the target's material and its gradient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    /// Distance from the material in mm: positive outside, negative inside, zero on it.
    pub value: f64,
    /// Unit direction in which the distance grows fastest: away from the foot outside, towards
    /// it inside, the outward normal on the target.
    pub gradient: Vec3,
}

/// The signed distance of `point` from the target, as `probe` measured it there. `None` where
/// it has no direction: a point on the target, or as near its foot as no direction can be told,
/// without a normal.
#[must_use]
pub fn signed_distance(point: Vec3, probe: Probe) -> Option<Distance> {
    if !finite(point) || !finite(probe.foot) {
        return None;
    }
    let normal = probe.normal.filter(|&n| finite(n)).and_then(unit);
    let away = point - probe.foot;
    let length = away.length();
    let sign = match probe.side {
        Side::On => {
            return normal.map(|gradient| Distance {
                value: 0.0,
                gradient,
            })
        }
        Side::Outside => 1.0,
        Side::Inside => -1.0,
    };
    let gradient = unit(away).map(|a| a * sign).or(normal)?;
    Some(Distance {
        value: sign * length,
        gradient,
    })
}

/// The point to classify to learn which side of the target `point` lies on next to `foot`, its
/// nearest point on the picked faces: a hair off the foot towards the point (the point itself
/// when it is that near). That side is the material's side at the foot even where faces other
/// than the picked ones lie between the foot and the point. `None` for a point on the target
/// within `on_target`, which has no direction from its foot.
#[must_use]
pub fn side_probe(point: Vec3, foot: Vec3, on_target: f64) -> Option<Vec3> {
    let away = point - foot;
    let length = away.length();
    if !(length.is_finite() && on_target.is_finite() && length > on_target) {
        return None;
    }
    let step = (16.0 * on_target).max(1e-6).min(length);
    Some(foot + away * (step / length))
}

/// Where a point pulled to its nearest target point `foot` goes first: `offset` mm off the foot
/// on the side `side` of the material the point lies on next to the foot (as [`side_probe`]'s
/// point was classified), out of the material for a point inside it. A point on the target
/// (within `on_target`, or classified [`Side::On`]) goes along `normal`, the target's outward
/// normal at the foot. [`land`] then makes the distance the offset where this place lies nearer
/// another part of the target.
///
/// # Errors
/// [`solidcore_kernel::SolidError::InvalidInput`] for coordinates outside the Form budget, an offset that
/// is not finite or larger than [`MAX_OFFSET`], an `on_target` that is negative or not finite,
/// and a nonzero offset for a point on the target where the target has no normal.
pub fn first_guess(
    point: Vec3,
    foot: Vec3,
    side: Side,
    normal: Option<Vec3>,
    offset: f64,
    on_target: f64,
) -> Result<Vec3> {
    check_offset(offset)?;
    if !bounded(point) || !bounded(foot) {
        return Err(bad(
            "pulled points must be finite and within the Form coordinate budget",
        ));
    }
    if !(on_target.is_finite() && on_target >= 0.0) {
        return Err(bad("pull target tolerance must be finite and not negative"));
    }
    if offset == 0.0 {
        return Ok(foot);
    }
    let from_foot = point - foot;
    let away = match side {
        Side::Outside if from_foot.length() > on_target => unit(from_foot),
        Side::Inside if from_foot.length() > on_target => unit(-from_foot),
        _ => normal.filter(|&n| finite(n)).and_then(unit),
    }
    .ok_or_else(|| {
        bad("the target has no outward normal where the point meets it, so no offset can be measured")
    })?;
    let guess = foot + away * offset;
    if !bounded(guess) {
        return Err(bad(
            "pulled points must be finite and within the Form coordinate budget",
        ));
    }
    Ok(guess)
}

/// The two points to classify, a hair ahead of and behind `crossing` along unit `direction`,
/// to learn which way along the line the material lies ([`line_start`]). `None` for a direction
/// of no length or a point that is not finite.
#[must_use]
pub fn line_probes(crossing: Vec3, direction: Vec3, on_target: f64) -> Option<[Vec3; 2]> {
    let direction = unit(direction)?;
    if !finite(crossing) || !on_target.is_finite() {
        return None;
    }
    let step = (16.0 * on_target).max(1e-6);
    Some([crossing + direction * step, crossing - direction * step])
}

/// Where a walk along the line through `crossing` (where the line crosses a solid target) with
/// unit `direction` starts: [`line_probes`]' point on the side of the material `offset` lies
/// on, outside for a positive offset and inside for a negative one, as `ahead` and `behind` were
/// classified. `None` where the line only touches the target there (both probes on one side)
/// and for an unusable line.
#[must_use]
pub fn line_start(
    crossing: Vec3,
    direction: Vec3,
    ahead: Side,
    behind: Side,
    offset: f64,
    on_target: f64,
) -> Option<Vec3> {
    let [front, back] = line_probes(crossing, direction, on_target)?;
    if offset == 0.0 {
        return Some(crossing);
    }
    let want = if offset > 0.0 {
        Side::Outside
    } else {
        Side::Inside
    };
    let other = if offset > 0.0 {
        Side::Inside
    } else {
        Side::Outside
    };
    match (ahead, behind) {
        (a, b) if a == want && b != want => Some(front),
        (a, b) if b == want && a != want => Some(back),
        (Side::On, b) if b == other => Some(front),
        (a, Side::On) if a == other => Some(back),
        _ => None,
    }
}

/// Where a walk along the line through `crossing` with unit `direction` starts when the target
/// is open (a surface body): a hair off the sheet on the side `point`, the pulled point, came
/// from, or on the side `normal` (the sheet's normal there) faces for a point on the sheet
/// (within `on_target`). `None` for a point on the sheet where the sheet has no normal, or an
/// unusable line.
#[must_use]
pub fn sheet_line_start(
    point: Vec3,
    crossing: Vec3,
    direction: Vec3,
    normal: Option<Vec3>,
    on_target: f64,
) -> Option<Vec3> {
    let [front, back] = line_probes(crossing, direction, on_target)?;
    let direction = unit(direction)?;
    let along = (point - crossing).dot(direction);
    let toward = if (point - crossing).length() > on_target && along != 0.0 {
        along
    } else {
        normal.filter(|&n| finite(n)).and_then(unit)?.dot(direction)
    };
    if toward > 0.0 {
        Some(front)
    } else if toward < 0.0 {
        Some(back)
    } else {
        None
    }
}

/// How a point is walked to its offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    /// Along the distance's gradient (a point pulled to its nearest target point).
    Nearest,
    /// Along this line (either way, as the distance asks).
    Line(Vec3),
}

/// A point to land: where its walk starts and how it walks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    /// Where the walk starts: [`first_guess`]'s point, a line start, or an earlier landing.
    pub point: Vec3,
    /// How it walks.
    pub aim: Aim,
}

/// Where a point landed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landing {
    /// At this point, measured at the offset within the tolerance.
    At(Vec3),
    /// No place at the offset was found; where the walk came nearest it, the distance from the
    /// material was this.
    Missed(f64),
    /// The target could not be measured at a point the walk reached.
    Unmeasured,
}

/// One point's walk.
#[derive(Clone, Copy)]
enum Walk {
    /// Along the gradient from `at`.
    Gradient { at: Vec3 },
    /// Along the line `direction` through `origin`, at `t`; `grazed` steps in a row were taken
    /// where the line grazes.
    March {
        origin: Vec3,
        direction: Vec3,
        t: f64,
        grazed: u32,
    },
    /// Along the line, between `lo` (still short of the offset, missing `miss_lo`) and `hi`
    /// (past it, `miss_hi` < 0), the Illinois way. Until `hi` is measured (`miss_hi` is NaN) it
    /// is a march's step, the `grazed`-th in a row where the line grazes.
    Bracket {
        origin: Vec3,
        direction: Vec3,
        lo: f64,
        miss_lo: f64,
        hi: f64,
        miss_hi: f64,
        t: f64,
        grazed: u32,
    },
}

impl Walk {
    fn at(&self) -> Vec3 {
        match *self {
            Walk::Gradient { at } => at,
            Walk::March {
                origin,
                direction,
                t,
                ..
            }
            | Walk::Bracket {
                origin,
                direction,
                t,
                ..
            } => origin + direction * t,
        }
    }
}

/// Land each of `starts` `offset` mm from the target's material (negative: in it). `measure` is
/// given the points to measure, all the walks' next points at once, and answers a [`Probe`] for
/// each (`None` where the target could not be measured there). A walk ends where the measured
/// distance is the offset within `tolerance`, or after 64 measurements ([`Landing::Missed`]). An
/// offset of zero lands on the start without measuring (a foot or a crossing is on the target
/// already).
///
/// # Errors
/// [`solidcore_kernel::SolidError::InvalidInput`] for a tolerance that is not finite and positive, a start
/// outside the Form budget, an offset that is not finite or larger than [`MAX_OFFSET`], a line
/// of no length, and a `measure` that does not answer one probe a point.
pub fn land<F>(
    starts: &[Start],
    offset: f64,
    tolerance: f64,
    mut measure: F,
) -> Result<Vec<Landing>>
where
    F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
{
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(bad("pull landing tolerance must be finite and positive"));
    }
    check_offset(offset)?;
    let mut walks = Vec::new();
    let mut outcomes = Vec::new();
    for start in starts {
        if !bounded(start.point) {
            return Err(bad(
                "pulled points must be finite and within the Form coordinate budget",
            ));
        }
        let walk = match start.aim {
            Aim::Nearest => Walk::Gradient { at: start.point },
            Aim::Line(direction) => Walk::March {
                origin: start.point,
                direction: unit(direction)
                    .ok_or_else(|| bad("pull direction must be finite and nonzero"))?,
                t: 0.0,
                grazed: 0,
            },
        };
        walks.push(walk);
        outcomes.push((offset == 0.0).then_some(Landing::At(start.point)));
    }
    // Nearest the offset so far, for a walk that misses: (|miss|, distance).
    let mut best: Vec<Option<(f64, f64)>> = vec![None; starts.len()];
    for _ in 0..MAX_STEPS {
        let active: Vec<usize> = outcomes
            .iter()
            .enumerate()
            .filter_map(|(i, o)| o.is_none().then_some(i))
            .collect();
        if active.is_empty() {
            break;
        }
        let points: Vec<Vec3> = active
            .iter()
            .filter_map(|&i| walks.get(i).map(Walk::at))
            .collect();
        let probes = measure(&points);
        if probes.len() != points.len() {
            return Err(bad("pull measurement must answer every point"));
        }
        for ((&i, &point), probe) in active.iter().zip(&points).zip(probes) {
            let (Some(walk), Some(outcome), Some(best)) =
                (walks.get_mut(i), outcomes.get_mut(i), best.get_mut(i))
            else {
                return Err(bad("invalid pull walk"));
            };
            let Some(distance) = probe.and_then(|p| signed_distance(point, p)) else {
                *outcome = Some(Landing::Unmeasured);
                continue;
            };
            let miss = offset - distance.value;
            if best.is_none_or(|(b, _)| miss.abs() < b) {
                *best = Some((miss.abs(), distance.value));
            }
            if miss.abs() <= tolerance {
                *outcome = Some(Landing::At(point));
                continue;
            }
            *walk = step(*walk, miss, distance.gradient);
            if !bounded(walk.at()) {
                *outcome = Some(missed(*best));
            }
        }
    }
    Ok(outcomes
        .into_iter()
        .zip(best)
        .map(|(o, b)| o.unwrap_or_else(|| missed(b)))
        .collect())
}

fn missed(best: Option<(f64, f64)>) -> Landing {
    best.map_or(Landing::Unmeasured, |(_, distance)| {
        Landing::Missed(distance)
    })
}

/// The walk's next point, from where it is: `miss` (offset minus distance) still to go and the
/// distance's `gradient` there.
fn step(walk: Walk, miss: f64, gradient: Vec3) -> Walk {
    match walk {
        // Newton's step on the distance: exact while the foot stays, and short of the offset
        // where another face comes nearer, which the next step measures.
        Walk::Gradient { at } => Walk::Gradient {
            at: at + gradient * miss,
        },
        Walk::March {
            origin,
            direction,
            t,
            grazed,
        } => {
            let slope = direction.dot(gradient);
            // A safe step goes `|miss|` the way the distance changes: the distance changes no
            // faster than the step, so it cannot pass the nearest place at the offset. Along a
            // grazing line that step gains only `slope` of what is missing, so each one in a
            // row takes twice as many times what is missing as the one before: a place the
            // distance grows to is passed after a few, and bracketed. Where at this slope the
            // offset lies farther on than a walk can go ([`LONGEST_WAY`]) there is no place to
            // hurry to: that is a line along the target, whose slope is rounding alone and
            // tells no way, and there the step stays the safe one.
            let safe = if slope >= 0.0 { miss } else { -miss };
            let (next, grazed) = if slope.abs() >= GRAZING {
                (t + miss / slope, 0)
            } else if slope.abs() * LONGEST_WAY >= miss.abs() {
                let times = f64::from(1_u32 << grazed.min(31));
                (t + safe * times, grazed.saturating_add(1))
            } else {
                (t + safe, 0)
            };
            Walk::Bracket {
                origin,
                direction,
                lo: t,
                miss_lo: miss,
                hi: next,
                miss_hi: f64::NAN,
                t: next,
                grazed,
            }
        }
        Walk::Bracket {
            origin,
            direction,
            lo,
            miss_lo,
            hi,
            miss_hi,
            t,
            grazed,
        } => {
            if miss_hi.is_nan() {
                // The step from `lo` has been measured: on the same side of the offset it is
                // the walk's new place; past it, the place is bracketed.
                if miss.signum() == miss_lo.signum() {
                    return step(
                        Walk::March {
                            origin,
                            direction,
                            t,
                            grazed,
                        },
                        miss,
                        gradient,
                    );
                }
                return bracketed(origin, direction, lo, miss_lo, t, miss);
            }
            // Within the bracket: keep the end on this side, halve the other end's miss.
            if miss.signum() == miss_lo.signum() {
                bracketed(origin, direction, t, miss, hi, miss_hi * 0.5)
            } else {
                bracketed(origin, direction, lo, miss_lo * 0.5, t, miss)
            }
        }
    }
}

/// The next point inside a bracket: where the line through its ends' misses crosses zero, or
/// the middle when that falls outside.
fn bracketed(origin: Vec3, direction: Vec3, lo: f64, miss_lo: f64, hi: f64, miss_hi: f64) -> Walk {
    let span = miss_lo - miss_hi;
    let t = if span == 0.0 {
        f64::NAN
    } else {
        lo + (hi - lo) * (miss_lo / span)
    };
    let inside = (t - lo) * (t - hi) < 0.0;
    Walk::Bracket {
        origin,
        direction,
        lo,
        miss_lo,
        hi,
        miss_hi,
        t: if inside { t } else { (lo + hi) * 0.5 },
        grazed: 0,
    }
}

/// How far a landed point moves when its offset grows by 1 mm, where the distance's gradient at
/// it is `gradient`: along the gradient for a point pulled to its nearest target point, along its
/// line for a point pulled along one (at most `1 / GRAZING` mm where the line grazes). `None`
/// for a gradient or line of no length.
fn raise_direction(aim: Aim, gradient: Vec3) -> Option<Vec3> {
    let gradient = unit(gradient)?;
    match aim {
        Aim::Nearest => Some(gradient),
        Aim::Line(direction) => {
            let direction = unit(direction)?;
            let slope = direction.dot(gradient);
            let slope = if slope.abs() >= GRAZING {
                slope
            } else if slope < 0.0 {
                -GRAZING
            } else {
                GRAZING
            };
            Some(direction / slope)
        }
    }
}

/// The way each landed point goes on from `offset`, as long as it has to go for 1 mm more
/// (deeper into the material for a negative offset); `None` where no distance could be measured.
/// A point as near to several faces (in an inner corner, or in a corner from inside) goes away
/// from all of them: a look a little on the way finds the next one. `measure` is as for [`land`].
///
/// # Errors
/// [`solidcore_kernel::SolidError::InvalidInput`] for a `measure` that does not answer one probe a point.
pub fn raise_ways<F>(landed: &[Start], offset: f64, mut measure: F) -> Result<Vec<Option<Vec3>>>
where
    F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
{
    let on = if offset < 0.0 { -1.0 } else { 1.0 };
    let sum = |gradients: &[Vec3]| gradients.iter().fold(Vec3::ZERO, |sum, &g| sum + g);
    let mut gradients: Vec<Vec<Vec3>> = vec![Vec::new(); landed.len()];
    for _ in 0..3 {
        let points: Vec<Vec3> = landed
            .iter()
            .zip(&gradients)
            .map(|(start, g)| start.point + sum(g) * (on * LOOK_ON))
            .collect();
        let probes = measure(&points);
        if probes.len() != points.len() {
            return Err(bad("pull measurement must answer every point"));
        }
        for ((known, probe), &point) in gradients.iter_mut().zip(probes).zip(&points) {
            let found = probe.and_then(|p| signed_distance(point, p));
            let found = found.map(|distance| distance.gradient);
            known.extend(found.filter(|g| known.iter().all(|k| k.dot(*g) < 0.99)));
        }
    }
    Ok(landed
        .iter()
        .zip(&gradients)
        .map(|(start, g)| raise_direction(start.aim, sum(g)).map(|way| way * on))
        .collect())
}

/// The Form's unit normal at each of `points`: the sum of the vector areas of the faces around
/// the point (each face's normal weighted by its area, so a small sliver does not tilt it), or
/// `None` for a point no face uses or whose faces cancel out. Faces may have any number of
/// corners; their winding gives the normal's sense.
///
/// # Errors
/// [`solidcore_kernel::SolidError::InvalidInput`] for a cage past its budget and a face with fewer than three
/// corners, an index past the points or a corner that is not finite.
pub fn point_normals(points: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Option<Vec3>>> {
    let normals = control_normals(points, faces)?;
    Ok(normals.into_iter().map(unit).collect())
}

/// The landed points raised: each of `landed` moved its `raise` along its `way`
/// ([`raise_ways`]). The lists go together; what one has beyond the shortest is left out.
#[must_use]
pub fn raised(landed: &[Vec3], ways: &[Vec3], raises: &[f64]) -> Vec<Vec3> {
    landed
        .iter()
        .zip(ways)
        .zip(raises)
        .map(|((&point, &way), &raise)| point + way * raise)
        .collect()
}

/// The farthest any point went from where it was in `from` to where it is in `to`; 0 for none.
#[must_use]
pub fn largest_move(from: &[Vec3], to: &[Vec3]) -> f64 {
    from.iter()
        .zip(to)
        .map(|(&a, &b)| (b - a).length())
        .fold(0.0, f64::max)
}

/// The straight way from `from` to `to`, the direction of the ray that [`crosses_target`]'s
/// crossings are cast along; `None` where they are one point, or not finite.
#[must_use]
pub fn way_between(from: Vec3, to: Vec3) -> Option<Vec3> {
    let way = to - from;
    (finite(way) && way.length() > 0.0).then_some(way)
}

/// Whether a point that went straight from `from` to `to` passed the target on its way: one of
/// `crossings` (where the ray from `from` along [`way_between`] meets the target's faces) lies
/// between the two, more than `on_target` from either. An open target has no inside to tell its
/// sides apart by ([`Side`]): its distance is the offset on the far side of a fold as well, and
/// only a crossing tells that a point ended there.
#[must_use]
pub fn crosses_target(from: Vec3, to: Vec3, crossings: &[Vec3], on_target: f64) -> bool {
    let length = from.distance(to);
    crossings.iter().any(|&crossing| {
        let along = from.distance(crossing);
        along > on_target && along < length - on_target
    })
}

/// The inverse of how the surface points one edit moves follow their controls: the points, and a
/// row a control with how much of each point's own move that control takes ([`lever`]).
pub type Inverse<'a> = (&'a [usize], &'a [Vec<f64>]);

/// How the controls move when a pulled point goes one unit of its way: `rest` is where the point
/// and the points that follow it (its symmetry partners) stand, `moved` where they stand after
/// that unit. Control points move as their points do. Surface points (`inverse`) move the
/// controls of the edit that placed them, each by its share of every point's move; a point that
/// edit did not place moves nothing. Controls that move less than 1e-9 are left out.
#[must_use]
pub fn lever(
    rest: &[(usize, Vec3)],
    moved: &[(usize, Vec3)],
    inverse: Option<Inverse<'_>>,
) -> Vec<(usize, Vec3)> {
    let mut controls: std::collections::BTreeMap<usize, Vec3> = std::collections::BTreeMap::new();
    for &(id, to) in moved {
        let Some(&(_, from)) = rest.iter().find(|(at, _)| *at == id) else {
            continue;
        };
        let by = to - from;
        match inverse {
            None => *controls.entry(id).or_insert(Vec3::ZERO) += by,
            Some((points, shares)) => {
                let Some(column) = points.iter().position(|&point| point == id) else {
                    continue;
                };
                for (&control, row) in points.iter().zip(shares) {
                    let share = row.get(column).copied().unwrap_or(0.0);
                    *controls.entry(control).or_insert(Vec3::ZERO) += by * share;
                }
            }
        }
    }
    controls
        .into_iter()
        .filter(|(_, by)| by.length() > 1e-9)
        .collect()
}

fn check_offset(offset: f64) -> Result<()> {
    if offset.is_finite() && offset.abs() <= MAX_OFFSET {
        Ok(())
    } else {
        Err(bad("pull offset must be finite and at most 1000 mm"))
    }
}

fn bounded(point: Vec3) -> bool {
    finite(point) && point.x.abs().max(point.y.abs()).max(point.z.abs()) <= COORDINATE_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::math::det;

    const ON: f64 = 1e-9;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < ON
    }

    /// A probe of a target whose nearest point is `foot`, facing `normal`, with the point `gap`
    /// outside its material (negative: inside).
    fn probe((foot, normal, gap): (Vec3, Vec3, f64)) -> Probe {
        let side = match gap {
            gap if gap.abs() < 1e-12 => Side::On,
            gap if gap > 0.0 => Side::Outside,
            _ => Side::Inside,
        };
        let normal = Some(normal);
        Probe { foot, side, normal }
    }

    /// Lands one walk on a target given as [`probe`] takes it.
    fn walk(
        point: Vec3,
        aim: Aim,
        offset: f64,
        target: impl Fn(Vec3) -> (Vec3, Vec3, f64),
    ) -> Landing {
        let measure = |points: &[Vec3]| points.iter().map(|&p| Some(probe(target(p)))).collect();
        land(&[Start { point, aim }], offset, ON, measure).unwrap()[0]
    }

    fn lands(landing: Landing, at: Vec3) -> bool {
        matches!(landing, Landing::At(point) if close(point, at))
    }

    /// An L-shaped solid: the box -10..10 x -10..10 x -5..5 without the quadrant
    /// x > 0, y > 0. Worked out here from its outline in XY: the nearest of the outline's segments
    /// (the first wins a tie), or of the top and bottom faces.
    fn l(p: Vec3) -> (Vec3, Vec3, f64) {
        const OUTLINE: [[f64; 2]; 6] = [
            [-10.0, -10.0],
            [10.0, -10.0],
            [10.0, 0.0],
            [0.0, 0.0],
            [0.0, 10.0],
            [-10.0, 10.0],
        ];
        let within = p.x.abs() <= 10.0 && p.y.abs() <= 10.0 && !(p.x > 0.0 && p.y > 0.0);
        let cap = v(0.0, 0.0, 1f64.copysign(p.z));
        let up = p.z.abs() - 5.0;
        let top = v(p.x, p.y, 5.0f64.copysign(p.z));
        if within && up > 0.0 {
            return (top, cap, up);
        }
        let mut best = (Vec3::ZERO, Vec3::ZERO, f64::INFINITY);
        for (a, b) in OUTLINE.iter().zip(OUTLINE.iter().cycle().skip(1)) {
            let (a, b) = (v(a[0], a[1], 0.0), v(b[0], b[1], 0.0));
            let (along, off) = (b - a, v(p.x, p.y, 0.0) - a);
            let q = a + along * (off.dot(along) / along.length_squared()).clamp(0.0, 1.0);
            let foot = v(q.x, q.y, p.z.clamp(-5.0, 5.0));
            if p.distance(foot) < best.2 - 1e-12 {
                let normal = v(along.y, -along.x, 0.0) / along.length();
                best = (foot, normal, p.distance(foot));
            }
        }
        match within {
            true if best.2 > -up => (top, cap, up),
            true => (best.0, best.1, -best.2),
            false => best,
        }
    }

    /// Pulls `point` to its nearest point of the L the way the caller does: the foot, the side
    /// next to it, the first guess, the walk.
    fn pull_to_l(point: Vec3, offset: f64) -> Landing {
        let Probe { foot, normal, .. } = probe(l(point));
        let side = side_probe(point, foot, ON).map_or(Side::On, |q| probe(l(q)).side);
        let guess = first_guess(point, foot, side, normal, offset, ON).unwrap();
        walk(guess, Aim::Nearest, offset, l)
    }

    /// Where a walk along `d` starts from its crossing with the L.
    fn start_on_l(crossing: Vec3, d: Vec3, offset: f64) -> Vec3 {
        let [ahead, behind] = line_probes(crossing, d, ON).unwrap();
        let sides = [ahead, behind].map(|p| probe(l(p)).side);
        let start = line_start(crossing, d, sides[0], sides[1], offset, ON).unwrap();
        assert!(close(start, ahead));
        start
    }

    #[test]
    fn without_offset_the_point_lands_on_its_foot() {
        let foot = v(10.0, 2.0, 3.0);
        let guess = first_guess(v(14.0, 2.0, 3.0), foot, Side::Outside, None, 0.0, 1e-6);
        assert_eq!(guess.unwrap(), foot);
        let landed = walk(foot, Aim::Nearest, 0.0, |_| panic!("nothing to measure"));
        assert_eq!(landed, Landing::At(foot));
    }

    #[test]
    fn the_first_guess_keeps_the_side_the_point_lies_on() {
        // A box face at x = 10, outward +X; the point 4 mm outside, then 3 mm inside. Off a convex
        // edge (along Z at x = y = 10): 1 mm along (3, 4, 0) / 5, the rounded edge. On the target:
        // the (unitised) normal.
        let (face, edge, on) = (v(10.0, 2.0, 3.0), v(10.0, 10.0, 5.0), v(0.0, 0.0, 5.0));
        let (x, up) = (Some(Vec3::X), Some(v(0.0, 0.0, 2.0)));
        for (point, foot, side, normal, offset, at) in [
            (
                v(14.0, 2.0, 3.0),
                face,
                Side::Outside,
                x,
                1.0,
                v(11.0, 2.0, 3.0),
            ),
            (
                v(14.0, 2.0, 3.0),
                face,
                Side::Outside,
                x,
                -0.5,
                v(9.5, 2.0, 3.0),
            ),
            (
                v(7.0, 2.0, 3.0),
                face,
                Side::Inside,
                x,
                2.0,
                v(12.0, 2.0, 3.0),
            ),
            (
                v(13.0, 14.0, 5.0),
                edge,
                Side::Outside,
                x,
                1.0,
                v(10.6, 10.8, 5.0),
            ),
            (on, on, Side::On, up, 1.5, v(0.0, 0.0, 6.5)),
            (
                v(0.0, 0.0, 9.0),
                on,
                Side::Outside,
                None,
                1.0,
                v(0.0, 0.0, 6.0),
            ),
        ] {
            let p = first_guess(point, foot, side, normal, offset, 1e-6).unwrap();
            assert!(close(p, at), "{p:?} {at:?}");
        }
        // A point on the target needs a normal for an offset.
        assert!(first_guess(on, on, Side::On, None, 1.0, 1e-6).is_err());
    }

    #[test]
    fn the_side_probe_sits_a_hair_off_the_foot_towards_the_point() {
        let foot = v(1.0, 2.0, 3.0);
        let up = |z: f64| foot + Vec3::Z * z;
        let probe = side_probe(up(10.0), foot, 1e-6).unwrap();
        assert!(close(probe, up(1.6e-5)), "{probe:?}");
        // Nearer than that: the point itself. On the target: none.
        assert_eq!(side_probe(up(1e-5), foot, 1e-6), Some(up(1e-5)));
        assert_eq!(side_probe(up(1e-7), foot, 1e-6), None);
    }

    #[test]
    fn signed_distance_is_negative_inside_and_its_gradient_points_out() {
        let foot = v(10.0, 0.0, 0.0);
        for (point, side, normal, value, gradient) in [
            (
                v(13.0, 4.0, 0.0),
                Side::Outside,
                None,
                5.0,
                v(0.6, 0.8, 0.0),
            ),
            (v(7.0, 0.0, 0.0), Side::Inside, None, -3.0, Vec3::X),
            (foot, Side::On, Some(Vec3::X * 2.0), 0.0, Vec3::X),
        ] {
            let found = signed_distance(point, Probe { foot, side, normal }).unwrap();
            assert!((found.value - value).abs() < 1e-12, "{found:?}");
            assert!(close(found.gradient, gradient), "{found:?}");
        }
        let (side, normal) = (Side::On, None);
        assert_eq!(signed_distance(foot, Probe { foot, side, normal }), None);
    }

    #[test]
    fn at_the_inner_corner_of_an_l_points_land_the_offset_from_both_faces() {
        // Three points, 1 mm offset. By hand: at the inner corner (the edge x = y = 0) the only
        // place in the plane z = 0 that is 1 mm from both inner faces x = 0 and y = 0 (and farther
        // from every other face) is (1, 1, 0).
        let corner = v(1.0, 1.0, 0.0);
        // (-0.3, -0.4, 0) lies inside, 0.5 mm from the corner edge. The first guess goes 1 mm
        // from the edge, out the way it came: (0.6, 0.8, 0), only 0.6 mm from x = 0. The walk
        // goes 0.4 along +X to (1, 0.8, 0), 0.8 from y = 0, then 0.2 along +Y to (1, 1, 0).
        assert!(lands(pull_to_l(v(-0.3, -0.4, 0.0), 1.0), corner));
        // (0.5, 0.3, 0) lies outside, nearest y = 0: first (0.5, 1, 0), 0.5 from x = 0; then
        // (1, 1, 0).
        assert!(lands(pull_to_l(v(0.5, 0.3, 0.0), 1.0), corner));
        // (0, -5, 0) lies inside, 5 mm from the corner edge and from the face y = -10. With its
        // foot at the edge, the first guess (0, 1, 0) lies on the face x = 0; its normal (+X)
        // takes it to (1, 1, 0).
        let below = v(0.0, -5.0, 0.0);
        let guess = first_guess(below, Vec3::ZERO, Side::Inside, None, 1.0, ON).unwrap();
        assert!(close(guess, Vec3::Y));
        assert!(lands(walk(guess, Aim::Nearest, 1.0, l), corner));
        // Into the material: -1 mm under the outer face y = -10 from (2, -7, 0): (2, -9, 0).
        assert!(lands(pull_to_l(v(2.0, -7.0, 0.0), -1.0), v(2.0, -9.0, 0.0)));
        // A point outside far from the corner keeps the plain offset: 1 mm off x = 10.
        assert!(lands(
            pull_to_l(v(14.0, -5.0, 0.0), 1.0),
            v(11.0, -5.0, 0.0)
        ));
    }

    #[test]
    fn a_gap_narrower_than_twice_the_offset_is_missed_not_guessed() {
        // Two slabs, x <= -0.5 and x >= 0.5: a 1 mm gap holds no place 1 mm from both.
        let slabs = |p: Vec3| {
            let side = if p.x < 0.0 { -1.0 } else { 1.0 };
            (v(0.5 * side, p.y, p.z), Vec3::X * -side, 0.5 - p.x.abs())
        };
        let (point, aim, offset) = (v(0.1, 0.0, 0.0), Aim::Nearest, 1.0);
        match walk(point, aim, offset, slabs) {
            Landing::Missed(distance) => assert!(distance < 1.0 - 1e-6, "{distance}"),
            other => panic!("{other:?}"),
        }
        // Unmeasured where the target cannot be measured.
        let blind = land(&[Start { point, aim }], offset, ON, |p| vec![None; p.len()]);
        assert_eq!(blind.unwrap(), vec![Landing::Unmeasured]);
    }

    #[test]
    fn a_line_walk_stops_at_the_first_place_at_the_offset_or_misses() {
        // Along +Y at x = 2 from inside the L: it crosses y = 0 at (2, 0, 0); 1 mm out along the
        // line is (2, 1, 0), 1 mm from y = 0 and 2 mm from x = 0.
        let y = Aim::Line(Vec3::Y);
        let start = start_on_l(v(2.0, 0.0, 0.0), Vec3::Y, 1.0);
        assert!(lands(walk(start, y, 1.0, l), v(2.0, 1.0, 0.0)));
        // Along the diagonal through the inner corner edge: (1, 1, 0), 1 mm from both inner
        // faces (√2 from the edge).
        let d = v(1.0, 1.0, 0.0) / 2f64.sqrt();
        let start = start_on_l(Vec3::ZERO, d, 1.0);
        assert!(lands(walk(start, Aim::Line(d), 1.0, l), v(1.0, 1.0, 0.0)));
        // Along +Y at x = 0.5: past y = 0 the line runs 0.5 mm from the face x = 0 for good, so
        // no place on it is 1 mm off the L.
        match walk(start_on_l(v(0.5, 0.0, 0.0), Vec3::Y, 1.0), y, 1.0, l) {
            Landing::Missed(distance) => {
                assert!((distance - 0.5).abs() < ON, "{distance}");
            }
            other => panic!("{other:?}"),
        }
        // Up through y = -10: a negative offset starts inside and stops 1 mm in, at (2, -9, 0).
        let crossing = v(2.0, -10.0, 0.0);
        let start = start_on_l(crossing, Vec3::Y, -1.0);
        assert!(lands(
            walk(start, Aim::Line(-Vec3::Y), -1.0, l),
            v(2.0, -9.0, 0.0)
        ));
        // A line that only touches the target (both probes outside) has no start.
        let touching = line_start(crossing, Vec3::X, Side::Outside, Side::Outside, 1.0, ON);
        assert_eq!(touching, None);
    }

    #[test]
    fn a_grazing_line_overshoots_into_a_bracket_and_still_lands() {
        // The plane z = 0 seen along a line at 60 degrees to its normal: the distance grows at
        // half the step, so Newton's step lands at once; at 87 degrees safe steps and Newton's
        // reach it too.
        let plane = |p: Vec3| (v(p.x, p.y, 0.0), Vec3::Z, p.z);
        for degrees in [60.0f64, 87.0] {
            let a = degrees.to_radians();
            let d = v(det::sin(a), 0.0, det::cos(a));
            let (start, at) = (Vec3::Z * 1e-6, d * ((2.0 - 1e-6) / d.z) + Vec3::Z * 1e-6);
            let landed = walk(start, Aim::Line(d), 2.0, plane);
            assert!(
                matches!(landed, Landing::At(point) if (point.z - 2.0).abs() < ON && point.distance(at) < 1e-7),
                "{degrees}: {landed:?}"
            );
        }
        // A ball of radius 5 at the origin, the line x = 0, y = 4 along +Z from where it crosses
        // the ball (z = 3). Newton's first step (slope 0.6) goes to z = 3 + 1 / 0.6, where the
        // distance is sqrt(16 + 4.667^2) - 5 = 1.147: past 1 mm, so the place is bracketed and
        // found at sqrt(16 + z^2) = 6, z = sqrt(20).
        let ball = |p: Vec3| (p * (5.0 / p.length()), p / p.length(), p.length() - 5.0);
        let landed = walk(v(0.0, 4.0, 3.0 + 1e-6), Aim::Line(Vec3::Z), 1.0, ball);
        assert!(lands(landed, v(0.0, 4.0, 20f64.sqrt())), "{landed:?}");
    }

    /// The steps of a line that grazes: one more in a row takes twice as many times what is
    /// missing, but only towards a place a walk can come to. The farthest two points of the
    /// coordinate budget are 2 * 1.75 * 100 000 = 350 000 mm apart. At a slope of 1e-6 a place
    /// 0.34 mm of distance away lies 340 000 mm on (the third step in a row takes 4 * 0.34 mm),
    /// one 0.36 mm away 360 000 mm on: no place, so the step is the safe one and the row ends.
    #[test]
    fn a_grazing_step_grows_only_towards_a_place_within_the_budget() {
        let next = |grazed: u32, miss: f64, slope: f64| {
            let walk = Walk::March {
                origin: Vec3::ZERO,
                direction: Vec3::X,
                t: 0.0,
                grazed,
            };
            match step(walk, miss, Vec3::new(slope, 0.0, 0.0)) {
                Walk::Bracket { hi, grazed, .. } => (hi, grazed),
                _ => panic!("a march's step is a bracket"),
            }
        };
        assert_eq!(next(2, 0.34, 1e-6), (1.36, 3));
        assert_eq!(next(2, 0.36, 1e-6), (0.36, 0));
        // Where the distance falls along the line the step goes back, and grows as well.
        assert_eq!(next(1, 0.25, -1e-3), (-0.5, 2));
        // A line along the target, whose slope is none: the safe step, whatever is missing.
        assert_eq!(next(5, 1e-3, 0.0), (1e-3, 0));
        // At 0.05 and steeper it is Newton's step: 0.5 mm missing at a slope of 0.25 is 2 mm on.
        assert_eq!(next(3, 0.5, 0.25), (2.0, 0));
    }

    /// The plane z = 0 along lines that rise 0.04 and 0.001 a millimetre (87.7 and 89.94 degrees
    /// to its normal), from 1e-6 above it: 1 mm off the plane is (1 - 1e-6) / rise along the
    /// line, 25 mm and 1000 mm. In steps of what is missing alone the first came 0.92 mm off
    /// after its 64 measurements and was reported as having no place at the offset.
    #[test]
    fn a_line_that_grazes_lands_far_along_it() {
        let plane = |p: Vec3| (v(p.x, p.y, 0.0), Vec3::Z, p.z);
        for rise in [0.04_f64, 0.001] {
            let d = v((1.0 - rise * rise).sqrt(), 0.0, rise);
            let (start, at) = (Vec3::Z * 1e-6, d * ((1.0 - 1e-6) / rise) + Vec3::Z * 1e-6);
            let landed = walk(start, Aim::Line(d), 1.0, plane);
            // (within the landing's tolerance of the offset, so within that over the rise of
            // the place along the line)
            assert!(
                matches!(landed, Landing::At(point) if (point.z - 1.0).abs() <= ON && point.y == 0.0 && point.distance(at) <= 1.01 * ON / rise),
                "{rise}: {landed:?} {at:?}"
            );
        }
    }

    /// From z = 0.25 to z = 3 a point passes a wall at z = 1. A wall at either end, past the end
    /// or none is not passed.
    #[test]
    fn a_way_crosses_what_lies_between_its_ends() {
        let (from, to) = (v(0.0, 0.0, 0.25), v(0.0, 0.0, 3.0));
        assert_eq!(way_between(from, to), Some(v(0.0, 0.0, 2.75)));
        assert_eq!(way_between(from, from), None);
        assert_eq!(way_between(from, v(f64::NAN, 0.0, 0.0)), None);
        let on = 1e-6;
        assert!(crosses_target(from, to, &[v(0.0, 0.0, 1.0)], on));
        assert!(crosses_target(
            from,
            to,
            &[v(0.0, 0.0, 5.0), v(0.0, 0.0, 2.9)],
            on
        ));
        assert!(!crosses_target(from, to, &[], on));
        assert!(!crosses_target(from, to, &[v(0.0, 0.0, 5.0)], on));
        assert!(!crosses_target(from, to, &[from], on));
        assert!(!crosses_target(from, to, &[to], on));
        assert!(!crosses_target(from, to, &[v(0.0, 0.0, 3.0 - 5e-7)], on));
        assert!(!crosses_target(from, to, &[v(0.0, 0.0, 0.25 + 5e-7)], on));
    }

    #[test]
    fn behind_a_sheet_a_point_keeps_its_own_side() {
        // The open sheet z = 0, |x|, |y| <= 10, facing +Z. Off it is outside, either side.
        let sheet = |p: Vec3| {
            let foot = v(p.x.clamp(-10.0, 10.0), p.y.clamp(-10.0, 10.0), 0.0);
            (foot, Vec3::Z, p.distance(foot))
        };
        // Below the sheet, 1 mm off it: stays below (as a solid's inside it would jump through).
        let (point, foot, at) = (v(1.0, 2.0, -3.0), v(1.0, 2.0, 0.0), v(1.0, 2.0, -1.0));
        let z = Some(Vec3::Z);
        let guess = first_guess(point, foot, Side::Outside, z, 1.0, ON).unwrap();
        assert!(lands(walk(guess, Aim::Nearest, 1.0, sheet), at));
        // Along a line from below: the walk starts on the point's side.
        let start = sheet_line_start(point, foot, Vec3::Z, z, ON).unwrap();
        assert!(start.z < 0.0);
        assert!(lands(walk(start, Aim::Line(Vec3::Z), 1.0, sheet), at));
        // A point on the sheet goes the way the sheet faces.
        let start = sheet_line_start(foot, foot, -Vec3::Z, z, ON).unwrap();
        assert!(start.z > 0.0);
        assert_eq!(sheet_line_start(foot, foot, Vec3::Z, None, ON), None);
    }

    #[test]
    fn raises_move_along_the_gradient_or_the_line() {
        // A line at 60 degrees to the gradient moves 2 mm per mm of offset, with its sense towards
        // the gradient; a grazing one at most 1 / 0.05 = 20 mm per mm.
        let d = v(3f64.sqrt() / 2.0, 0.0, 0.5);
        for (aim, gradient, way) in [
            (Aim::Nearest, Vec3::Z * 3.0, Vec3::Z),
            (Aim::Line(d), Vec3::Z, d * 2.0),
            (Aim::Line(-d), Vec3::Z, d * 2.0),
            (Aim::Line(Vec3::X), Vec3::Z, Vec3::X * 20.0),
        ] {
            let found = raise_direction(aim, gradient).unwrap();
            assert!(close(found, way), "{aim:?}: {found:?}");
        }
        assert_eq!(raise_direction(Aim::Nearest, Vec3::ZERO), None);
    }

    #[test]
    fn a_point_as_near_to_two_faces_goes_away_from_both() {
        // The faces x = 0 and z = 0, outside in front of them: an inner corner seen from outside,
        // a box's corner seen from inside. The way out is square to the edge, 1 mm of it along a
        // slanted line takes sqrt 2; deeper in is the other way. Off the middle one face counts.
        let half = 0.5f64.sqrt();
        let both = v(half, 0.0, half);
        for (point, aim, offset, way) in [
            (v(1.0, 5.0, 1.0), Aim::Nearest, 1.0, both),
            (v(-1.0, 5.0, -1.0), Aim::Nearest, -1.0, -both),
            (v(1.0, 5.0, 1.0), Aim::Line(Vec3::X), 1.0, Vec3::X / half),
            (v(1.0, 5.0, 3.0), Aim::Nearest, 1.0, Vec3::X),
        ] {
            let nearest = |p: &Vec3| {
                let (foot, depth) = if p.x.abs() <= p.z.abs() {
                    (v(0.0, p.y, p.z), p.x)
                } else {
                    (v(p.x, p.y, 0.0), p.z)
                };
                let side = if depth < 0.0 {
                    Side::Inside
                } else {
                    Side::Outside
                };
                Some(Probe {
                    foot,
                    side,
                    normal: None,
                })
            };
            let start = [Start { point, aim }];
            let measure = |points: &[Vec3]| points.iter().map(nearest).collect();
            let ways = raise_ways(&start, offset, measure).unwrap();
            assert!(close(ways[0].unwrap(), way), "{start:?}: {ways:?}");
            let blind = raise_ways(&start, offset, |_| vec![None]).unwrap();
            assert_eq!(blind, [None]);
            assert!(raise_ways(&start, offset, |_| Vec::new()).is_err());
        }
    }

    #[test]
    fn refuses_what_leaves_the_budget() {
        let guess = |point, foot, side, normal, offset, on| {
            first_guess(point, foot, side, Some(normal), offset, on).is_ok()
        };
        let landed = |aim, offset, tolerance| {
            let point = Vec3::Z;
            let measure = |points: &[Vec3]| points.iter().map(|&p| Some(probe(l(p)))).collect();
            land(&[Start { point, aim }], offset, tolerance, measure).is_ok()
        };
        for offset in [f64::NAN, 1000.5, -1000.5] {
            assert!(!guess(
                Vec3::Z,
                Vec3::ZERO,
                Side::Outside,
                Vec3::Z,
                offset,
                1e-6
            ));
            assert!(!landed(Aim::Nearest, offset, ON), "{offset}");
        }
        assert!(!guess(
            Vec3::Z,
            Vec3::ZERO,
            Side::Outside,
            Vec3::Z,
            1.0,
            -1.0
        ));
        let far = Vec3::X * 1e6;
        assert!(!guess(far, Vec3::ZERO, Side::Outside, Vec3::Z, 1.0, 1e-6));
        let edge = Vec3::X * 99_999.5;
        assert!(!guess(edge, edge, Side::On, Vec3::X, 1.0, 1e-6));
        // The budget is per coordinate, as the cage's: (90000, 90000, 0) is inside it.
        let diagonal = v(90_000.0, 90_000.0, 0.0);
        assert!(guess(diagonal, diagonal, Side::On, Vec3::Z, 1.0, 1e-6));
        assert!(!landed(Aim::Nearest, 1.0, 0.0));
        assert!(!landed(Aim::Line(Vec3::ZERO), 1.0, ON));
        let (point, aim) = (Vec3::Z, Aim::Nearest);
        assert!(land(&[Start { point, aim }], 1.0, ON, |_| Vec::new()).is_err());
    }

    #[test]
    fn raised_points_go_along_their_ways_and_the_largest_move_is_told() {
        let landed = [Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.0, 0.0)];
        let ways = [Vec3::new(0.0, 0.0, 1.0), Vec3::new(3.0, 4.0, 0.0)];
        let higher = raised(&landed, &ways, &[0.5, 2.0]);
        assert_eq!(
            higher,
            vec![Vec3::new(1.0, 2.0, 3.5), Vec3::new(6.0, 8.0, 0.0)]
        );
        // 0.5 and a 6-8-10 triangle.
        assert_eq!(largest_move(&landed, &higher), 10.0);
        assert_eq!(largest_move(&landed, &landed), 0.0);
        assert_eq!(largest_move(&[], &[]), 0.0);
        // A raise without a way moves nothing.
        assert_eq!(raised(&landed, &ways[..1], &[1.0, 1.0]).len(), 1);
    }

    #[test]
    fn a_lever_moves_controls_as_told_or_through_the_inverse() {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        // Control points: point 4 goes 1 up and its mirror partner 7 with it.
        let rest = [(4, at(1.0, 0.0, 0.0)), (7, at(-1.0, 0.0, 0.0))];
        let moved = [(4, at(1.0, 0.0, 1.0)), (7, at(-1.0, 0.0, 1.0))];
        assert_eq!(
            lever(&rest, &moved, None),
            vec![(4, at(0.0, 0.0, 1.0)), (7, at(0.0, 0.0, 1.0))]
        );
        // One that does not move, and one `rest` does not know, are left out.
        let still = [
            (4, at(1.0, 0.0, 1.0)),
            (7, at(-1.0, 0.0, 0.0)),
            (9, at(5.0, 5.0, 5.0)),
        ];
        assert_eq!(lever(&rest, &still, None), vec![(4, at(0.0, 0.0, 1.0))]);
        // Surface points 4 and 7 placed by one edit: control 4 takes 2 of point 4's move and
        // -0.5 of point 7's, control 7 takes 0.25 and 1.
        let points = [4, 7];
        let shares = [vec![2.0, -0.5], vec![0.25, 1.0]];
        let by = lever(&rest, &moved, Some((&points, &shares)));
        // 2 - 0.5 = 1.5 and 0.25 + 1 = 1.25, both up.
        assert_eq!(by, vec![(4, at(0.0, 0.0, 1.5)), (7, at(0.0, 0.0, 1.25))]);
        // A point the edit did not place moves no control.
        assert!(lever(
            &[(3, at(0.0, 0.0, 0.0))],
            &[(3, at(0.0, 0.0, 1.0))],
            Some((&points, &shares))
        )
        .is_empty());
    }

    #[test]
    fn point_normals_weigh_faces_by_area_and_follow_the_winding() {
        // Two quads folded along x = 0: a 2 x 1 face in the XY plane (normal +Z) and a 1 x 1
        // face standing up in the YZ plane (normal +X), counter-clockwise seen from outside.
        let points = vec![
            v(-2.0, 0.0, 0.0),
            v(0.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(-2.0, 1.0, 0.0),
            v(0.0, 0.0, -1.0),
            v(0.0, 1.0, -1.0),
            v(9.0, 9.0, 9.0),
        ];
        let faces = vec![vec![0, 1, 2, 3], vec![1, 4, 5, 2]];
        let normals = point_normals(&points, &faces).unwrap();
        assert!(close(normals[0].unwrap(), Vec3::Z));
        assert!(close(normals[4].unwrap(), Vec3::X));
        // On the fold, area 2 against area 1: (1, 0, 2) / sqrt(5).
        let shared = v(1.0, 0.0, 2.0) / 5f64.sqrt();
        assert!(close(normals[1].unwrap(), shared), "{:?}", normals[1]);
        assert!(close(normals[2].unwrap(), shared));
        assert_eq!(normals[6], None);
        let reversed = vec![vec![3, 2, 1, 0]];
        assert!(close(
            point_normals(&points, &reversed).unwrap()[0].unwrap(),
            -Vec3::Z
        ));
        assert!(point_normals(&points, &[vec![0, 1]]).is_err());
        assert!(point_normals(&points, &[vec![0, 1, 99]]).is_err());
        let mut bad_points = points.clone();
        bad_points[0].x = f64::NAN;
        assert!(point_normals(&bad_points, &faces).is_err());
    }
}
