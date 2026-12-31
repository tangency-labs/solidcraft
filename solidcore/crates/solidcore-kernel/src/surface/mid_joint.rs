//! Where two mid-planes meet, and moving a mid-sheet's boundary edge onto that line: the
//! geometry of a joint between two mid-surfaces. A mid-sheet is the part of a wall's halfway
//! plane that its two faces share; where it meets another wall's sheet, its boundary edge there
//! stands where the wall's faces end, not on the line the two halfway planes meet in. Moving
//! the edge onto that line, and meeting the edges beside it again, extends the sheet at an inside
//! corner (an L bracket) and trims it where it runs past the other wall (a T junction). The same
//! move ends a sheet on the plane of a face that closes its wall at a slant (a bevelled top, a
//! cut end): a side's target is a line, whatever the angle the walls meet at. Which sides lie
//! along a wall's edge seen on the halfway plane is [`sides_along`]; which already lie on a
//! line is [`sides_on_line`]; what a move did, or why it was not made, is [`EdgeMove`]. Two sides
//! moved onto one line leave a slit in the outline: [`without_slits`] is the outline without it.
//! Where a slot parts the wall's foot, the slit between the plate's end and the slot leads in to
//! the slot's own ring: [`whole_outline`] closes that too, and the slot is a hole.
//! Three sheets that end on one line in several pieces (the plate either side of a wall over a
//! slot, and the wall) are to be sewn in one order all along it: [`sewn_first`].
//! Where only parts of a side meet other walls (a wall that runs past the plate it stands on, one
//! that ends on a lower one), [`step_side`] moves those parts and steps the outline between.
//! An outline may have curved sides among its straight ones ([`CurvedSide`]: a wall's rounded
//! corner). They stay where they are, and the straight sides are moved, checked and read beside
//! the curves themselves, not their chords ([`move_side_onto_line`], [`step_side_beside`],
//! [`without_slits_beside`], [`whole_outline_beside`], [`joint_lines`]).
//!
//! Where a flat wall meets a round one the joint is curved: the halfway plane meets the halfway
//! cylinder in a circle (the plane square to the axis: a tube standing on a plate, a ring round a
//! tube), an ellipse (across it at a slant), or lines (along it: a rib on a tube)
//! ([`plane_meets_cylinder`]). A bore through a flat wall crosses its halfway plane in the same
//! curve, the exact edge of the hole the sheet carries. An ellipse is read in a sheet's frame as
//! four exact rational quadratic quarters ([`ellipse_in_frame`]); a round sheet's end is carried
//! along the axis to the joint ([`along_axis_to_plane`], [`onto_cylinder`]). A flat sheet ends
//! on such a circle through exact regions about it ([`circle_joint_bands`]), and reaches all the
//! way round the wall only when it covers the whole band beside it ([`band_coverage`]).
//!
//! A sheet is a polygon of straight edges in one plane, as a list of 3D corners in order.
//! Planes and lines meet within the kernel's angular tolerance ([`Tolerances::ang_tol_rad`]) and
//! lines that are meant to cross in a plane must come within its zone tolerance of one another
//! ([`Tolerances::zone_tol_3d`]).
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.
//!
//! [`Tolerances::ang_tol_rad`]: crate::kernel::Tolerances::ang_tol_rad
//! [`Tolerances::zone_tol_3d`]: crate::kernel::Tolerances::zone_tol_3d

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Point2;
use crate::nurbs::math::gamma;
use crate::prism::profile::{halves, point_of, Area, Loop2, Region2, Seg2, H2};
use crate::surface::face_pair::OutwardPlane;
use crate::surface::face_pair_cylinder::CylinderFace;
use crate::surface::mid_sheet::{in_frame, onto_plane, Frame, MAX_POINTS};
use std::collections::VecDeque;
use std::f64::consts::TAU;

const MEET: &str = "surface::mid_joint::planes_meeting";
/// [`move_edge_onto_line`]'s name in its refusals.
pub const MOVE: &str = "surface::mid_joint::move_edge_onto_line";
/// [`sides_along`]'s (and [`sides_on_line`]'s) name in its refusals.
pub const SIDES: &str = "surface::mid_joint::sides_along";

/// [`step_side`]'s name in its refusals.
pub const STEP: &str = "surface::mid_joint::step_side";

/// [`without_slits`]'s name in its refusals.
pub const SLITS: &str = "surface::mid_joint::without_slits";

/// [`whole_outline`]'s name in its refusals.
pub const WHOLE: &str = "surface::mid_joint::whole_outline";

/// [`sewn_first`]'s name in its refusals.
pub const FIRST: &str = "surface::mid_joint::sewn_first";

/// Why a line beside a polygon's plane is refused.
const OUTSIDE: &str = "the line is not in the polygon's plane";

/// The most corners a polygon may have.
pub const MAX_CORNERS: usize = 100_000;

/// A line: a point on it and its unit direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line3 {
    /// A point on the line.
    pub point: Point3,
    /// The line's unit direction.
    pub direction: Vec3,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// A side of a sheet's outline that runs along a curve to the next corner, not straight to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvedSide {
    /// The side, by its first corner's index.
    pub side: usize,
    /// The curve from that corner to the next, in `frame`'s coordinates.
    pub curve: Seg2,
    /// The sheet's plane frame.
    pub frame: Frame,
}

/// Whether side `side` is one of `curves`.
fn is_curved(curves: &[CurvedSide], side: usize) -> bool {
    curves.iter().any(|c| c.side == side)
}

/// Twice the area between `curved` and its chord, along the normal it turns left about: what the
/// curve adds to an outline read by its corners. Nothing for a malformed curve.
fn bulge(curved: &CurvedSide) -> Vec3 {
    let CurvedSide { curve, frame, .. } = curved;
    let between = Loop2 {
        segs: vec![
            *curve,
            Seg2::Line {
                a: curve.end(),
                b: curve.start(),
            },
        ],
    };
    let area = between.signed_area().map_or(0.0, |area| area.value);
    frame.x.cross(frame.y) * (2.0 * area)
}

/// Where a point lies beside a line, by its signed distance from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Band {
    /// Further than the tolerance to the positive side.
    Above,
    /// Within the tolerance of the line.
    On,
    /// Further than the tolerance to the negative side.
    Below,
}

/// A stretch of a curve in one [`Band`] beside a line: where along the line it starts and ends.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stretch {
    band: Band,
    from: f64,
    to: f64,
}

/// The most pieces [`stretches`] takes a curve apart into, and how often it halves one.
const MAX_STRETCHES: usize = 65_536;
const MAX_HALVINGS: u32 = 64;

/// The stretches of `curved`, in the order it runs, beside the line through `origin` along the
/// unit `along`, read by the signed distance `across` it against `zone`. A piece of the curve lies
/// in its control points' hull, so one whose control points are all in one band is in it whole;
/// any other is halved, until it is no longer than `zone` either way, where its two ends are read.
/// Only the pieces at a place where the curve passes from one band to the next go on halving.
/// `None` for a malformed curve, or one that takes more than [`MAX_STRETCHES`] pieces.
fn stretches(
    curved: &CurvedSide,
    origin: Point3,
    along: Vec3,
    across: Vec3,
    zone: f64,
) -> Option<Vec<Stretch>> {
    let frame = curved.frame;
    let mut todo: Vec<(Vec<H2>, u32)> = Vec::new();
    for span in curved.curve.spans()?.iter().rev() {
        let mut seen: Vec<H2> = Vec::new();
        for q in span {
            let [_, _, weight] = *q;
            if !(weight > 0.0 && weight.is_finite()) {
                return None;
            }
            let p = point_of(*q);
            let r = frame.origin + (frame.x * p.x) + (frame.y * p.y) - origin;
            let (s, h) = (r.dot(along), r.dot(across));
            if !(s.is_finite() && h.is_finite()) {
                return None;
            }
            seen.push([s * weight, h * weight, weight]);
        }
        todo.push((seen, 0));
    }
    let band = |h: f64| {
        if h > zone {
            Band::Above
        } else if h < -zone {
            Band::Below
        } else {
            Band::On
        }
    };
    let mut out = Vec::new();
    let mut pieces = 0usize;
    while let Some((span, depth)) = todo.pop() {
        pieces += 1;
        if pieces > MAX_STRETCHES {
            return None;
        }
        let at: Vec<Point2> = span.iter().map(|q| point_of(*q)).collect();
        let (first, last) = (*at.first()?, *at.last()?);
        let reach = |of: fn(&Point2) -> f64| {
            at.iter()
                .map(of)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                    (lo.min(t), hi.max(t))
                })
        };
        let ((left, right), (low, high)) = (reach(|p| p.x), reach(|p| p.y));
        if band(low) == band(high) {
            out.push(Stretch {
                band: band(low),
                from: first.x,
                to: last.x,
            });
        } else if (right - left).max(high - low) > zone && depth < MAX_HALVINGS {
            let (before, after) = halves(&span);
            todo.push((after, depth + 1));
            todo.push((before, depth + 1));
        } else {
            for end in [first, last] {
                out.push(Stretch {
                    band: band(end.y),
                    from: end.x,
                    to: end.x,
                });
            }
        }
    }
    Some(out)
}

/// Whether `curved` crosses the straight side from `a` to `b` in the plane of unit normal
/// `normal`: it passes from more than `zone` one side of the side's line to more than `zone` the
/// other, at a place more than `zone` inside the side's two ends. Touching it, or meeting it at an
/// end (the side beside it), crosses nothing. A curve that cannot be followed ([`stretches`]) is
/// taken to cross: nothing shows that it does not.
fn curve_crosses(curved: &CurvedSide, (a, b): (Point3, Point3), normal: Vec3, zone: f64) -> bool {
    let Some((length, along)) = (b - a).length_and_unit() else {
        return false;
    };
    if length <= zone {
        return false;
    }
    let Some(run) = stretches(curved, a, along, normal.cross(along), zone) else {
        return true;
    };
    // The side of the line the curve was last clearly on, and where it left it.
    let mut last: Option<(Band, f64)> = None;
    for s in run.iter().filter(|s| s.band != Band::On) {
        if let Some((band, left)) = last {
            if band != s.band && left.max(s.from) > zone && left.min(s.from) < length - zone {
                return true;
            }
        }
        last = Some((s.band, s.to));
    }
    false
}

/// The line two planes meet in, or `None` when they are parallel within the angular tolerance
/// (whether they face the same way or opposite ways), or so near parallel that no point of the
/// line can be placed within the zone tolerance of both at this precision.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or normal that is not finite, or a normal of zero
/// length.
pub fn planes_meeting(
    kernel: &Kernel,
    a: &OutwardPlane,
    b: &OutwardPlane,
) -> Result<Option<Line3>> {
    if !(finite(a.point) && finite(b.point) && finite(a.outward) && finite(b.outward)) {
        return Err(SolidError::InvalidInput {
            operation: MEET,
            reason: "a plane's point and normal must be finite",
        });
    }
    let (ua, ub) = (a.outward.unitize()?, b.outward.unitize()?);
    let along = ua.cross(ub);
    let sine_squared = along.length_squared();
    let tol = det::sin(kernel.tolerances.ang_tol_rad());
    // Parallel within the angular tolerance, or to working precision (no direction to unitize).
    if sine_squared <= tol * tol || sine_squared < crate::math::EFF_ZERO_SQ {
        return Ok(None);
    }
    // The point of both planes nearest the origin: with n = ua × ub and d the planes' offsets,
    // p = (da (ub × n) + db (n × ua)) / |n|^2, for p . ua = da (ua . (ub × n) = n . n), p . ub = db
    // and p . n = 0. It is built from n alone, not from 1 - (ua . ub)^2, which loses its digits
    // to cancellation as the planes near parallel.
    let (da, db) = (a.point.dot(ua), b.point.dot(ub));
    let point = ((ub.cross(along) * da) + (along.cross(ua) * db)) * (1.0 / sine_squared);
    // Planes so near parallel (under a tiny angular tolerance) that rounding moves the point off
    // either plane by more than the zone tolerance meet in no line this precision can place; nor
    // do planes whose point overflows (a NaN residual fails the test).
    let zone = kernel.tolerances.zone_tol_3d;
    if !(point.distance_along(a.point, ua).abs() <= zone
        && point.distance_along(b.point, ub).abs() <= zone)
    {
        return Ok(None);
    }
    Ok(Some(Line3 {
        point,
        direction: along.unitize()?,
    }))
}

/// Where two lines in one plane cross, or `None` when they are parallel within the angular
/// tolerance.
fn crossing(
    kernel: &Kernel,
    (p, d): (Point3, Vec3),
    (q, e): (Point3, Vec3),
) -> Result<Option<Point3>> {
    let n = d.cross(e);
    let n2 = n.length_squared();
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    if n2 <= sine * sine {
        return Ok(None);
    }
    let r = q - p;
    let (t, s) = (r.cross(e).dot(n) / n2, r.cross(d).dot(n) / n2);
    let (on_first, on_second) = (p + (d * t), q + (e * s));
    // Lines meant to cross in a plane do; skew ones are not this polygon's plane. Nor is a
    // crossing whose numbers overflow (a NaN length fails the test).
    if (on_first - on_second).length() <= kernel.tolerances.zone_tol_3d {
        return Ok(Some(on_first));
    }
    Err(SolidError::InvalidInput {
        operation: MOVE,
        reason: OUTSIDE,
    })
}

/// Refuses, for `operation`, a polygon of fewer than three or more than [`MAX_CORNERS`]
/// corners: the count alone, so that a caller can check it before copying the corners.
///
/// # Errors
/// [`SolidError::InvalidInput`] for such a count.
pub fn corner_count(operation: &'static str, n: usize) -> Result<()> {
    if (3..=MAX_CORNERS).contains(&n) {
        Ok(())
    } else {
        Err(SolidError::InvalidInput {
            operation,
            reason: "a polygon has three or more corners, and not too many",
        })
    }
}

/// The index after `i` among `n`, going round.
fn next(i: usize, n: usize) -> usize {
    if i + 1 >= n {
        0
    } else {
        i + 1
    }
}

/// The index before `i` among `n`, going round.
fn before(i: usize, n: usize) -> usize {
    if i == 0 {
        n.saturating_sub(1)
    } else {
        i - 1
    }
}

/// What a polygon's side is looked for along ([`sides_along`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Along {
    /// A segment between two points: a side lies along it when it lies on its line and within
    /// its ends.
    Segment([Point3; 2]),
    /// A whole line: a side lies along it when it lies on it, anywhere.
    Line(Line3),
}

/// The sides of `polygon` (each by its first corner's index, in order) that lie along `along`:
/// both its ends within `slack` of the line, the side parallel to it within the angular
/// tolerance, and for a [`Along::Segment`] both ends within the segment's ends, `slack` past
/// them allowed. A side or segment no longer than `slack` has no direction to compare and lies
/// along nothing (a wall's edge square to the halfway plane is seen there as a point).
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or more than [`MAX_CORNERS`] corners, a
/// corner, point or direction that is not finite, a line's direction of zero length, or a
/// `slack` that is negative or not finite.
pub fn sides_along(
    kernel: &Kernel,
    polygon: &[Point3],
    along: &Along,
    slack: f64,
) -> Result<Vec<usize>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: SIDES,
        reason,
    };
    let n = polygon.len();
    corner_count(SIDES, n)?;
    if !polygon.iter().all(|p| finite(*p)) {
        return Err(bad("corners must be finite"));
    }
    if !(slack.is_finite() && slack >= 0.0) {
        return Err(bad("the slack is a finite length, zero or more"));
    }
    // The line, its unit direction, and the stretch of it a side must lie within (unbounded for
    // a whole line).
    let (origin, unit, extent) = match along {
        Along::Segment([s0, s1]) => {
            if !(finite(*s0) && finite(*s1)) {
                return Err(bad("the segment's ends must be finite"));
            }
            // Ends so far apart that their difference overflows: the segment's extent cannot be
            // read, which is no answer either way.
            let d = *s1 - *s0;
            if !finite(d) {
                return Err(bad("the segment's ends are too far apart to measure"));
            }
            // A segment longer than the slack: one no longer is an edge seen (nearly) end on, and
            // a side within the slack of it could as well be a side across the wall from it.
            match d.length_and_unit() {
                Some((length, unit)) if length > slack => (*s0, unit, Some(length)),
                _ => return Ok(Vec::new()),
            }
        }
        Along::Line(line) => {
            if !(finite(line.point) && finite(line.direction)) {
                return Err(bad("the line must be finite"));
            }
            let unit = line
                .direction
                .length_and_unit()
                .map(|(_, unit)| unit)
                .ok_or_else(|| bad("the line's direction has zero length"))?;
            (line.point, unit, None)
        }
    };
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    // A point on the line within `slack` (and, on a segment, within its ends with `slack`).
    let on = |p: Point3| {
        let r = p - origin;
        let t = r.dot(unit);
        (r - (unit * t)).length() <= slack
            && extent.is_none_or(|length| t >= -slack && t <= length + slack)
    };
    let mut out = Vec::new();
    for k in 0..n {
        let (Some(a), Some(b)) = (polygon.get(k).copied(), polygon.get(next(k, n)).copied()) else {
            continue;
        };
        let Some((length, side)) = (b - a).length_and_unit() else {
            continue;
        };
        if length > slack && side.cross(unit).length() <= sine && on(a) && on(b) {
            out.push(k);
        }
    }
    Ok(out)
}

/// The sides of `polygon` (each by its first corner's index, in order) that already lie on
/// `line`: [`sides_along`] the whole line within the zone tolerance, the kernel's own
/// "coincident". A side moved onto a line lies on it to rounding; one within the zone of it needs
/// no move, and keeps its corners as they are, to the last bit (a move would only round them
/// again).
///
/// # Errors
/// As [`sides_along`]: fewer than three or more than [`MAX_CORNERS`] corners, a corner or line
/// that is not finite, or a line's direction of zero length.
pub fn sides_on_line(kernel: &Kernel, polygon: &[Point3], line: &Line3) -> Result<Vec<usize>> {
    sides_along(
        kernel,
        polygon,
        &Along::Line(*line),
        kernel.tolerances.zone_tol_3d,
    )
}

/// What [`move_edge_onto_line`] did with a side.
#[derive(Debug, Clone, PartialEq)]
pub enum EdgeMove {
    /// The side moved onto the line: the polygon's corners after it, as many as before.
    Moved(Vec<Point3>),
    /// The side is not parallel to the line within the angular tolerance, or a side beside it
    /// is (it does not cross the line): it cannot be moved there.
    NotParallel,
    /// Moving the side onto the line would turn a side round, folding the polygon over itself:
    /// the side beside it (its corner slid past that side's far corner), or the side itself (the
    /// sides beside it cross before the line). Not moved. `side` is the side that would turn (its
    /// first corner's index).
    Folds {
        /// The side that would turn round.
        side: usize,
    },
    /// A side beside it has no length (an earlier move closed it up), so where the side's
    /// corner would slide along it is not known: not moved. `side` is that side.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
    /// Moved, the side or one beside it would cross side `side`, one not beside it (the line
    /// runs through a notch in the outline): the outline would cross itself. Not moved.
    Crosses {
        /// The side that would be crossed.
        side: usize,
    },
    /// Side `side`, the one moved or one beside it, is curved ([`CurvedSide`]): it is no straight
    /// side to move, or its corner has no straight side to slide along. Not moved.
    Curved {
        /// The curved side.
        side: usize,
    },
}

/// Moves edge `edge` of `polygon` (from corner `edge` to the corner after it) onto `line`, and
/// meets the edges beside it again there: the two corners of the edge slide along their
/// neighbouring edges to the line. The sheet grows where the line lies outside the polygon and
/// shrinks where it lies inside; a side already on the line is moved too, its corners met again
/// there ([`sides_on_line`] says whether it needs to be). One that cannot be moved there says why
/// ([`EdgeMove`]). A side beside it that shrinks to nothing (a wall no taller than the plate it
/// stands in) is no fold.
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or more than [`MAX_CORNERS`] corners, a
/// corner or line that is not finite, an edge index past the corners, a line's direction of zero
/// length, or a line that is not in the polygon's plane (it does not meet a neighbouring edge
/// within the zone tolerance). [`SolidError::Cancelled`] when the kernel's cancel token is set
/// before or while the moved outline is searched for sides that cross.
pub fn move_edge_onto_line(
    kernel: &Kernel,
    polygon: &[Point3],
    edge: usize,
    line: &Line3,
) -> Result<EdgeMove> {
    move_side_onto_line(kernel, polygon, &[], edge, line)
}

/// [`move_edge_onto_line`] for an outline some of whose sides are curved: `polygon` holds its
/// corners, and each of `curves` the curve that runs from one to the next in place of a straight
/// side. Only a straight side between two straight ones is moved ([`EdgeMove::Curved`]), so every
/// curve stays as it is, and the moved sides are held against the curves themselves: one that
/// passes between a curve and its chord crosses nothing.
///
/// # Errors
/// As [`move_edge_onto_line`], and for a curved side past the corners.
pub fn move_side_onto_line(
    kernel: &Kernel,
    polygon: &[Point3],
    curves: &[CurvedSide],
    edge: usize,
    line: &Line3,
) -> Result<EdgeMove> {
    let bad = |reason| SolidError::InvalidInput {
        operation: MOVE,
        reason,
    };
    let n = polygon.len();
    corner_count(MOVE, n)?;
    if !polygon.iter().all(|p| finite(*p)) || !finite(line.point) || !finite(line.direction) {
        return Err(bad("corners and the line must be finite"));
    }
    // Before `next(edge, n)`, whose `edge + 1` would overflow at `usize::MAX`.
    if edge >= n {
        return Err(bad("an edge past the corners"));
    }
    if curves.iter().any(|c| c.side >= n) {
        return Err(bad("a curved side past the corners"));
    }
    for side in [edge, before(edge, n), next(edge, n)] {
        if is_curved(curves, side) {
            return Ok(EdgeMove::Curved { side });
        }
    }
    let corner = |i: usize| {
        polygon
            .get(i)
            .copied()
            .ok_or_else(|| bad("an edge past the corners"))
    };
    let (k, k1) = (edge, next(edge, n));
    let (a, b) = (corner(k)?, corner(k1)?);
    let along = line.direction.unitize()?;
    let zone = kernel.tolerances.zone_tol_3d;
    // A side with no length (within the zone), or one beside it (an earlier move closed it up):
    // no direction to compare, or for a corner to slide along.
    if (b - a).length() <= zone {
        return Ok(EdgeMove::Collapsed { side: k });
    }
    // The unit direction of a vector known not to be zero (a side longer than the zone, a cross
    // of lines that crossed), at any length. [`Vec3::unitize`] first, as before #24285: its
    // bits are the ones every move made before, so square-capped walls keep their sheets to the
    // last bit. It refuses a vector shorter than 1e-12, which a zone tolerance or an angular one
    // of zero lets through; only those are scaled first ([`Vec3::length_and_unit`]), which
    // rounds differently.
    let unit = |v: Vec3| {
        v.unitize()
            .ok()
            .or_else(|| v.length_and_unit().map(|(_, u)| u))
            .ok_or_else(|| bad("a side or a crossing with no direction"))
    };
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    if unit(b - a)?.cross(along).length() > sine {
        return Ok(EdgeMove::NotParallel);
    }
    let (kp, kq) = (before(k, n), next(k1, n));
    let (p, q) = (corner(kp)?, corner(kq)?);
    for (from, to, side) in [(p, a, kp), (b, q, k1)] {
        if (to - from).length() <= zone {
            return Ok(EdgeMove::Collapsed { side });
        }
    }
    let line_of =
        |from: Point3, to: Point3| -> Result<(Point3, Vec3)> { Ok((from, unit(to - from)?)) };
    let target = (line.point, along);
    let (first, second) = (line_of(p, a)?, line_of(b, q)?);
    let Some(new_a) = crossing(kernel, first, target)? else {
        return Ok(EdgeMove::NotParallel);
    };
    let Some(new_b) = crossing(kernel, second, target)? else {
        return Ok(EdgeMove::NotParallel);
    };
    // A corner slid back past the far corner of its side turns that side round: the polygon
    // folds. One slid onto it (the side shrinks to nothing) does not.
    if (new_a - p).dot(first.1) < -zone {
        return Ok(EdgeMove::Folds { side: kp });
    }
    if (q - new_b).dot(second.1) < -zone {
        return Ok(EdgeMove::Folds { side: k1 });
    }
    // The sides beside it converging outward, the line past where they cross: both corners slide
    // forward, past each other, and the side itself turns round.
    if (new_b - new_a).dot(unit(b - a)?) < -zone {
        return Ok(EdgeMove::Folds { side: k });
    }
    let moved: Vec<Point3> = polygon
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if i == k {
                new_a
            } else if i == k1 {
                new_b
            } else {
                *c
            }
        })
        .collect();
    // The sides the move changed (the one moved and the two beside it) must not cross a side
    // not beside them. The polygon's plane holds the target and the side before the moved one,
    // which are not parallel (they crossed): their cross is not zero, however short.
    let normal = unit(first.1.cross(along))?;
    let frame = (new_a, along, normal.cross(along));
    if let Some(side) = crossed(kernel, MOVE, &moved, curves, &[kp, k, k1], frame)? {
        return Ok(EdgeMove::Crosses { side });
    }
    Ok(EdgeMove::Moved(moved))
}

/// A part of a side that meets another wall ([`step_side`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// The line that part is moved onto: where the two halfway planes meet.
    pub line: Line3,
    /// The lines the outline steps along where the part starts and ends, in the side's own
    /// direction: where the sheet's plane meets the plane the other wall's sheet ends on there.
    /// `None` where the part runs to the side's own end, whose corner slides along the side
    /// beside it, as in [`move_edge_onto_line`].
    pub ends: [Option<Line3>; 2],
}

/// An outline with parts of one side moved ([`step_side`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Stepped {
    /// The outline's corners, the new ones after the side's first corner.
    pub corners: Vec<Point3>,
    /// Where each new corner was on the side before its part moved, in the same order: put into
    /// the old outline at the same place, they leave its shape as it was, each step a side of no
    /// length.
    pub cuts: Vec<Point3>,
    /// The parts moved, each by its first corner's index in `corners`.
    pub parts: Vec<usize>,
}

/// `polygon` with parts of side `edge` (from its corner `edge` to the next) moved onto other
/// lines, each as its [`Contact`] says, in order along the side; the rest of the side stays where
/// it is. So does a part that lies on its line already (both its ends stay within the zone
/// tolerance of the side's line): it is not cut out of the side, nor among [`Stepped::parts`]. A
/// corner of the side that is on its part's line needs no side beside it to slide along: that one
/// may run on in the same line, or have no length.
/// `None` when no part moves, or when that makes no outline: a side of no length, corners all on
/// the side's line, a line the side is not parallel to within the angular tolerance, a step that
/// crosses the side past its ends or not at all, contacts out of order, or an outline folded over,
/// crossing itself or closed up to no width between a part or its steps and another side (a part
/// moved onto the far side of the sheet). Two things are not that: the slit between a part moved
/// outward and the far side of the notch it closes, and a part that runs to the side's own end and
/// takes the side beside it along whole, so that the sheet ends there ([`without_slits`] leaves
/// that out). Where a line's stored point lies along it makes no difference.
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or more than [`MAX_CORNERS`] corners (the new
/// ones counted), a corner or line that is not finite, a line's direction of zero length, an edge
/// past the corners, or a line that is not in the polygon's plane: one that leaves its direction
/// by more than the angular tolerance, or on which a new corner would lie farther than the zone
/// tolerance from it. The plane is the one through the side and the corner farthest from the
/// side's line. [`SolidError::Cancelled`] when the kernel's cancel token is set before or while
/// the stepped outline is searched for sides that cross.
pub fn step_side(
    kernel: &Kernel,
    polygon: &[Point3],
    edge: usize,
    contacts: &[Contact],
) -> Result<Option<Stepped>> {
    step_side_beside(kernel, polygon, &[], edge, contacts)
}

/// [`step_side`] for an outline with curved sides: `polygon` holds its corners, `curves` the sides
/// that do not run straight between them, each between the same two corners after. Only a straight
/// side is stepped, and no curve moves: a part that runs to a corner the side shares with a curved
/// one would have to slide that corner along the curve, so there is `None`, unless the corner is on
/// the part's line already. A step that crosses a curve ([`curve_crosses`]) makes no outline either.
///
/// # Errors
/// As [`step_side`], and [`SolidError::InvalidInput`] for a curved side past the corners.
pub fn step_side_beside(
    kernel: &Kernel,
    polygon: &[Point3],
    curves: &[CurvedSide],
    edge: usize,
    contacts: &[Contact],
) -> Result<Option<Stepped>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: STEP,
        reason,
    };
    let n = polygon.len();
    corner_count(STEP, n)?;
    corner_count(STEP, n.saturating_add(contacts.len().saturating_mul(4)))?;
    if !polygon.iter().all(|p| finite(*p)) {
        return Err(bad("corners must be finite"));
    }
    // Before `next(edge, n)`, whose `edge + 1` would overflow at `usize::MAX`.
    if edge >= n || curves.iter().any(|c| c.side >= n) {
        return Err(bad("an edge past the corners"));
    }
    if is_curved(curves, edge) {
        return Ok(None);
    }
    let corner = |i: usize| {
        polygon
            .get(i)
            .copied()
            .ok_or_else(|| bad("an edge past the corners"))
    };
    let line_of = |line: &Line3| -> Result<(Point3, Vec3)> {
        if !(finite(line.point) && finite(line.direction)) {
            return Err(bad("a line must be finite"));
        }
        let (_, unit) = line
            .direction
            .length_and_unit()
            .ok_or_else(|| bad("a line's direction has zero length"))?;
        Ok((line.point, unit))
    };
    let zone = kernel.tolerances.zone_tol_3d;
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    // The unit direction of a vector longer than the zone tolerance.
    let longer = |v: Vec3| {
        v.length_and_unit()
            .filter(|(length, _)| *length > zone)
            .map(|(_, unit)| unit)
    };
    let k1 = next(edge, n);
    let (a, b) = (corner(edge)?, corner(k1)?);
    // The far corners of the sides either side of it. Along a curved one nothing slides: read as a
    // side of no length.
    let kp = before(edge, n);
    let p = if is_curved(curves, kp) {
        a
    } else {
        corner(kp)?
    };
    let q = if is_curved(curves, k1) {
        b
    } else {
        corner(next(k1, n))?
    };
    let Some(u) = longer(b - a).filter(|_| !contacts.is_empty()) else {
        return Ok(None);
    };
    // Across the side in the polygon's plane, toward the corner farthest from the side's line: read
    // from the polygon alone, so that no contact line can set the plane it is held against.
    let off = |at: Point3| {
        let r = at - a;
        r - (u * r.dot(u))
    };
    let farthest = polygon
        .iter()
        .map(|c| off(*c))
        .max_by(|c, d| c.length().total_cmp(&d.length()));
    let Some(across) = farthest.and_then(longer) else {
        return Ok(None);
    };
    let normal = u.cross(across);
    for contact in contacts {
        for line in std::iter::once(&contact.line).chain(contact.ends.iter().flatten()) {
            if line_of(line)?.1.dot(normal).abs() > sine {
                return Err(bad(OUTSIDE));
            }
        }
    }
    let along = |at: Point3| (at - a).dot(u);
    // Where the side's own corners go, and the new corners between them: where each is cut on the
    // side, and where it then stands.
    let (mut new_a, mut new_b) = (a, b);
    let mut cuts: Vec<Point3> = Vec::new();
    let mut stand: Vec<Point3> = Vec::new();
    let mut parts = Vec::with_capacity(contacts.len());
    // The parts' sides and their steps in the new outline, each with whether the part went into
    // the sheet: the inside is to the left along the side where the outline turns to `across`.
    let mut new: Vec<(usize, bool)> = Vec::new();
    let bulges: f64 = curves.iter().map(|c| bulge(c).dot(normal)).sum();
    let turned = doubled_area(polygon, (a, u, across)) + bulges < 0.0;
    // How far along the side the outline has been cut, and whether a part ran to its far corner.
    let (mut reached, mut ended) = (0.0, false);
    for (i, contact) in contacts.iter().enumerate() {
        let target = line_of(&contact.line)?;
        if ended || target.1.cross(u).length() > sine {
            return Ok(None);
        }
        // Where the outline steps along `line`: on the side, and on the contact's line.
        let step = |line: &Line3| -> Result<Option<(Point3, Point3)>> {
            let line = line_of(line)?;
            let on = crossing(kernel, (a, u), line)?;
            let to = crossing(kernel, line, target)?;
            // The two lines cross, but the target can run beside the plane where they do (or so far
            // off that it cannot be measured: a NaN height fails the test).
            if to.is_none_or(|to| (to - a).dot(normal).abs() <= zone) {
                return Ok(on.zip(to));
            }
            Err(bad(OUTSIDE))
        };
        // Where a corner of the side slides to along the side beside it, not past that side's
        // other corner `far`. One that cannot slide there, as where the two sides run on in one
        // line, stays where it is if that is on the contact's line.
        let slide = |at: Point3, far: Point3| -> Result<Option<Point3>> {
            let to = match longer(at - far) {
                Some(out) => {
                    crossing(kernel, (far, out), target)?.filter(|to| (*to - far).dot(out) >= -zone)
                }
                None => None,
            };
            let r = at - target.0;
            let stays = (r - (target.1 * r.dot(target.1))).length() <= zone;
            Ok(to.or_else(|| stays.then_some(at)))
        };
        // Where the part's ends are cut on the side (nowhere at the side's own corners), and where
        // they go.
        let (from, start) = if let Some(line) = &contact.ends[0] {
            let Some((on, to)) = step(line)?.filter(|(on, _)| along(*on) > reached + zone) else {
                return Ok(None);
            };
            reached = along(on);
            (Some(on), to)
        } else {
            // Only the first part starts at the side's own corner.
            let Some(to) = slide(a, p)?.filter(|_| i == 0) else {
                return Ok(None);
            };
            (None, to)
        };
        let (until, end) = if let Some(line) = &contact.ends[1] {
            let Some((on, to)) = step(line)?.filter(|(on, _)| along(*on) > reached + zone) else {
                return Ok(None);
            };
            reached = along(on);
            (Some(on), to)
        } else {
            let Some(to) = slide(b, q)? else {
                return Ok(None);
            };
            ended = true;
            (None, to)
        };
        if (end - start).dot(u) <= zone {
            return Ok(None);
        }
        // A part that lies on its line already stays a stretch of the side, uncut.
        if [start, end].iter().all(|to| off(*to).length() <= zone) {
            continue;
        }
        let inward = [start, end].iter().any(|to| {
            let height = off(*to).dot(across);
            (if turned { -height } else { height }) > zone
        });
        if let Some(on) = from {
            cuts.extend([on, on]);
            stand.extend([on, start]);
            new.push((edge + cuts.len() - 1, inward));
        } else {
            new_a = start;
        }
        let part = edge + cuts.len();
        parts.push(part);
        new.push((part, inward));
        if let Some(on) = until {
            cuts.extend([on, on]);
            stand.extend([end, on]);
            new.push((part + 1, inward));
        } else {
            new_b = end;
        }
    }
    if parts.is_empty() {
        return Ok(None);
    }
    // Every cut lies before the side's far corner, also where the last part runs to it.
    if along(b) <= reached + zone {
        return Ok(None);
    }
    let mut corners = polygon.to_vec();
    for (at, to) in [(edge, new_a), (k1, new_b)] {
        if let Some(c) = corners.get_mut(at) {
            *c = to;
        }
    }
    let next = edge + 1;
    corners.splice(next..next, stand);
    // The curves leave the corners they left, past the ones put in.
    let curves: Vec<CurvedSide> = curves
        .iter()
        .map(|c| CurvedSide {
            side: if c.side > edge {
                c.side + cuts.len()
            } else {
                c.side
            },
            ..*c
        })
        .collect();
    // The side's parts and steps, and the straight sides either end of it, must cross no other.
    let (m, first) = (corners.len(), before(edge, n));
    let changed: Vec<usize> = std::iter::once(if first > edge {
        first + cuts.len()
    } else {
        first
    })
    .chain((edge..=edge + cuts.len() + 1).map(|i| if i >= m { i - m } else { i }))
    .filter(|i| !is_curved(&curves, *i))
    .collect();
    let frame = (a, u, across);
    if crossed(kernel, STEP, &corners, &curves, &changed, frame)?.is_some()
        || closed_up(kernel, STEP, &corners, &curves, &new, frame)?
    {
        return Ok(None);
    }
    Ok(Some(Stepped {
        corners,
        cuts,
        parts,
    }))
}

/// `polygon` without its slits, or `None` when it has none. Moving both sides of a notch onto one
/// line (a rib that starts at a plate's edge and stops short: both its foot's edges move onto its
/// halfway plane) leaves the outline running in along the line and straight back out: a slit of no
/// width, where a planar face would have two edges on top of one another. A corner where the
/// outline turns straight back on itself (the sides either side of it opposite within the angular
/// tolerance, the end of the shorter within the zone tolerance of the longer) is the tip of one,
/// and is left out, until none is left: a slit that bends or branches goes tip by tip. The corner a
/// slit opened at goes with it where the side runs straight on through it (within the same
/// tolerances), so that side is one edge again; any other corner stays, on a straight side too. The
/// area is the same without them. An outline that is nothing but slits is no sheet: `None`, as it
/// is. A slit leading in to a closed ring has no tip, and stays: [`whole_outline`] closes it.
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or more than [`MAX_CORNERS`] corners, or a
/// corner that is not finite.
pub fn without_slits(kernel: &Kernel, polygon: &[Point3]) -> Result<Option<Vec<Point3>>> {
    let whole = without_slits_beside(kernel, polygon, &[])?;
    Ok(whole.map(|corners| corners.into_iter().map(|(corner, _)| corner).collect()))
}

/// A corner [`without_slits_beside`] keeps, and the curved side of the outline given that runs from
/// it to the next one, if one does (else the side is straight).
pub type OutlineCorner = (Point3, Option<usize>);

/// [`without_slits`] for an outline some of whose sides are curved: `curved` holds each one's first
/// corner's index. Only straight sides make a slit, and only a corner between two straight sides
/// is left out, so every curved side is kept, from the corner it started at. An outline with a
/// curved side may have two corners left.
///
/// # Errors
/// As [`without_slits`].
pub fn without_slits_beside(
    kernel: &Kernel,
    polygon: &[Point3],
    curved: &[usize],
) -> Result<Option<Vec<OutlineCorner>>> {
    corner_count(SLITS, polygon.len())?;
    if !polygon.iter().all(|p| finite(*p)) {
        return Err(SolidError::InvalidInput {
            operation: SLITS,
            reason: "corners must be finite",
        });
    }
    let zone = kernel.tolerances.zone_tol_3d;
    let same = |a: Point3, b: Point3| (b - a).length() <= zone;
    // Not asked where the side from `a` to `b`, or from `b` to `c`, is curved.
    let in_line = |a: Slit, b: Slit, c: Point3| {
        if a.curve.is_some() || b.curve.is_some() {
            return None;
        }
        turns_back(kernel, a.at, b.at, c)
    };
    let tip = |a: Slit, b: Slit, c: Point3| in_line(a, b, c) == Some(true);
    // Whether `b` and the corner `c` after it are one: the straight side between has no length.
    let one = |b: Slit, c: Point3| b.curve.is_none() && same(b.at, c);
    let mut found = false;
    let mut kept: VecDeque<Slit> = VecDeque::new();
    // Each corner is added once and left out at most once.
    for (i, corner) in polygon.iter().enumerate() {
        let curve = curved.contains(&i).then_some(i);
        let mut opened = false;
        while let Some(b) = kept.back().copied() {
            if one(b, *corner) {
                // The one kept is the one before it, and `corner` is dropped below.
                break;
            }
            let before_it = kept.len().checked_sub(2).and_then(|i| kept.get(i)).copied();
            if !before_it.is_some_and(|a| tip(a, b, *corner)) {
                break;
            }
            kept.pop_back();
            if let Some(b) = kept.back_mut() {
                b.opened = true;
            }
            (found, opened) = (true, true);
        }
        if kept.back().is_some_and(|b| one(*b, *corner)) {
            // The side that left `corner` leaves the one kept in its place.
            if let Some(b) = kept.back_mut() {
                b.curve = curve;
            }
        } else {
            kept.push_back(Slit {
                at: *corner,
                opened,
                curve,
            });
        }
    }
    // Where the outline closes: its last corner, then its first.
    while let (Some(first), Some(last)) = (kept.front().copied(), kept.back().copied()) {
        if kept.len() < 3 {
            break;
        }
        let second = kept.get(1).copied();
        let before_last = kept.get(kept.len() - 2).copied();
        if one(last, first.at) {
            // One corner: a slit opened at it if one did at either.
            kept.pop_back();
            if let Some(corner) = kept.front_mut() {
                corner.opened |= last.opened;
            }
            continue;
        }
        if before_last.is_some_and(|a| tip(a, last, first.at)) {
            kept.pop_back();
        } else if second.is_some_and(|c| tip(last, first, c.at)) {
            kept.pop_front();
        } else {
            break;
        }
        found = true;
        if let Some(corner) = kept.front_mut() {
            corner.opened = true;
        }
        if let Some(corner) = kept.back_mut() {
            corner.opened = true;
        }
    }
    // A corner left out here lies between its neighbours: the ones after it are held against it as
    // well as against the one before it.
    let n = kept.len();
    let whole: Vec<OutlineCorner> = (0..n)
        .filter_map(|i| {
            let corner = *kept.get(i)?;
            let (a, c) = (*kept.get(before(i, n))?, kept.get(next(i, n))?.at);
            (!corner.opened || in_line(a, corner, c) != Some(false))
                .then_some((corner.at, corner.curve))
        })
        .collect();
    let fewest = if whole.iter().any(|(_, curve)| curve.is_some()) {
        2
    } else {
        3
    };
    Ok((found && whole.len() >= fewest).then_some(whole))
}

/// A corner [`without_slits_beside`] has kept so far.
#[derive(Debug, Clone, Copy)]
struct Slit {
    at: Point3,
    /// Whether a tip beside it was left out: where a slit opened.
    opened: bool,
    /// The curved side that leaves it, if one does.
    curve: Option<usize>,
}

/// Whether `a`, `b` and `c` lie on one line (within the angular tolerance, the nearer of `a` and `c`
/// within the zone tolerance of the line through the other), and there whether `a` and `c` are to
/// the same side of `b`, so that an outline turns straight back at it, or either side of it, so
/// that it runs straight on. `None` off one line, or where two of them are in one place.
fn turns_back(kernel: &Kernel, a: Point3, b: Point3, c: Point3) -> Option<bool> {
    let (la, ua) = (a - b).length_and_unit()?;
    let (lc, uc) = (c - b).length_and_unit()?;
    let across = ua.cross(uc).length();
    let one_line = across <= det::sin(kernel.tolerances.ang_tol_rad())
        && across * la.min(lc) <= kernel.tolerances.zone_tol_3d;
    one_line.then(|| ua.dot(uc) > 0.0)
}

/// A sheet's outline with nothing in it run along twice ([`whole_outline`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Whole {
    /// The outline's corners, in the order they had.
    pub outline: Vec<Point3>,
    /// The holes the slits led in to, each its corners in the order they had: the other way
    /// round from the outline.
    pub holes: Vec<Vec<Point3>>,
}

/// `polygon` without its slits ([`without_slits`]) and with every slit that leads in to a closed
/// ring closed too, the ring a hole; `None` when it has neither. A rib over a slot in its plate,
/// from the plate's end on, parts its foot in two: both its sides move onto one line, and the
/// outline then runs in along it from the plate's end to the slot, round the slot, and back out.
/// The two sides it runs in and out by lie on one another, so the sheet is all there without them,
/// and the slot is a hole in it. The sides are read by their places alone: two that run opposite
/// ways on one line (each end of their common stretch within the zone tolerance) along more than
/// the zone tolerance. The corner such a stretch began at goes with it where the side runs
/// straight on through it. The area is the same.
///
/// An outline that comes apart into two that go the same way round (a sheet with a neck of no
/// width) is not one sheet with holes: only its slits are left out.
///
/// The kernel's cancel token is polled before each side of each loop searched.
///
/// # Errors
/// As [`without_slits`]; [`SolidError::Cancelled`] when the kernel's cancel token is set.
pub fn whole_outline(kernel: &Kernel, polygon: &[Point3]) -> Result<Option<Whole>> {
    let corners = |ring: Vec<OutlineCorner>| ring.into_iter().map(|(corner, _)| corner).collect();
    let whole = whole_outline_beside(kernel, polygon, &[])?;
    Ok(whole.map(|whole| Whole {
        outline: corners(whole.outline),
        holes: whole.holes.into_iter().map(corners).collect(),
    }))
}

/// [`Whole`] for an outline with curved sides ([`whole_outline_beside`]).
#[derive(Debug, Clone, PartialEq)]
pub struct WholeBeside {
    /// The outline's corners, in the order they had.
    pub outline: Vec<OutlineCorner>,
    /// The holes, each its corners in the order they had.
    pub holes: Vec<Vec<OutlineCorner>>,
}

/// [`whole_outline`] for an outline some of whose sides are curved (`curves`): only straight sides
/// make a slit, or run in to a ring and back out, so every curved side is kept, in the outline or
/// in the hole it is a side of. Which way round each loop goes is read along the curves.
///
/// # Errors
/// As [`whole_outline`].
pub fn whole_outline_beside(
    kernel: &Kernel,
    polygon: &[Point3],
    curves: &[CurvedSide],
) -> Result<Option<WholeBeside>> {
    let curved: Vec<usize> = curves.iter().map(|c| c.side).collect();
    let open = without_slits_beside(kernel, polygon, &curved)?;
    let slits_only = open.clone().map(|outline| WholeBeside {
        outline,
        holes: Vec::new(),
    });
    let zone = kernel.tolerances.zone_tol_3d;
    let given: Vec<OutlineCorner> = polygon
        .iter()
        .enumerate()
        .map(|(i, corner)| (*corner, curved.contains(&i).then_some(i)))
        .collect();
    let mut waiting = vec![open.unwrap_or_else(|| given.clone())];
    let mut loops: Vec<Vec<OutlineCorner>> = Vec::new();
    let mut parted = false;
    // Each stretch closed leaves out more than the zone tolerance of two sides, and each loop is of
    // the corners of the one it came from and the two the stretch ended at.
    while let Some(ring) = waiting.pop() {
        let Some(two) = parted_at_a_slit(kernel, &ring)? else {
            loops.push(ring);
            continue;
        };
        parted = true;
        for ring in two {
            // Nothing but a slit: two corners, or no width. (Two with a curve are a half disc.)
            if ring.len() < 3 {
                if has_width(&ring, zone) {
                    waiting.push(ring);
                }
                continue;
            }
            let ring = without_its_slits(kernel, ring)?;
            if has_width(&ring, zone) {
                waiting.push(ring);
            }
        }
    }
    if !parted {
        return Ok(slits_only);
    }
    let turned = |ring: &[OutlineCorner]| {
        let corners: Vec<Point3> = ring.iter().map(|(corner, _)| *corner).collect();
        let of_ring = |c: &&CurvedSide| ring.iter().any(|(_, curve)| *curve == Some(c.side));
        let mut turn = turned_about(&corners);
        for curved in curves.iter().filter(of_ring) {
            turn += bulge(curved);
        }
        turn
    };
    let whole = turned(&given);
    let (mut outlines, holes): (Vec<_>, Vec<_>) = loops
        .into_iter()
        .partition(|ring| turned(ring).dot(whole) > 0.0);
    Ok(match (outlines.pop(), outlines.is_empty()) {
        (Some(outline), true) => Some(WholeBeside { outline, holes }),
        _ => slits_only,
    })
}

/// `ring` as [`without_slits_beside`] leaves it, each curved side by the index it has in `ring`'s
/// own corners.
fn without_its_slits(kernel: &Kernel, ring: Vec<OutlineCorner>) -> Result<Vec<OutlineCorner>> {
    let corners: Vec<Point3> = ring.iter().map(|(corner, _)| *corner).collect();
    let sides = ring.iter().enumerate();
    let curved: Vec<usize> = sides
        .filter_map(|(i, (_, curve))| curve.map(|_| i))
        .collect();
    let Some(open) = without_slits_beside(kernel, &corners, &curved)? else {
        return Ok(ring);
    };
    let of_ring = |at: usize| ring.get(at).and_then(|(_, curve)| *curve);
    Ok(open
        .into_iter()
        .map(|(corner, at)| (corner, at.and_then(of_ring)))
        .collect())
}

/// The sides of `ring`, each its two corners.
fn sides_of(ring: &[Point3]) -> impl Iterator<Item = (Point3, Point3)> + '_ {
    let ends = ring.iter().cycle().skip(1);
    ring.iter().zip(ends).map(|(a, b)| (*a, *b))
}

/// Whether `ring` has a curved side, or a corner of it lies further than `zone` from the line its
/// longest side is on. Its area is no measure of that: a hole 10 x 0.000015 has less than the zone
/// tolerance times its length round, and is a hole.
fn has_width(ring: &[OutlineCorner], zone: f64) -> bool {
    if ring.iter().any(|(_, curve)| curve.is_some()) {
        return true;
    }
    let corners: Vec<Point3> = ring.iter().map(|(corner, _)| *corner).collect();
    let longest = sides_of(&corners)
        .filter_map(|(a, b)| (b - a).length_and_unit().map(|(length, u)| (length, a, u)))
        .max_by(|x, y| x.0.total_cmp(&y.0));
    longest.is_some_and(|(_, on, u)| corners.iter().any(|p| (*p - on).cross(u).length() > zone))
}

/// Twice the area of `ring`, along the normal it turns left about: summed about its first corner,
/// as [`read_sheet`] does, not the origin, far from which it would round away.
fn turned_about(ring: &[Point3]) -> Vec3 {
    let mut turn = Vec3::new(0.0, 0.0, 0.0);
    if let Some(first) = ring.first() {
        for (a, b) in sides_of(ring) {
            turn += (a - *first).cross(b - *first);
        }
    }
    turn
}

/// `ring` parted in two at the first stretch two of its straight sides run along opposite ways,
/// without the stretch ([`whole_outline`]); `None` where no two do.
///
/// # Errors
/// [`SolidError::Cancelled`] when the kernel's cancel token is set, polled before each side.
fn parted_at_a_slit(
    kernel: &Kernel,
    ring: &[OutlineCorner],
) -> Result<Option<[Vec<OutlineCorner>; 2]>> {
    let zone = kernel.tolerances.zone_tol_3d;
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    // The sides in the order they begin along the axis the ring is longest in: two that share a
    // stretch overlap there, so each is held against the few that begin before it ends.
    let spread = |axis: fn(&Point3) -> f64| {
        let (lo, hi) = ring.iter().map(|(corner, _)| axis(corner)).fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(lo, hi): (f64, f64), x| (lo.min(x), hi.max(x)),
        );
        hi - lo
    };
    let axes: [fn(&Point3) -> f64; 3] = [|p| p.x, |p| p.y, |p| p.z];
    let Some(axis) = axes
        .into_iter()
        .max_by(|a, b| spread(*a).total_cmp(&spread(*b)))
    else {
        return Ok(None);
    };
    let ends = ring.iter().zip(ring.iter().cycle().skip(1)).enumerate();
    let mut sides: Vec<(f64, f64, usize, Point3, Point3)> = ends
        .filter(|(_, ((_, curve), _))| curve.is_none())
        .map(|(i, ((a, _), (b, _)))| (axis(a).min(axis(b)), axis(a).max(axis(b)), i, *a, *b))
        .collect();
    sides.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.cmp(&y.2)));
    for (at, (_, end, i, a, b)) in sides.iter().enumerate() {
        kernel.check_cancelled(WHOLE)?;
        let Some((length, u)) = (*b - *a).length_and_unit().filter(|(l, _)| *l > zone) else {
            continue;
        };
        let later = sides.iter().skip(at + 1);
        for (_, _, j, c, d) in later.take_while(|side| side.0 <= *end + zone) {
            // Each end of the other side: how far along this one, and how far off its line.
            let seen = |p: Point3| {
                let along = (p - *a).dot(u);
                (along, (p - *a) - (u * along))
            };
            let ((from, off_c), (to, off_d)) = (seen(*c), seen(*d));
            let run = from - to;
            if run <= zone || (off_c - off_d).length() > sine * run {
                continue;
            }
            // The stretch both run along, from `near` to `far` on this side.
            let (near, far) = (to.max(0.0), from.min(length));
            let off = |x: f64| (off_d + ((off_c - off_d) * ((x - to) / run))).length();
            if far - near <= zone || off(near) > zone || off(far) > zone {
                continue;
            }
            // Out of the ring at `near`: from there along the other side's end on round to this
            // side's start. The rest is the ring from this side's end to the other side's start.
            let near = if to > 0.0 { *d } else { *a };
            let far = if from < length { *c } else { *b };
            let round = |at: Point3, first: usize, last: usize| {
                let mut out = vec![(at, None)];
                let n = ring.len();
                let count = if last >= first {
                    last - first
                } else {
                    last + n - first
                } + 1;
                out.extend(ring.iter().cycle().skip(first).take(count).copied());
                without_corner(kernel, out, at)
            };
            let n = ring.len();
            return Ok(Some([
                round(near, next(*j, n), *i),
                round(far, next(*i, n), *j),
            ]));
        }
    }
    Ok(None)
}

/// `ring` with each corner once, and without the one at `at` where the side runs straight on
/// through it.
fn without_corner(kernel: &Kernel, ring: Vec<OutlineCorner>, at: Point3) -> Vec<OutlineCorner> {
    let zone = kernel.tolerances.zone_tol_3d;
    let same = |a: &Point3, b: &Point3| (*b - *a).length() <= zone;
    // Two corners are one where the straight side between them has no length.
    let one = |a: &OutlineCorner, b: &OutlineCorner| a.1.is_none() && same(&a.0, &b.0);
    let mut out: Vec<OutlineCorner> = Vec::new();
    for corner in ring {
        match out.last_mut().filter(|last| one(last, &corner)) {
            // The side that left `corner` leaves the one kept in its place.
            Some(last) => last.1 = corner.1,
            None => out.push(corner),
        }
    }
    while out.len() > 1 && out.first().zip(out.last()).is_some_and(|(a, b)| one(b, a)) {
        out.pop();
    }
    let n = out.len();
    let straight = |i: usize| {
        let (Some((a, None)), Some((b, None)), Some((c, _))) =
            (out.get(before(i, n)), out.get(i), out.get(next(i, n)))
        else {
            return false;
        };
        same(b, &at) && turns_back(kernel, *a, *b, *c) == Some(false)
    };
    let kept: Vec<bool> = (0..n).map(|i| !straight(i)).collect();
    out.into_iter()
        .zip(kept)
        .filter_map(|(corner, keep)| keep.then_some(corner))
        .collect()
}

/// A stretch of a line that a sheet has a side along: its ends along the line, and the unit
/// direction from it into the sheet.
type SideOnLine = (f64, f64, Vec3);

/// The pairs of `sheets` (each its corners in order) to be sewn to each other before the rest, each
/// two indices, the lower first. A sewing joins two edges at a time, so where three sheets end on
/// one line it joins two of them and leaves the third beside them. Where the same three end on it
/// in several pieces (a wall over a slot, and its plate either side) it chooses at each piece anew,
/// and may join another two: the three then hang together in a ring that turns over, which no
/// sheet can face one way round. Sewn first, the same two are joined at every piece.
///
/// A piece here is an edge, as the sewing has them, not a stretch without a gap: a corner of one of the
/// three in the middle of a straight side is a vertex the sewing parts the edges of the other two at,
/// so there too it would choose twice.
///
/// Read for each sheet `stood` marks and each line its sides lie on: of the other sheets that have
/// a side along two or more of the pieces (or along one, where each of the two also runs along the
/// wall without the other: slots in both), the two that leave the line most nearly in opposite
/// directions (the plate that runs on under the wall), then the next two so on the pieces left. One
/// line can have several such pairs: two plates in line under one long wall, or a plate that another
/// wall parts.
///
/// The kernel's cancel token is polled before each side of a sheet marked, and as the stretches along
/// it are held against each other ([`shared`]).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a sheet of fewer than three or more than [`MAX_CORNERS`]
/// corners, or a corner that is not finite; [`SolidError::Cancelled`] when the token is set.
pub fn sewn_first(kernel: &Kernel, sheets: &[(Vec<Point3>, bool)]) -> Result<Vec<[usize; 2]>> {
    for (corners, _) in sheets {
        corner_count(FIRST, corners.len())?;
        if !corners.iter().all(|p| finite(*p)) {
            return Err(SolidError::InvalidInput {
                operation: FIRST,
                reason: "corners must be finite",
            });
        }
    }
    let zone = kernel.tolerances.zone_tol_3d;
    let mut out: Vec<[usize; 2]> = Vec::new();
    for (w, (wall, _)) in sheets.iter().enumerate().filter(|(_, (_, stood))| *stood) {
        // The lines read already: a wall over a slot has several sides on one.
        let mut read: Vec<(Point3, Vec3)> = Vec::new();
        for (a, b) in sides_of(wall) {
            kernel.check_cancelled(FIRST)?;
            let Some((_, u)) = (b - a).length_and_unit().filter(|(l, _)| *l > zone) else {
                continue;
            };
            let off = |p: Point3, (on, u): (Point3, Vec3)| (p - on).cross(u).length();
            if read
                .iter()
                .any(|line| off(a, *line).max(off(b, *line)) <= zone)
            {
                continue;
            }
            read.push((a, u));
            let mine = on_the_line(wall, (a, u), zone);
            // Each other sheet's sides along this one's.
            let mut beside: Vec<(usize, Vec<SideOnLine>)> = Vec::new();
            for (s, (corners, _)) in sheets.iter().enumerate().filter(|(s, _)| *s != w) {
                let theirs = shared(kernel, &mine, &on_the_line(corners, (a, u), zone), zone)?;
                if !theirs.is_empty() {
                    beside.push((s, theirs));
                }
            }
            let mut pairs: Vec<(f64, [usize; 2], Vec<SideOnLine>, usize)> = Vec::new();
            let along = |on: &[SideOnLine]| on.iter().map(|(from, to, _)| to - from).sum::<f64>();
            for (at, (x, on_x)) in beside.iter().enumerate() {
                for (y, on_y) in beside.iter().skip(at + 1) {
                    let pieces = shared(kernel, on_x, on_y, zone)?;
                    // Each runs along the wall somewhere the other does not: one piece is enough.
                    let both = along(&pieces);
                    let least = if along(on_x).min(along(on_y)) - both > zone {
                        1
                    } else {
                        2
                    };
                    if let (Some(p), Some(q), true) =
                        (on_x.first(), on_y.first(), pieces.len() >= least)
                    {
                        pairs.push((p.2.dot(q.2), [*x, *y], pieces, least));
                    }
                }
            }
            pairs.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            // The pieces two sheets are to be sewn along already.
            let mut taken: Vec<SideOnLine> = Vec::new();
            for (_, pair, pieces, least) in pairs {
                let mut left = Vec::new();
                for piece in pieces {
                    if shared(kernel, &[piece], &taken, zone)?.is_empty() {
                        left.push(piece);
                    }
                }
                if left.len() >= least {
                    taken.extend(left);
                    if !out.contains(&pair) {
                        out.push(pair);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The sides of `corners` along the line through `on` with the unit direction `u`, within `zone`.
fn on_the_line(corners: &[Point3], (on, u): (Point3, Vec3), zone: f64) -> Vec<SideOnLine> {
    let turn = turned_about(corners);
    let off = |p: Point3| (p - on).cross(u).length();
    sides_of(corners)
        .filter(|(a, b)| off(*a).max(off(*b)) <= zone)
        .filter_map(|(a, b)| {
            let (from, to) = ((a - on).dot(u), (b - on).dot(u));
            let (_, inward) = turn.cross(b - a).length_and_unit()?;
            ((to - from).abs() > zone).then(|| (from.min(to), from.max(to), inward))
        })
        .collect()
}

/// How many stretches [`shared`] holds one against between two polls of the cancel token.
const HELD_AT_ONCE: usize = 256;

/// The stretches of `theirs` that lie along those of `mine`, longer than `zone`. Each of the one is
/// held against each of the other, up to [`MAX_CORNERS`] of both, so the kernel's cancel token is polled
/// before every [`HELD_AT_ONCE`].
///
/// # Errors
/// [`SolidError::Cancelled`] when the token is set.
fn shared(
    kernel: &Kernel,
    mine: &[SideOnLine],
    theirs: &[SideOnLine],
    zone: f64,
) -> Result<Vec<SideOnLine>> {
    let mut out = Vec::new();
    for (from, to, _) in mine {
        for some in theirs.chunks(HELD_AT_ONCE) {
            kernel.check_cancelled(FIRST)?;
            for (x, y, inward) in some {
                let (lo, hi) = (from.max(*x), to.min(*y));
                if hi - lo > zone {
                    out.push((lo, hi, *inward));
                }
            }
        }
    }
    Ok(out)
}

/// The first side of `polygon` (a planar outline, its plane spanned by the unit vectors `u` and
/// `w` through `origin`) that one of the sides `changed` (each by its first corner's index)
/// crosses, other than the sides beside it. Only a proper crossing counts: each side's ends lie
/// more than `zone` either side of the other's line, so a side touching another, or one with no
/// length (closed up by a move), crosses nothing. A side in `curves` is read along its curve
/// ([`curve_crosses`]), the ones beside it too: a curve can come back to the side it starts at.
///
/// Every side changed is held against every side of the outline, up to [`MAX_CORNERS`] of each, so
/// the kernel's cancel token is polled before each side changed, and before each curve.
///
/// # Errors
/// [`SolidError::Cancelled`], for `operation`, when the token is set.
fn crossed(
    kernel: &Kernel,
    operation: &'static str,
    polygon: &[Point3],
    curves: &[CurvedSide],
    changed: &[usize],
    (origin, u, w): (Point3, Vec3, Vec3),
) -> Result<Option<usize>> {
    let zone = kernel.tolerances.zone_tol_3d;
    let n = polygon.len();
    let flat = |i: usize| {
        polygon.get(i).map(|p| {
            let r = *p - origin;
            (r.dot(u), r.dot(w))
        })
    };
    let side = |i: usize| Some((flat(i)?, flat(next(i, n))?));
    // Where `c` lies from the line through `a` and `b` (signed, a length): none for a side with
    // no length.
    let from = |(a, b): ((f64, f64), (f64, f64)), c: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = det::hypot(dx, dy);
        (length > zone).then(|| (dx * (c.1 - a.1) - dy * (c.0 - a.0)) / length)
    };
    let apart = |s: ((f64, f64), (f64, f64)), t: ((f64, f64), (f64, f64))| {
        let (Some(p), Some(q)) = (from(s, t.0), from(s, t.1)) else {
            return false;
        };
        (p > zone && q < -zone) || (p < -zone && q > zone)
    };
    for c in changed.iter().copied() {
        kernel.check_cancelled(operation)?;
        let Some(mine) = side(c) else { continue };
        for j in 0..n {
            if j == c || j == before(c, n) || j == next(c, n) || is_curved(curves, j) {
                continue;
            }
            let Some(other) = side(j) else { continue };
            if apart(mine, other) && apart(other, mine) {
                return Ok(Some(j));
            }
        }
        let (Some(a), Some(b)) = (polygon.get(c), polygon.get(next(c, n))) else {
            continue;
        };
        for curved in curves {
            kernel.check_cancelled(operation)?;
            if curve_crosses(curved, (*a, *b), u.cross(w), zone) {
                return Ok(Some(curved.side));
            }
        }
    }
    Ok(None)
}

/// Twice the area of `polygon` seen in the plane spanned by the unit vectors `u` and `w` through
/// `origin`: positive where it turns from `u` to `w`.
fn doubled_area(polygon: &[Point3], (origin, u, w): (Point3, Vec3, Vec3)) -> f64 {
    let flat = |p: &Point3| {
        let r = *p - origin;
        (r.dot(u), r.dot(w))
    };
    let ends = polygon.iter().zip(polygon.iter().cycle().skip(1));
    ends.map(|(p, q)| {
        let (p, q) = (flat(p), flat(q));
        p.0 * q.1 - p.1 * q.0
    })
    .sum()
}

/// Whether one of the sides `new` (each by its first corner's index) of `polygon` (as [`crossed`]
/// takes it) lies on another along more than the zone tolerance, so that the sheet has no width
/// there, or covers itself. [`crossed`] sees no such pair. Each side comes with whether it is a
/// part moved into the sheet, or a step to one:
///
/// - Into the sheet, there was sheet between the two sides, and there is none left: any overlap.
/// - Out of the sheet, two sides that run opposite ways close a notch between them, which leaves a
///   slit and all of the sheet: only two that run the same way, whose insides are the same.
///
/// The sides that follow one another from either end of a new side on its own line are not held
/// against it: there the outline turns straight back or runs straight on, and [`without_slits`]
/// takes it back to where it leaves the line (a side beside the new one that has no length is on
/// that line too). Nor is a side in `curves`, whose chord is no part of the outline.
///
/// The kernel's cancel token is polled before each new side.
///
/// # Errors
/// [`SolidError::Cancelled`], for `operation`, when the token is set.
fn closed_up(
    kernel: &Kernel,
    operation: &'static str,
    polygon: &[Point3],
    curves: &[CurvedSide],
    new: &[(usize, bool)],
    (origin, u, w): (Point3, Vec3, Vec3),
) -> Result<bool> {
    let zone = kernel.tolerances.zone_tol_3d;
    let n = polygon.len();
    let flat = |i: usize| {
        polygon.get(i).map(|p| {
            let r = *p - origin;
            (r.dot(u), r.dot(w))
        })
    };
    for (c, inward) in new.iter().copied() {
        kernel.check_cancelled(operation)?;
        let (Some(a), Some(b)) = (flat(c), flat(next(c, n))) else {
            continue;
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = det::hypot(dx, dy);
        if length <= zone {
            continue;
        }
        // Side `i`'s two ends, each as how far along this side and how far off its line it lies.
        let side = |i: usize| {
            let seen = |i: usize| {
                flat(i).map(|p| {
                    let (x, y) = (p.0 - a.0, p.1 - a.1);
                    ((x * dx + y * dy) / length, (dx * y - dy * x) / length)
                })
            };
            seen(i).zip(seen(next(i, n)))
        };
        let on_line = |i: usize| {
            !is_curved(curves, i)
                && side(i).is_some_and(|(p, q)| p.1.abs() <= zone && q.1.abs() <= zone)
        };
        // The sides on this one's line that follow one another to it and from it.
        let (mut first, mut last) = (c, c);
        while before(first, n) != c && on_line(before(first, n)) {
            first = before(first, n);
        }
        while next(last, n) != first && on_line(next(last, n)) {
            last = next(last, n);
        }
        let mut j = next(last, n);
        while j != first {
            let beside = side(j).filter(|(p, q)| !is_curved(curves, j) && (inward || q.0 > p.0));
            if let Some((p, q)) = beside {
                // The stretch of `j` beside this side, and how far off its line it is at either end.
                let from = p.0.min(q.0).max(0.0);
                let to = p.0.max(q.0).min(length);
                let off = |at: f64| p.1 + (q.1 - p.1) * ((at - p.0) / (q.0 - p.0));
                if to - from > zone && off(from).abs() <= zone && off(to).abs() <= zone {
                    return Ok(true);
                }
            }
            j = next(j, n);
        }
    }
    Ok(false)
}

const CYLINDER: &str = "surface::mid_joint::plane_meets_cylinder";
const CONICS: &str = "surface::mid_joint::ellipse_in_frame";
const ALONG: &str = "surface::mid_joint::along_axis_to_plane";
const ONTO: &str = "surface::mid_joint::onto_cylinder";
const RIM: &str = "surface::mid_joint::circle_off_plane";
const BANDS: &str = "surface::mid_joint::circle_joint_bands";
const COVER: &str = "surface::mid_joint::band_coverage";

/// An ellipse in space: its centre and two semi-axes at right angles (a circle when they are
/// equally long).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipse3 {
    /// The centre.
    pub centre: Point3,
    /// The first semi-axis: from the centre to the ellipse, the longer one.
    pub major: Vec3,
    /// The second semi-axis, at right angles to the first.
    pub minor: Vec3,
}

/// Where a plane meets a cylinder: what the halfway plane of a flat wall and the halfway
/// cylinder of a round wall have in common (the curve their joint lies on), or where a bore
/// crosses a flat wall's halfway plane (the edge of the hole the sheet carries).
#[derive(Debug, Clone, PartialEq)]
pub enum PlaneCylinder {
    /// The plane runs along the axis (the normal at right angles to it to working precision,
    /// [`EFF_ZERO`](crate::math::EFF_ZERO): a line tilted by any more leaves the cylinder): the
    /// lines it cuts the cylinder in, two, or one where it touches the cylinder (within the zone
    /// tolerance).
    Lines(Vec<Line3>),
    /// The plane crosses the axis: the exact ellipse, whose minor semi-axis is the radius and
    /// whose major one is the radius over the cosine of the angle `θ` between the plane's normal
    /// and the axis. `square`: `r·tan θ` is no more than the zone tolerance, so the circle of the
    /// radius about the centre square to the axis (a round sheet's end carried to the centre)
    /// lies within the zone tolerance of the plane along the axis everywhere (it leaves the plane
    /// by `r·tan θ·cos φ` at the angle `φ` from the major axis), and of the ellipse (the semi-axes
    /// differ by `r·(1 − cos θ) / cos θ`, no more than `r·tan θ`); a circle-only joint may be made
    /// on it. `tilted`: the plane's normal and the axis are not parallel to working precision
    /// (`sin θ` of [`EFF_ZERO`](crate::math::EFF_ZERO) or more), however small the tilt: a bore
    /// so tilted opens the two faces of a wall in two ellipses side by side, a bore not tilted in
    /// one circle.
    Ellipse {
        /// The curve.
        ellipse: Ellipse3,
        /// Whether a circle-only joint may be made on the curve: `r·tan θ` within the zone
        /// tolerance.
        square: bool,
        /// Whether the plane is tilted from square to the axis at all (to working precision).
        tilted: bool,
    },
}

/// Where `plane` meets the cylinder of `radius` about the axis through `axis_point` along
/// `axis`. `None` when the plane runs along the axis farther from it than the radius (and the
/// zone tolerance).
///
/// Along the axis (the normal `n` and the unit axis `a` at right angles to working precision),
/// the plane lies `d` from the axis and cuts the cylinder in the lines along `a` through its foot
/// on the plane moved `±r·√((1 − d/r)(1 + d/r))` along `a × n` (`√(r² − d²)`, without squaring
/// `r`). Across it, the axis meets the plane at the centre; the minor semi-axis `r` runs along
/// `a × n` (any direction in the plane when the two are parallel to working precision) and the
/// major one `r / |a · n|` along `n × (a × n)`: a point `x·m + y·M` from the centre lies
/// `√(x² + (a · n)² y²)` from the axis, `r` on the ellipse. A plane tilted within the angular
/// tolerance still gets its exact ellipse: the tolerance does not turn a section into another.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane, axis or radius that is not finite, a radius that is
/// not positive, a normal or axis of zero length, lines or an ellipse that cannot be placed in
/// finite numbers (a crossing so shallow that the ellipse overflows), an ellipse whose centre, as
/// placed, lies farther from the plane than the zone tolerance (an axis point so far from the
/// plane that the travel to it rounds the plane's offset away).
pub fn plane_meets_cylinder(
    kernel: &Kernel,
    plane: &OutwardPlane,
    axis_point: Point3,
    axis: Vec3,
    radius: f64,
) -> Result<Option<PlaneCylinder>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: CYLINDER,
        reason,
    };
    if !(finite(plane.point)
        && finite(plane.outward)
        && finite(axis_point)
        && finite(axis)
        && radius.is_finite())
    {
        return Err(bad("the plane, the axis and the radius must be finite"));
    }
    if radius <= 0.0 {
        return Err(bad("the radius must be positive"));
    }
    let (n, a) = (plane.outward.unitize()?, axis.unitize()?);
    let cosine = a.dot(n);
    let zone = kernel.tolerances.zone_tol_3d;
    if cosine.abs() <= crate::math::EFF_ZERO {
        // Along the axis: the axis's direction in the plane, and the way across it there.
        let along = (a - (n * cosine)).unitize()?;
        let across = along.cross(n).unitize()?;
        let d = axis_point.distance_along(plane.point, n);
        if d.abs() > radius + zone {
            return Ok(None);
        }
        let foot = axis_point - (n * d);
        let lines: Vec<Line3> = if d.abs() >= radius - zone {
            vec![Line3 {
                point: foot,
                direction: along,
            }]
        } else {
            // √(r² − d²) as r·√((1 − q)(1 + q)), q = d / r in (−1, 1): no square of r to
            // overflow.
            let q = d / radius;
            let half = radius * ((1.0 - q) * (1.0 + q)).sqrt();
            [half, -half]
                .into_iter()
                .map(|s| Line3 {
                    point: foot + (across * s),
                    direction: along,
                })
                .collect()
        };
        if !lines.iter().all(|l| finite(l.point)) {
            return Err(bad(
                "the lines the plane cuts the cylinder in cannot be placed in finite numbers",
            ));
        }
        return Ok(Some(PlaneCylinder::Lines(lines)));
    }
    // The axis meets the plane at the centre.
    let t = plane.point.distance_along(axis_point, n) / cosine;
    let centre = axis_point + (a * t);
    // The exact ellipse whatever the tilt: the minor semi-axis along a × n, the major across it.
    // Only when a × n has no direction to working precision (the plane square to the axis), any
    // direction in the plane will do, and the ellipse is the circle.
    let across = a.cross(n);
    let (minor, major, tilted) = if let Ok(m) = across.unitize() {
        (m * radius, n.cross(m) * (radius / cosine.abs()), true)
    } else {
        let other = if n.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let m = n.cross(other).unitize()?;
        (m * radius, n.cross(m) * radius, false)
    };
    if !(finite(centre) && finite(major)) {
        return Err(bad(
            "the plane crosses the cylinder too shallowly to place the ellipse",
        ));
    }
    // The centre as placed must lie on the plane: an axis given far from where it meets the plane
    // (the plane z = 1, the axis's point at z = −1e16) carries a travel that rounds away the
    // plane's own offset, and its centre would miss the plane (z = 0) while every number stays
    // finite.
    if centre.distance_along(plane.point, n).abs() > zone {
        return Err(bad(
            "the axis's point lies too far from the plane to place the centre on it in floating point",
        ));
    }
    // r·tan θ = r·(sin θ / cos θ), sin θ = |a × n| of the unit vectors: no square of the radius
    // to overflow (a square cut of any finite radius gives 0). Not tilted: 0 exactly.
    let spread = if tilted {
        radius * (across.length() / cosine.abs())
    } else {
        0.0
    };
    let square = spread <= zone;
    Ok(Some(PlaneCylinder::Ellipse {
        ellipse: Ellipse3 {
            centre,
            major,
            minor,
        },
        square,
        tilted,
    }))
}

/// A rational quadratic arc in a plane frame's coordinates: from `a` to `b` with the control
/// point `apex` weighted `w` (the ends weighted 1). A quarter of an ellipse is one exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conic2 {
    /// Its start.
    pub a: [f64; 2],
    /// Its control point.
    pub apex: [f64; 2],
    /// Its end.
    pub b: [f64; 2],
    /// The control point's weight.
    pub w: f64,
}

/// `ellipse` read in `frame` (dropped onto the frame's plane along its normal, when it lies in
/// another, which keeps an ellipse an ellipse) as its four quarters, exact rational quadratic
/// arcs, running counter-clockwise in the frame's coordinates: from the end of one semi-axis to
/// the next, the control point at the corner of the box the two span, weighted `cos 45°`. Two
/// semi-axes `U` and `V` that are conjugate (a circle's two radii at right angles, mapped by any
/// affine map) give the ellipse `c + U cos t + V sin t`, which those quarters are.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an ellipse or frame that is not finite, an ellipse that is a
/// segment or a point in the frame (its plane at right angles to the frame's), or one so small
/// for its distance from the frame's origin that its quarters' points, placed in the frame's
/// coordinates, no longer span it (the area they span off its own by more than a millionth).
pub fn ellipse_in_frame(frame: &Frame, ellipse: &Ellipse3) -> Result<[Conic2; 4]> {
    if !(finite(ellipse.centre) && finite(ellipse.major) && finite(ellipse.minor)) {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse must be finite",
        });
    }
    // Checks the frame, too.
    let c = in_frame(frame, ellipse.centre)?;
    // A vector's coordinates: its components along the frame's axes, read directly (adding it to
    // a distant origin first would round a short vector away).
    let read = |v: Vec3| [v.dot(frame.x), v.dot(frame.y)];
    let (u, mut v) = (read(ellipse.major), read(ellipse.minor));
    let turn = u[0] * v[1] - u[1] * v[0];
    let size = (u[0].abs() + u[1].abs()).max(v[0].abs() + v[1].abs());
    if !turn.is_finite() || turn.abs() <= size * size * 1e-12 {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse is edge-on to the frame's plane",
        });
    }
    // Counter-clockwise: the second semi-axis a quarter turn on from the first.
    if turn < 0.0 {
        v = [-v[0], -v[1]];
    }
    let at = |s: f64, t: f64, d: [f64; 2], e: [f64; 2]| {
        [c[0] + s * d[0] + t * e[0], c[1] + s * d[1] + t * e[1]]
    };
    let (e0, e1, e2, e3) = (
        at(1.0, 0.0, u, v),
        at(0.0, 1.0, u, v),
        at(-1.0, 0.0, u, v),
        at(0.0, -1.0, u, v),
    );
    // The points as placed: the semi-axes they span (half the way between opposite ends) must
    // still be the ellipse's. Far from the frame's origin, adding a short semi-axis to the centre
    // rounds it away (a unit circle about (2^54, 0): every end at x = 2^54), and the quarters
    // would be a point or a segment.
    let half = |p: [f64; 2], q: [f64; 2]| [0.5 * (p[0] - q[0]), 0.5 * (p[1] - q[1])];
    let (pu, pv) = (half(e0, e2), half(e1, e3));
    let placed = pu[0] * pv[1] - pu[1] * pv[0];
    if !(placed.is_finite() && (placed - turn.abs()).abs() <= turn.abs() * 1e-6) {
        return Err(SolidError::InvalidInput {
            operation: CONICS,
            reason: "the ellipse is too small for its distance from the frame's origin",
        });
    }
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = |a: [f64; 2], apex: [f64; 2], b: [f64; 2]| Conic2 { a, apex, b, w };
    Ok([
        quarter(e0, at(1.0, 1.0, u, v), e1),
        quarter(e1, at(-1.0, 1.0, u, v), e2),
        quarter(e2, at(-1.0, -1.0, u, v), e3),
        quarter(e3, at(1.0, -1.0, u, v), e0),
    ])
}

/// How far `point` lies from `plane` measured along `axis` (in the axis's units of length, signed:
/// positive where the plane lies ahead along the axis). `None` when the axis runs along the plane
/// within the angular tolerance.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point, plane or axis that is not finite, a normal or
/// axis of zero length, or a distance too large to represent.
pub fn along_axis_to_plane(
    kernel: &Kernel,
    plane: &OutwardPlane,
    point: Point3,
    axis: Vec3,
) -> Result<Option<f64>> {
    if !(finite(plane.point) && finite(plane.outward) && finite(point) && finite(axis)) {
        return Err(SolidError::InvalidInput {
            operation: ALONG,
            reason: "the plane, the point and the axis must be finite",
        });
    }
    let (n, a) = (plane.outward.unitize()?, axis.unitize()?);
    let cosine = a.dot(n);
    if cosine.abs() <= det::sin(kernel.tolerances.ang_tol_rad()) {
        return Ok(None);
    }
    let distance = plane.point.distance_along(point, n) / cosine;
    if !distance.is_finite() {
        return Err(SolidError::InvalidInput {
            operation: ALONG,
            reason: "the distance along the axis to the plane is too large to represent",
        });
    }
    Ok(Some(distance))
}

/// The farthest the whole circle `centre + radius·(cos t·x + sin t·y)` (`x` and `y` its frame's
/// unit axes, at right angles) lies from `plane`, exactly and with no sampling: with `n` the plane's
/// unit normal and `m` the circle's (`x × y`, unitized), a point of the circle lies
/// `n · (centre − p) + radius·(cos t (n · x̂) + sin t (n · ŷ))` from it, whose largest size over `t`
/// is `|n · (centre − p)| + radius·√(1 − (n · m)²)`. The root is taken as `|n × m|` (the sine of
/// the angle between the two planes), which is the same number without the cancellation of
/// `1 − (n · m)²` at a small tilt.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a plane, centre, axis or radius that is not finite, a
/// negative radius, a normal of zero length, axes with no normal (parallel or of zero length), or
/// a distance too large to represent.
pub fn circle_off_plane(
    plane: &OutwardPlane,
    centre: Point3,
    x: Vec3,
    y: Vec3,
    radius: f64,
) -> Result<f64> {
    let bad = |reason| SolidError::InvalidInput {
        operation: RIM,
        reason,
    };
    if !(finite(plane.point)
        && finite(plane.outward)
        && finite(centre)
        && finite(x)
        && finite(y)
        && radius.is_finite())
    {
        return Err(bad("the plane, the circle and its radius must be finite"));
    }
    if radius < 0.0 {
        return Err(bad("the radius must not be negative"));
    }
    let n = plane.outward.unitize()?;
    let m = x
        .cross(y)
        .unitize()
        .map_err(|_| bad("the circle's axes must span a plane"))?;
    let off = centre.distance_along(plane.point, n).abs() + radius * n.cross(m).length();
    if !off.is_finite() {
        return Err(bad(
            "the circle's distance from the plane is too large to represent",
        ));
    }
    Ok(off)
}

/// Whether the whole circle of [`circle_off_plane`] lies within `tol` of `plane`.
///
/// # Errors
/// Those of [`circle_off_plane`], and a tolerance that is not finite or is negative.
pub fn circle_on_plane(
    plane: &OutwardPlane,
    centre: Point3,
    x: Vec3,
    y: Vec3,
    radius: f64,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::InvalidInput {
            operation: RIM,
            reason: "the tolerance must be finite and not negative",
        });
    }
    Ok(circle_off_plane(plane, centre, x, y, radius)? <= tol)
}

/// `point` moved straight out from (or in toward) the axis through `axis_point` along `axis`
/// onto the cylinder of `radius` about it: the same place along the axis and the same angle
/// round it. The point moves only across the axis, by its radial offset `p − a ((p − o) · a)`
/// read from the point itself: no foot on the axis is rebuilt, so a reference point far along the
/// axis does not round the point's own place along it away.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point, axis or radius that is not finite, a radius that is
/// not positive, an axis of zero length, a point on the axis (no way out from it), or a result
/// that cannot be placed in finite numbers.
pub fn onto_cylinder(axis_point: Point3, axis: Vec3, radius: f64, point: Point3) -> Result<Point3> {
    let bad = |reason| SolidError::InvalidInput {
        operation: ONTO,
        reason,
    };
    if !(finite(axis_point) && finite(axis) && finite(point) && radius.is_finite()) {
        return Err(bad("the point, the axis and the radius must be finite"));
    }
    if radius <= 0.0 {
        return Err(bad("the radius must be positive"));
    }
    let a = axis.unitize()?;
    let rel = point - axis_point;
    let radial = rel - (a * rel.dot(a));
    let out = radial
        .unitize()
        .map_err(|_| bad("the point lies on the axis"))?;
    let moved = point + (out * (radius - radial.length()));
    if !finite(moved) {
        return Err(bad("the point moved onto the cylinder is not finite"));
    }
    Ok(moved)
}

/// A circle a flat sheet is joined to a round wall on, read in the flat sheet's frame: its
/// centre (on the wall's axis), the joint's radius (the wall's halfway radius), and the round
/// wall's inner and outer radii.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointCircle {
    /// The centre, on the round wall's axis.
    pub centre: Point2,
    /// The joint's radius: the round wall's halfway radius.
    pub radius: f64,
    /// The round wall's inner radius.
    pub inner: f64,
    /// The round wall's outer radius.
    pub outer: f64,
}

/// The regions a circle joint is made with ([`circle_joint_bands`]), each about the circle's
/// centre, in the flat sheet's frame.
#[derive(Debug, Clone, PartialEq)]
pub struct JointBands {
    /// The disc of the round wall's outer radius: a plate the wall stands on closes its sheet
    /// over it (the wall's foot is the joint's).
    pub outer_disc: Region2,
    /// The disc of the joint's radius: what that plate's sheet leaves open.
    pub joint_disc: Region2,
    /// The disc of the wall's inner radius: what the floor of a bore keeps of its sheet.
    pub inner_disc: Region2,
    /// The ring from the inner radius out to the joint's: what the floor's sheet gains (its own
    /// holes stay open).
    pub rim: Region2,
    /// The ring from the inner radius to the outer (the wall's foot): what the floor of a bore
    /// takes away from its sheet before it gains the rim, so the sheet's other parts are kept.
    pub foot: Region2,
    /// The ring just outside the wall, as wide as the wall is thick: a plate reaches all the way
    /// round the wall when its sheet covers all of it.
    pub outside: Region2,
    /// The band just inside the bore, as wide as the wall is thick (the whole disc of the inner
    /// radius when the bore is narrower): a floor reaches all the way round when its sheet covers
    /// all of it.
    pub inside: Region2,
}

/// How much of a band a sheet covers ([`band_coverage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// None of it.
    Clear,
    /// Some of it, not all.
    Part,
    /// All of it.
    Whole,
}

/// The full circle of `r` about `c`, one counter-clockwise arc from angle 0.
fn circle_loop(c: Point2, r: f64) -> Loop2 {
    Loop2 {
        segs: vec![Seg2::Arc {
            center: c,
            radius: r,
            start: 0.0,
            sweep: TAU,
        }],
    }
}

/// The regions circle joint `c` is made with: the discs of the wall's outer radius, of the
/// joint's and of the wall's inner radius, the rings from the inner radius to the joint's and to
/// the outer radius, the ring a wall thickness wide just outside the wall and the band a wall thickness wide just inside
/// the bore. Circles are exact full arcs; holes run clockwise.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a circle that is not finite, radii not ordered `0 < inner ≤
/// radius ≤ outer` with `inner < outer`, or a band too wide to represent.
pub fn circle_joint_bands(c: &JointCircle) -> Result<JointBands> {
    let bad = |reason| SolidError::InvalidInput {
        operation: BANDS,
        reason,
    };
    if !(c.centre.x.is_finite()
        && c.centre.y.is_finite()
        && c.radius.is_finite()
        && c.inner.is_finite()
        && c.outer.is_finite())
    {
        return Err(bad("the circle must be finite"));
    }
    if c.inner <= 0.0 || c.radius < c.inner || c.outer < c.radius || c.outer <= c.inner {
        return Err(bad(
            "the radii must run 0 < inner <= radius <= outer, inner < outer",
        ));
    }
    let width = c.outer - c.inner;
    let beyond = c.outer + width;
    if !beyond.is_finite() {
        return Err(bad("the band outside the wall is too wide to represent"));
    }
    let disc = |r: f64| Region2 {
        outer: circle_loop(c.centre, r),
        holes: Vec::new(),
    };
    let ring = |from: f64, to: f64| Region2 {
        outer: circle_loop(c.centre, to),
        holes: vec![circle_loop(c.centre, from).reversed()],
    };
    Ok(JointBands {
        outer_disc: disc(c.outer),
        joint_disc: disc(c.radius),
        inner_disc: disc(c.inner),
        rim: ring(c.inner, c.radius),
        foot: ring(c.inner, c.outer),
        outside: ring(c.outer, beyond),
        inside: if c.inner > width {
            ring(c.inner - width, c.inner)
        } else {
            disc(c.inner)
        },
    })
}

/// The area `regions` cover: each region's outer loop's area less its holes', summed (loops
/// read whichever way they run).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a malformed segment.
pub fn regions_area(regions: &[Region2]) -> Result<f64> {
    Ok(regions_area_bounded(regions)?.value)
}

/// [`regions_area`] with a proved bound on its rounding: each loop's own bound, and the sum's,
/// `gamma(k + 1)` times the sum of the loops' sizes for `k` loops (Higham §3.1).
fn regions_area_bounded(regions: &[Region2]) -> Result<Area> {
    let mut value = 0.0;
    let mut bound = 0.0;
    let mut size = 0.0;
    let mut terms = 0;
    for r in regions {
        for (i, lp) in r.loops().enumerate() {
            let a = lp.signed_area()?;
            let v = a.value.abs();
            value += if i == 0 { v } else { -v };
            bound += a.bound;
            size += v;
            terms += 1;
        }
    }
    Ok(Area {
        value,
        bound: bound + gamma(terms + 1) * size,
    })
}

/// A length a segment does not exceed: a line's and an arc's own (`|r · sweep|`), a Bézier's or
/// a conic's control polygon (the curve lies in the polygon's convex hull, so is no longer).
fn length_at_most(s: &Seg2) -> f64 {
    match s {
        Seg2::Line { a, b } => a.distance(*b),
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
        Seg2::Cubic { p0, p1, p2, p3 } => p0.distance(*p1) + p1.distance(*p2) + p2.distance(*p3),
        Seg2::Conic { a, apex, b, .. } => a.distance(*apex) + apex.distance(*b),
        Seg2::Bezier { n, p } => {
            let used = usize::from(*n) + 1;
            p.iter()
                .take(used)
                .zip(p.iter().skip(1).take(used.saturating_sub(1)))
                .map(|(x, y)| x.distance(*y))
                .sum()
        }
    }
}

/// How much of `band` a sheet covers, from `touched`, what of the sheet lies in the band (the
/// two intersected): [`Coverage::Clear`] for an area of at most `tol²` (`tol` a length),
/// [`Coverage::Whole`] when it falls short of the band's area by at most `tol` times the band's
/// perimeter (outer loop and holes) plus the two areas' proved rounding bounds, else
/// [`Coverage::Part`]. The allowance is the most a sheet whose edges lie within `tol` of the
/// band's edges can leave uncovered: a strip `tol` wide along every edge of the band.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `tol` that is not finite or is negative, a malformed
/// segment, or a band whose allowance is not finite.
pub fn band_coverage(touched: &[Region2], band: &Region2, tol: f64) -> Result<Coverage> {
    let bad = |reason| SolidError::InvalidInput {
        operation: COVER,
        reason,
    };
    if !tol.is_finite() || tol < 0.0 {
        return Err(bad("the tolerance must be finite and not negative"));
    }
    let touched = regions_area_bounded(touched)?;
    if touched.value <= tol * tol {
        return Ok(Coverage::Clear);
    }
    let whole = regions_area_bounded(std::slice::from_ref(band))?;
    let perimeter: f64 = band.loops().flat_map(|l| &l.segs).map(length_at_most).sum();
    let allowance = tol * perimeter + whole.bound + touched.bound;
    if !allowance.is_finite() {
        return Err(bad("the band's edge is too long to represent"));
    }
    Ok(if whole.value - touched.value <= allowance {
        Coverage::Whole
    } else {
        Coverage::Part
    })
}

/// The area `regions` cover when more than `tol²` (`tol` a length), else 0: what of a sheet is
/// still filled over openings once its joints are made.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `tol` that is not finite or is negative, or a malformed
/// segment.
pub fn area_left(regions: &[Region2], tol: f64) -> Result<f64> {
    if !tol.is_finite() || tol < 0.0 {
        return Err(SolidError::InvalidInput {
            operation: COVER,
            reason: "the tolerance must be finite and not negative",
        });
    }
    let left = regions_area(regions)?;
    Ok(if left > tol * tol { left } else { 0.0 })
}

const LINES: &str = "surface::mid_joint::joint_lines";
/// [`joint_lines`]'s refusal of a curved side it cannot follow.
const UNREAD_CURVE: SolidError = SolidError::InvalidInput {
    operation: LINES,
    reason: "a curved side of a sheet is malformed or takes too long to follow",
};
const ANGLE: &str = "surface::mid_joint::planes_angle";

/// The most sheets or meetings [`joint_lines`] reads (each meeting is matched against the lines
/// found so far, so the work grows with the square of the meetings).
pub const MAX_SHEETS: usize = 10_000;

/// A flat sheet as [`joint_lines`] reads it: its corners in order (an outline in one plane, as
/// [`move_side_onto_line`] leaves it), its curved sides, and the halfway plane it lies in.
#[derive(Debug, Clone, Copy)]
pub struct SheetOnPlane<'a> {
    /// The outline's corners, in order.
    pub corners: &'a [Point3],
    /// The sides that are curved; the others run straight from corner to corner.
    pub curves: &'a [CurvedSide],
    /// The halfway plane the sheet lies in.
    pub plane: OutwardPlane,
}

/// Where two walls' sheets were joined, or tried: the line their halfway planes meet in
/// ([`planes_meeting`]) and the sheets of both walls there (indices into the sheets given).
#[derive(Debug, Clone, PartialEq)]
pub struct Meeting {
    /// The line the two halfway planes meet in.
    pub line: Line3,
    /// The sheets of both walls, as indices into the sheets given.
    pub sheets: Vec<usize>,
}

/// How the walls on a joint line meet, read from the sides of the line their sheets lie on (a
/// wall is the sheets in one plane).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallsMeet {
    /// Two walls, each ending on the line: a corner (an L).
    Corner,
    /// Two walls, one ending on the line and one running on past it on both sides: a T (a rib
    /// standing on a floor).
    Tee,
    /// Two walls, each running on past the line on both sides: an X (two ribs crossing).
    Cross,
    /// Three walls or more on the line.
    Star,
}

/// Sheets that meet on one joint line ([`joint_lines`]).
#[derive(Debug, Clone, PartialEq)]
pub struct JointLine {
    /// The sheets on the line, as indices into the sheets given, in increasing order.
    pub sheets: Vec<usize>,
    /// The line's two ends: where the stretch on which the same walls meet the same way, at
    /// least two of them and one sheet's edge on it all along, starts and ends; the first at
    /// the start of the line's direction.
    pub ends: [Point3; 2],
    /// How the walls meet on it.
    pub meet: WallsMeet,
}

/// The angle between two planes ([`planes_angle`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanesAngle {
    /// The angle between the planes, radians, from 0 to a right angle.
    pub angle: f64,
    /// Whether they are square to each other: at a right angle within the angular tolerance.
    pub square: bool,
    /// Whether they are parallel to the kernel's precision: the angle effectively zero
    /// ([`crate::math::EFF_ZERO_RAD`]), not a slight kink.
    pub parallel: bool,
}

/// The unit direction of `v`, however long it is: scaled by its largest coordinate before it is
/// squared ([`Vec3::length_and_unit`]), so a finite vector too long to square (a normal of
/// `1e200`) keeps its direction instead of rounding to zero. `reason` refuses the zero vector.
fn direction(v: Vec3, operation: &'static str, reason: &'static str) -> Result<Vec3> {
    v.length_and_unit()
        .map(|(_, unit)| unit)
        .ok_or(SolidError::InvalidInput { operation, reason })
}

/// The angle between planes `a` and `b`, from 0 (parallel) to a right angle, and whether they
/// are square to each other within the angular tolerance ([`Tolerances::ang_tol_rad`]). A normal
/// of any finite length other than zero gives its direction.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a normal that is not finite or of zero length.
///
/// [`Tolerances::ang_tol_rad`]: crate::kernel::Tolerances::ang_tol_rad
pub fn planes_angle(kernel: &Kernel, a: &OutwardPlane, b: &OutwardPlane) -> Result<PlanesAngle> {
    if !(finite(a.outward) && finite(b.outward)) {
        return Err(SolidError::InvalidInput {
            operation: ANGLE,
            reason: "a plane's normal must be finite",
        });
    }
    let zero = "a plane's normal has zero length";
    let (ua, ub) = (
        direction(a.outward, ANGLE, zero)?,
        direction(b.outward, ANGLE, zero)?,
    );
    let between = ua.angle_between(ub)?;
    let angle = if between > crate::math::PI * 0.5 {
        crate::math::PI - between
    } else {
        between
    };
    let square = ua.dot(ub).abs() <= det::sin(kernel.tolerances.ang_tol_rad());
    let parallel = angle <= crate::math::EFF_ZERO_RAD;
    Ok(PlanesAngle {
        angle,
        square,
        parallel,
    })
}

/// An edge of a sheet lying on a joint line: how far along the line its two ends lie, and the
/// direction into the sheet from it (in the sheet's plane, square to the edge).
#[derive(Debug, Clone, Copy)]
struct OnLine {
    from: f64,
    to: f64,
    inward: Vec3,
}

/// A sheet read against one joint line: its unit normal, its edges on the line, and the stretches
/// of the line inside it (where the line crosses its interior), each as distances along the line.
struct Reading {
    normal: Vec3,
    edges: Vec<OnLine>,
    inside: Vec<(f64, f64)>,
}

/// Sheet `s` read against the line through `point` along the unit `along`; `None` when the line
/// does not lie in the sheet's plane, or the sheet has no area (its corners all on one line).
fn read_sheet(
    s: &SheetOnPlane,
    point: Point3,
    along: Vec3,
    zone: f64,
    sine: f64,
) -> Result<Option<Reading>> {
    let normal = direction(
        s.plane.outward,
        LINES,
        "a sheet's plane has a normal of zero length",
    )?;
    if normal.dot(along).abs() > sine || point.distance_along(s.plane.point, normal).abs() > zone {
        return Ok(None);
    }
    let count = s.corners.len();
    let corner = |i: usize| {
        i.checked_rem(count)
            .and_then(|j| s.corners.get(j))
            .copied()
            .ok_or(SolidError::InvalidInput {
                operation: LINES,
                reason: "a sheet has three corners or more",
            })
    };
    // The polygon's own turn (Newell's normal): its interior lies to the left of each edge seen
    // from the side this points to. Summed about the first corner, not the origin: far from the
    // origin each corner's cross product is huge and their sum, twice the area, rounds away (a
    // unit square at (2^30, 2^30) sums to 0).
    let first = corner(0)?;
    let mut turn = Vec3::new(0.0, 0.0, 0.0);
    for i in 0..count {
        turn += (corner(i)? - first).cross(corner(i + 1)? - first);
    }
    let mut sense = turn.dot(normal);
    // A curved side sweeps more or less than its chord: twice the area between the two.
    for c in s.curves {
        let chord = Seg2::Line {
            a: c.curve.start(),
            b: c.curve.end(),
        };
        let (Some((curve, _)), Some((straight, _))) = (c.curve.area_term(), chord.area_term())
        else {
            return Err(UNREAD_CURVE);
        };
        let turned = c.frame.x.cross(c.frame.y).dot(normal);
        sense += 2.0 * (curve - straight) * turned;
    }
    if sense.abs() <= zone * zone {
        return Ok(None);
    }
    let sense = if sense > 0.0 { 1.0 } else { -1.0 };
    let across = normal.cross(along);
    let off_line = |p: Point3| ((p - point).cross(along)).length();
    let mut edges = Vec::new();
    let mut crossings = Vec::new();
    for i in 0..count {
        let (a, b) = (corner(i)?, corner(i + 1)?);
        // A curved side is never an edge on the line; where it crosses the line is read along it,
        // by the same rule as below: an end within the zone counts with the side below, and the
        // curve crosses there. Between its ends it crosses midway from where it was last clear of
        // the line to where it next is on the other side, the same place read from either side.
        if let Some(curved) = s.curves.iter().find(|c| c.side == i) {
            let run = stretches(curved, point, along, across, zone).ok_or(UNREAD_CURVE)?;
            let above = |p: Point3| p.distance_along(point, across) > zone;
            let mut was = above(a);
            let start = a.distance_along(point, along);
            let mut left = (off_line(a) > zone).then_some(start);
            for r in run.iter().filter(|r| r.band != Band::On) {
                let now = r.band == Band::Above;
                if now != was {
                    crossings.push(left.map_or(start, |l| 0.5 * (l + r.from)));
                }
                was = now;
                left = Some(r.to);
            }
            if above(b) != was {
                crossings.push(b.distance_along(point, along));
            }
            continue;
        }
        if off_line(a) <= zone && off_line(b) <= zone {
            if (b - a).length() > zone {
                edges.push(OnLine {
                    from: a.distance_along(point, along),
                    to: b.distance_along(point, along),
                    inward: normal.cross(b - a) * sense,
                });
            }
            continue;
        }
        // Where the edge crosses the line, read on the side each end lies: an end within the
        // zone tolerance of the line is on it, and counts with the side below it, so a corner the
        // line touches is crossed twice or not, and the ends of an edge on the line (skipped
        // above) lie on one side. Every corner then has one side, and a closed outline changes
        // side an even number of times.
        let on_line = |h: f64| if h.abs() <= zone { 0.0 } else { h };
        let (ha, hb) = (
            on_line(a.distance_along(point, across)),
            on_line(b.distance_along(point, across)),
        );
        if (ha > 0.0) != (hb > 0.0) {
            let t = ha / (ha - hb);
            let at = a + ((b - a) * t);
            crossings.push(at.distance_along(point, along));
        }
    }
    if crossings.len() % 2 != 0 {
        return Err(SolidError::InvalidInput {
            operation: LINES,
            reason: "a sheet's outline crosses the line an odd number of times",
        });
    }
    crossings.sort_by(f64::total_cmp);
    let inside = crossings
        .chunks_exact(2)
        .filter_map(|c| match c {
            [x, y] => Some((*x, *y)),
            _ => None,
        })
        .collect();
    Ok(Some(Reading {
        normal,
        edges,
        inside,
    }))
}

/// A wall on a stretch of a joint line: a unit normal of its plane, a point of it, and whether
/// its sheets there lie on the line's plus and minus sides (square to the line, in the wall's
/// plane, the sides read from `normal`).
#[derive(Debug, Clone, Copy)]
struct WallOn {
    normal: Vec3,
    point: Point3,
    plus: bool,
    minus: bool,
}

impl WallOn {
    /// Whether the plane through `point` with the unit normal `normal` is this wall's, within
    /// the angular (`sine`) and zone tolerances.
    fn holds(&self, normal: Vec3, point: Point3, zone: f64, sine: f64) -> bool {
        self.normal.cross(normal).length() <= sine
            && point.distance_along(self.point, self.normal).abs() <= zone
    }

    /// Whether the wall runs on past the line on both sides.
    fn through(&self) -> bool {
        self.plus && self.minus
    }
}

/// A stretch `[lo, hi]` of a joint line (distances along it) with the same walls on it all
/// along: the sheets on it and how the walls meet.
struct Piece {
    lo: f64,
    hi: f64,
    walls: Vec<WallOn>,
    sheets: Vec<usize>,
    meet: WallsMeet,
}

/// Whether `a` and `b` are the same walls, each ending on the line or running on past it alike:
/// the walls of `a` matched one to one with those of `b` (a matching that pairs them all, found
/// by augmenting paths). Matching each wall of `a` to any wall of `b` is not enough: within the
/// angular tolerance one wall (0.4 degrees about the line) can hold two that do not hold each
/// other (0 and 0.8 degrees), and the other wall of `b` then matches nothing.
fn same_walls(a: &[WallOn], b: &[WallOn], zone: f64, sine: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let fits = |i: usize, j: usize| match (a.get(i), b.get(j)) {
        (Some(w), Some(v)) => v.holds(w.normal, w.point, zone, sine) && v.through() == w.through(),
        _ => false,
    };
    // The wall of `a` each wall of `b` is matched to, and the other way round.
    let mut of_b: Vec<Option<usize>> = vec![None; b.len()];
    let mut of_a: Vec<Option<usize>> = vec![None; a.len()];
    for start in 0..a.len() {
        // Search breadth first from `start` along walls of `b` it fits and the walls of `a` they
        // are matched to, for a wall of `b` not matched yet; `came` is the wall of `a` each wall
        // of `b` was reached from.
        let mut came: Vec<Option<usize>> = vec![None; b.len()];
        let mut queue = VecDeque::from([start]);
        let mut free = None;
        'search: while let Some(i) = queue.pop_front() {
            for (j, from) in came.iter_mut().enumerate() {
                if from.is_some() || !fits(i, j) {
                    continue;
                }
                *from = Some(i);
                if let Some(k) = of_b.get(j).copied().flatten() {
                    queue.push_back(k);
                } else {
                    free = Some(j);
                    break 'search;
                }
            }
        }
        // No wall of `b` is left for `start`: no matching pairs them all.
        let Some(mut j) = free else { return false };
        // The path back to `start`, each wall of `b` on it matched to the wall of `a` it was
        // reached from, which gives up the one it had.
        loop {
            let Some(i) = came.get(j).copied().flatten() else {
                return false;
            };
            let before = of_a.get(i).copied().flatten();
            if let (Some(x), Some(y)) = (of_b.get_mut(j), of_a.get_mut(i)) {
                *x = Some(i);
                *y = Some(j);
            }
            match before {
                Some(k) if i != start => j = k,
                _ => break,
            }
        }
    }
    true
}

/// The stretch `[lo, hi]` of the line through `point` along the unit `along`, read from the
/// sheets `read`, no edge on the line or stretch inside a sheet starting or ending within it:
/// the sheets with an edge all along it, or whose interior the line crosses all along it,
/// grouped into walls. `None` when no sheet has an edge there (no joint was made on it) or fewer
/// than two walls are on it.
fn piece(
    sheets: &[SheetOnPlane],
    read: &[(usize, Reading)],
    point: Point3,
    along: Vec3,
    (lo, hi): (f64, f64),
    zone: f64,
    sine: f64,
) -> Option<Piece> {
    let mid = (lo + hi) * 0.5;
    let covers = |a: f64, b: f64| a.min(b) < mid && mid < a.max(b);
    let mut walls: Vec<WallOn> = Vec::new();
    let mut on: Vec<usize> = Vec::new();
    let mut edged = false;
    for (i, r) in read {
        let edges: Vec<&OnLine> = r.edges.iter().filter(|e| covers(e.from, e.to)).collect();
        let through = edges.is_empty() && r.inside.iter().any(|(a, b)| covers(*a, *b));
        if edges.is_empty() && !through {
            continue;
        }
        edged |= !edges.is_empty();
        let plane_point = sheets.get(*i).map_or(point, |s| s.plane.point);
        let at = if let Some(w) = walls
            .iter()
            .position(|w| w.holds(r.normal, plane_point, zone, sine))
        {
            w
        } else {
            walls.push(WallOn {
                normal: r.normal,
                point: plane_point,
                plus: false,
                minus: false,
            });
            walls.len() - 1
        };
        let Some(wall) = walls.get_mut(at) else {
            continue;
        };
        let across = wall.normal.cross(along);
        if through {
            wall.plus = true;
            wall.minus = true;
        }
        for e in edges {
            if e.inward.dot(across) > 0.0 {
                wall.plus = true;
            } else {
                wall.minus = true;
            }
        }
        on.push(*i);
    }
    if !edged {
        return None;
    }
    let meet = match walls.as_slice() {
        [a, b] => match (a.through(), b.through()) {
            (false, false) => WallsMeet::Corner,
            (true, true) => WallsMeet::Cross,
            _ => WallsMeet::Tee,
        },
        [] | [_] => return None,
        _ => WallsMeet::Star,
    };
    Some(Piece {
        lo,
        hi,
        walls,
        sheets: on,
        meet,
    })
}

/// Whether [`joint_lines`] takes this many: sheets with `corners` corners each, and meetings
/// naming `named` sheets each. A caller that copies its sheets and meetings into the kernel's
/// types checks this first, before it copies anything.
///
/// # Errors
/// [`SolidError::InvalidInput`] for more than [`MAX_SHEETS`] sheets or meetings, a sheet with
/// fewer than three or more than [`MAX_CORNERS`] corners, or a meeting naming more sheets than
/// are given.
pub fn joint_lines_counts(
    corners: impl ExactSizeIterator<Item = usize>,
    named: impl ExactSizeIterator<Item = usize>,
) -> Result<()> {
    let bad = |reason| SolidError::InvalidInput {
        operation: LINES,
        reason,
    };
    let sheets = corners.len();
    if sheets > MAX_SHEETS || named.len() > MAX_SHEETS {
        return Err(bad("too many sheets or meetings"));
    }
    for count in corners {
        if !(3..=MAX_CORNERS).contains(&count) {
            return Err(bad("a sheet has three corners or more, and not too many"));
        }
    }
    for count in named {
        if count > sheets {
            return Err(bad(
                "a meeting names more sheets than are given, or a sheet past them",
            ));
        }
    }
    Ok(())
}

/// The joint lines `meetings` make among `sheets`: meetings on one line (within the angular
/// tolerance, and within the zone tolerance all along the stretch their sheets reach) are read
/// together. The line is cut wherever a sheet's edge on it, or a
/// stretch of it inside a sheet, starts or ends (cuts within the zone tolerance after one kept
/// are that one, and each edge and stretch inside a sheet is read from the cuts its ends were
/// merged into), and each stretch between two cuts is read on its own. A sheet is on a stretch when one of its edges lies all along it (the sheet ends
/// there, on the side its interior lies), or when the line crosses its interior all along it
/// (the sheet runs on past it on both sides: a floor a rib's edge was moved onto). Sheets in one
/// plane are one wall; how the walls meet is read from the sides of the line they lie on
/// ([`WallsMeet`]). A stretch where no sheet has an edge (no joint was made there), or with
/// fewer than two walls on it (a sheet moved onto a line the other wall's sheet does not reach,
/// or past the end of the other wall), is no joint and is left out. Neighbouring stretches with
/// the same walls, meeting the same way, are one joint line (a floor split where a rib crosses
/// it, along the other rib).
///
/// # Errors
/// [`SolidError::InvalidInput`] for more than [`MAX_SHEETS`] sheets or meetings, a meeting
/// naming more sheets than are given or a sheet past them, a sheet with fewer than three or more
/// than [`MAX_CORNERS`] corners, a corner, plane or line that is not finite, a curved side past
/// a sheet's corners or that cannot be followed beside a line, or a normal or
/// direction of zero length (every sheet's normal, whether a meeting names it or not).
/// [`SolidError::Cancelled`] when the kernel's cancel token is set before it starts or while it
/// checks or reads.
pub fn joint_lines(
    kernel: &Kernel,
    sheets: &[SheetOnPlane],
    meetings: &[Meeting],
) -> Result<Vec<JointLine>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: LINES,
        reason,
    };
    // Polled before anything is read, and once for each sheet and meeting checked: checking
    // every corner of many large sheets is long work of its own.
    kernel.check_cancelled(LINES)?;
    joint_lines_counts(
        sheets.iter().map(|s| s.corners.len()),
        meetings.iter().map(|m| m.sheets.len()),
    )?;
    for s in sheets {
        kernel.check_cancelled(LINES)?;
        if !(s.corners.iter().all(|p| finite(*p))
            && finite(s.plane.point)
            && finite(s.plane.outward))
        {
            return Err(bad("corners and planes must be finite"));
        }
        if s.curves.iter().any(|c| c.side >= s.corners.len()) {
            return Err(bad("a curved side past a sheet's corners"));
        }
        direction(
            s.plane.outward,
            LINES,
            "a sheet's plane has a normal of zero length",
        )?;
    }
    for m in meetings {
        kernel.check_cancelled(LINES)?;
        if !(finite(m.line.point) && finite(m.line.direction)) {
            return Err(bad("a line must be finite"));
        }
        if m.sheets.iter().any(|i| *i >= sheets.len()) {
            return Err(bad(
                "a meeting names more sheets than are given, or a sheet past them",
            ));
        }
    }
    let zone = kernel.tolerances.zone_tol_3d;
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    // The meetings on one line, read together: the line (a point and its unit direction) and the
    // sheets of every meeting on it. A meeting joins a line found before when the two run within
    // the angular tolerance and the meeting's line stays within the zone tolerance of it all along
    // the stretch the meeting's sheets reach (the distance from a line of a point moving along
    // another is largest at the ends of the stretch): two lines through one point a fraction of a
    // degree apart drift apart along it, and each is read on its own.
    let mut lines: Vec<(Point3, Vec3, Vec<usize>)> = Vec::new();
    for m in meetings {
        kernel.check_cancelled(LINES)?;
        let along = direction(
            m.line.direction,
            LINES,
            "a line's direction has zero length",
        )?;
        let (lo, hi) = m
            .sheets
            .iter()
            .filter_map(|i| sheets.get(*i))
            .flat_map(|s| s.corners.iter())
            .map(|c| c.distance_along(m.line.point, along))
            .fold((0.0_f64, 0.0_f64), |(lo, hi), t| (lo.min(t), hi.max(t)));
        let reach = [m.line.point + (along * lo), m.line.point + (along * hi)];
        let same = lines.iter_mut().find(|(p, d, _)| {
            along.cross(*d).length() <= sine
                && reach.iter().all(|q| (*q - *p).cross(*d).length() <= zone)
        });
        match same {
            Some((_, _, on)) => on.extend_from_slice(&m.sheets),
            None => lines.push((m.line.point, along, m.sheets.clone())),
        }
    }
    let mut out = Vec::new();
    for (point, along, mut candidates) in lines {
        kernel.check_cancelled(LINES)?;
        candidates.sort_unstable();
        candidates.dedup();
        let mut read: Vec<(usize, Reading)> = Vec::new();
        for i in candidates {
            let Some(s) = sheets.get(i) else { continue };
            if let Some(r) = read_sheet(s, point, along, zone, sine)? {
                read.push((i, r));
            }
        }
        // Every place along the line where a sheet's edge on it, or a stretch of the line inside
        // a sheet, starts or ends (within the zone tolerance, one place): between two of them
        // the same sheets lie on the line all along.
        let mut cuts: Vec<f64> = read
            .iter()
            .flat_map(|(_, r)| {
                r.edges
                    .iter()
                    .flat_map(|e| [e.from, e.to])
                    .chain(r.inside.iter().flat_map(|(a, b)| [*a, *b]))
            })
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|later, kept| *later - *kept <= zone);
        // Every edge and stretch inside a sheet then starts and ends at the place it was merged
        // into: the last cut kept at or before it, no more than the zone tolerance back. Read
        // with their own ends, a stretch could lie strictly inside no stretch between the cuts
        // kept and be lost, longer than the tolerance though it is (cuts at 0, 1, 2, 2.5 and 10
        // with a tolerance of 1 keep 0, 2 and 10, and an edge from 1 to 2.5 covers the middle of
        // neither [0, 2] nor [2, 10]). Moved, it covers [0, 2]. An edge or stretch longer than the
        // tolerance never shrinks to nothing: its two ends are more than the tolerance apart, so
        // they cannot both be within it of one kept cut at or before them.
        let snap = |t: f64| {
            cuts.partition_point(|c| *c <= t)
                .checked_sub(1)
                .and_then(|i| cuts.get(i))
                .copied()
                .unwrap_or(t)
        };
        for (_, r) in &mut read {
            for e in &mut r.edges {
                (e.from, e.to) = (snap(e.from), snap(e.to));
            }
            for (a, b) in &mut r.inside {
                (*a, *b) = (snap(*a), snap(*b));
            }
        }
        // Each stretch read on its own; neighbours with the same walls, meeting the same way, are
        // one joint line.
        let mut pieces: Vec<Piece> = Vec::new();
        for w in cuts.windows(2) {
            kernel.check_cancelled(LINES)?;
            let [lo, hi] = w else { continue };
            let Some(p) = piece(sheets, &read, point, along, (*lo, *hi), zone, sine) else {
                continue;
            };
            match pieces.last_mut() {
                Some(last)
                    if p.lo <= last.hi + zone
                        && last.meet == p.meet
                        && same_walls(&last.walls, &p.walls, zone, sine) =>
                {
                    last.hi = p.hi;
                    last.sheets.extend(p.sheets);
                }
                _ => pieces.push(p),
            }
        }
        for mut p in pieces {
            p.sheets.sort_unstable();
            p.sheets.dedup();
            out.push(JointLine {
                sheets: p.sheets,
                ends: [point + (along * p.lo), point + (along * p.hi)],
                meet: p.meet,
            });
        }
    }
    Ok(out)
}

const ROOT_FILLET: &str = "surface::mid_joint::root_fillet";
const FILLET_END_PLANES: &str = "surface::mid_joint::fillet_end_planes";
const FILLET_WEDGE: &str = "surface::mid_joint::fillet_wedge_holds";
const FILLET_WEDGE_INTERIOR: &str = "surface::mid_joint::fillet_wedge_interior";
const SHARP_EDGE_MEETS_JOINT: &str = "surface::mid_joint::sharp_edge_meets_joint";

/// The concave corner volume bounded by two planar walls (`q_a`/`n_a`, `q_b`/`n_b`), the two
/// planes perpendicular to them through the fillet cylinder's axis (`v_a`, `v_b`), the concave
/// fillet cylinder of `radius` about `(axis_point, axis)`, the axial span `[t_min, t_max]`, and
/// any oblique planar end trims (`end_lo`, `end_hi`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilletWedge {
    /// A point on the fillet cylinder's axis (rebased near the tangent edges).
    pub axis_point: Point3,
    /// The fillet cylinder's unit axis direction.
    pub axis: Vec3,
    /// The fillet cylinder's radius (positive).
    pub radius: f64,
    /// Foot of the cylinder axis on plane A's tangent generatrix.
    pub q_a: Point3,
    /// Unit outward normal of plane A.
    pub n_a: Vec3,
    /// Unit direction in plane A from `q_a` toward the sharp root corner.
    pub v_a: Vec3,
    /// Foot of the cylinder axis on plane B's tangent generatrix.
    pub q_b: Point3,
    /// Unit outward normal of plane B.
    pub n_b: Vec3,
    /// Unit direction in plane B from `q_b` toward the sharp root corner.
    pub v_b: Vec3,
    /// Start of the fillet's axial span along `axis` from `axis_point`.
    pub t_min: f64,
    /// End of the fillet's axial span along `axis` from `axis_point`.
    pub t_max: f64,
    /// Optional outward end trim plane at the low end (`p · n <= point · n + slack`).
    pub end_lo: Option<OutwardPlane>,
    /// Optional outward end trim plane at the high end (`p · n <= point · n + slack`).
    pub end_hi: Option<OutwardPlane>,
}

/// The closed-form sharp-corner reconstruction of a concave cylindrical root fillet meeting two
/// planar faces tangentially along straight edges ([`root_fillet`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RootFillet {
    /// The virtual sharp root edge along the intersection of the two planes.
    pub sharp_edge: [Point3; 2],
    /// The planar extension strip on face A from its tangent edge to `sharp_edge` (four corners
    /// in order).
    pub strip_a: [Point3; 4],
    /// The planar extension strip on face B from its tangent edge to `sharp_edge` (four corners
    /// in order).
    pub strip_b: [Point3; 4],
    /// A point strictly inside `strip_a`, halfway across it along the overlap span.
    pub probe_a: Point3,
    /// A point strictly inside `strip_b`, halfway across it along the overlap span.
    pub probe_b: Point3,
    /// The point on `sharp_edge` halfway along the overlap span.
    pub probe_corner: Point3,
    /// Distance from each tangent edge to the sharp root line (`r · √((1 − c) / (1 + c))`).
    pub setback: f64,
    /// The three directed span rays along the reconstructed bridge (sharp root edge, strip A
    /// midline, strip B midline), each paired with its segment length, for ray-clearance checks.
    pub span_rays: [(Line3, f64); 3],
    /// The closed-form corner volume behind the fillet for rim-point membership tests.
    pub wedge: FilletWedge,
}

/// Projects `edge`'s two endpoints onto the line through `q` along the unit `u`, returning the
/// ordered axial interval `[lo, hi]` when both endpoints lie within `accept` of the line and the
/// edge is longer than `accept`.
fn tangent_edge_span(edge: [Point3; 2], q: Point3, u: Vec3, accept: f64) -> Option<[f64; 2]> {
    let [p0, p1] = edge;
    let t0 = p0.distance_along(q, u);
    let t1 = p1.distance_along(q, u);
    if (p0 - (q + (u * t0))).length() > accept || (p1 - (q + (u * t1))).length() > accept {
        return None;
    }
    let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    (hi - lo > accept).then_some([lo, hi])
}

/// Checks whether a cylindrical face `cylinder` is a concave root fillet meeting planar faces
/// `plane_a` (along straight edge `edge_a`) and `plane_b` (along straight edge `edge_b`)
/// tangentially, and if so returns its sharp root edge, the two extension strips carrying each
/// face up to that line, interior probe points for solid-material checks, and the fillet wedge.
///
/// `end_planes` supplies optional outward planar end trims at the fillet's two ends (in either
/// order). Where an end plane contains both tangent endpoints and faces outward from that end, it
/// determines the sharp endpoint and clips both strips to that plane; otherwise, only a square end
/// (matching axial coordinates within `tol` / zone tolerance) is accepted.
///
/// `Ok(None)` is an answer, not a failure: the cylinder is convex (material toward its axis), not
/// tangent to both planes across the full edge span within `tol` (or the kernel's zone tolerance),
/// the planes are parallel or antiparallel within the angular tolerance, either edge lies off its
/// tangent generatrix, or either end cannot be established.
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs, a non-positive radius, a negative
/// tolerance, or a zero-length axis or normal.
#[allow(clippy::too_many_arguments)]
pub fn root_fillet(
    kernel: &Kernel,
    cylinder: &CylinderFace,
    plane_a: &OutwardPlane,
    edge_a: [Point3; 2],
    plane_b: &OutwardPlane,
    edge_b: [Point3; 2],
    end_planes: [Option<&OutwardPlane>; 2],
    tol: f64,
) -> Result<Option<RootFillet>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: ROOT_FILLET,
        reason,
    };
    if !(finite(cylinder.axis_point)
        && finite(cylinder.axis)
        && cylinder.radius.is_finite()
        && finite(plane_a.point)
        && finite(plane_a.outward)
        && finite(plane_b.point)
        && finite(plane_b.outward)
        && edge_a.iter().all(|p| finite(*p))
        && edge_b.iter().all(|p| finite(*p))
        && end_planes
            .iter()
            .flatten()
            .all(|ep| finite(ep.point) && finite(ep.outward))
        && tol.is_finite())
    {
        return Err(bad(
            "the cylinder, planes, edges and tolerance must be finite",
        ));
    }
    if cylinder.radius <= 0.0 {
        return Err(bad("the cylinder's radius must be positive"));
    }
    if tol < 0.0 {
        return Err(bad("the tolerance must be finite and not negative"));
    }
    let u = direction(
        cylinder.axis,
        ROOT_FILLET,
        "the cylinder's axis has zero length",
    )?;
    let na = direction(
        plane_a.outward,
        ROOT_FILLET,
        "a plane's normal has zero length",
    )?;
    let nb = direction(
        plane_b.outward,
        ROOT_FILLET,
        "a plane's normal has zero length",
    )?;
    let mut parsed_ends: [Option<(Point3, Vec3)>; 2] = [None, None];
    for (slot, ep) in parsed_ends.iter_mut().zip(end_planes) {
        if let Some(ep) = ep {
            let n = direction(
                ep.outward,
                ROOT_FILLET,
                "an end plane's normal has zero length",
            )?;
            *slot = Some((ep.point, n));
        }
    }
    // A root fillet is concave: its axis lies in air, outside the solid material.
    if cylinder.material_toward_axis {
        return Ok(None);
    }
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    // Axis parallel to both planes (`u · n = sin(angle)`), and the two planes meet in a sharp
    // line via `planes_meeting` (which applies the exact `|na × nb| > sin(ang_tol)` gate for both
    // parallel and antiparallel normals and verifies line-point conditioning).
    if u.dot(na).abs() > sine || u.dot(nb).abs() > sine {
        return Ok(None);
    }
    let Some(meet) = planes_meeting(kernel, plane_a, plane_b)? else {
        return Ok(None);
    };
    let accept = tol.max(kernel.tolerances.zone_tol_3d);
    // Rebase the cylinder axis and all three lines near the input tangent edges so a remote
    // cylinder axis origin does not lose floating-point precision when measuring spans.
    let anchor = edge_a[0]
        + ((edge_a[1] - edge_a[0]) + (edge_b[0] - edge_a[0]) + (edge_b[1] - edge_a[0])) * 0.25;
    let local_axis_point =
        cylinder.axis_point + (u * anchor.distance_along(cylinder.axis_point, u));
    if !finite(local_axis_point) {
        return Ok(None);
    }
    // Concave tangency at the rebased axis point and across every tangent edge endpoint against
    // the actual cylinder axis `u` (not only the plane-intersection line `u_l`).
    let da = local_axis_point.distance_along(plane_a.point, na);
    let db = local_axis_point.distance_along(plane_b.point, nb);
    if (da - cylinder.radius).abs() > accept || (db - cylinder.radius).abs() > accept {
        return Ok(None);
    }
    let edge_tangent = |edge: [Point3; 2], plane: &OutwardPlane, n: Vec3| -> bool {
        edge.iter().all(|p| {
            let c_p = local_axis_point + (u * p.distance_along(local_axis_point, u));
            finite(c_p)
                && p.distance_along(plane.point, n).abs() <= accept
                && (c_p.distance_along(plane.point, n) - cylinder.radius).abs() <= accept
                && (*p - (c_p - (n * cylinder.radius))).length() <= accept
        })
    };
    if !edge_tangent(edge_a, plane_a, na) || !edge_tangent(edge_b, plane_b, nb) {
        return Ok(None);
    }
    // Exact tangent feet on each plane and the exact sharp root line foot on `meet`, all near
    // `local_axis_point`.
    let q_a = onto_plane(plane_a, local_axis_point - (na * cylinder.radius))?;
    let q_b = onto_plane(plane_b, local_axis_point - (nb * cylinder.radius))?;
    let u_l = if meet.direction.dot(u) >= 0.0 {
        meet.direction
    } else {
        -meet.direction
    };
    let q_l = meet.point + (u_l * local_axis_point.distance_along(meet.point, u_l));
    if !(finite(q_a) && finite(q_b) && finite(q_l)) {
        return Ok(None);
    }
    let Some((setback_a, v_a)) = (q_l - q_a).length_and_unit() else {
        return Ok(None);
    };
    let Some((setback_b, v_b)) = (q_l - q_b).length_and_unit() else {
        return Ok(None);
    };
    if setback_a <= accept || setback_b <= accept {
        return Ok(None);
    }
    let setback = 0.5 * (setback_a + setback_b);
    let Some([ta0, ta1]) = tangent_edge_span(edge_a, q_a, u_l, accept) else {
        return Ok(None);
    };
    let Some([tb0, tb1]) = tangent_edge_span(edge_b, q_b, u_l, accept) else {
        return Ok(None);
    };
    let at = |q: Point3, t: f64| q + (u_l * t);
    let (a_lo, a_hi) = (at(q_a, ta0), at(q_a, ta1));
    let (b_lo, b_hi) = (at(q_b, tb0), at(q_b, tb1));
    // Determine each sharp root endpoint from the actual planar end trim when present; without an
    // end trim, only a square end (matching axial coordinates) is unambiguous.
    let resolve_end = |pa: Point3,
                       ta: f64,
                       pb: Point3,
                       tb: f64,
                       sign: f64|
     -> Option<(f64, Option<OutwardPlane>)> {
        for (pt, n) in parsed_ends.iter().flatten().copied() {
            let denom = u_l.dot(n);
            if denom * sign <= sine {
                continue;
            }
            if pa.distance_along(pt, n).abs() > accept || pb.distance_along(pt, n).abs() > accept {
                continue;
            }
            let t_end = pt.distance_along(q_l, n) / denom;
            let l_end = at(q_l, t_end);
            if finite(l_end) && l_end.distance_along(pt, n).abs() <= accept {
                return Some((
                    t_end,
                    Some(OutwardPlane {
                        point: l_end,
                        outward: n,
                    }),
                ));
            }
        }
        ((ta - tb).abs() <= accept).then_some((0.5 * (ta + tb), None))
    };
    let Some((t_lo, end_lo)) = resolve_end(a_lo, ta0, b_lo, tb0, -1.0) else {
        return Ok(None);
    };
    let Some((t_hi, end_hi)) = resolve_end(a_hi, ta1, b_hi, tb1, 1.0) else {
        return Ok(None);
    };
    if t_hi - t_lo <= accept {
        return Ok(None);
    }
    let (l_lo, l_hi) = (at(q_l, t_lo), at(q_l, t_hi));
    // Verify the actual cylinder stays tangent to both planes at the reconstructed sharp ends.
    for end_pt in [l_lo, l_hi] {
        let c_end = local_axis_point + (u * end_pt.distance_along(local_axis_point, u));
        if !finite(c_end)
            || (c_end.distance_along(plane_a.point, na) - cylinder.radius).abs() > accept
            || (c_end.distance_along(plane_b.point, nb) - cylinder.radius).abs() > accept
        {
            return Ok(None);
        }
    }
    let mid_of = |p: Point3, q: Point3| p + ((q - p) * 0.5);
    let a_mid_lo = mid_of(a_lo, l_lo);
    let a_mid_hi = mid_of(a_hi, l_hi);
    let b_mid_lo = mid_of(b_lo, l_lo);
    let b_mid_hi = mid_of(b_hi, l_hi);
    let probe_a = mid_of(a_mid_lo, a_mid_hi);
    let probe_b = mid_of(b_mid_lo, b_mid_hi);
    let probe_corner = mid_of(l_lo, l_hi);
    let all = [
        a_lo,
        a_hi,
        b_lo,
        b_hi,
        l_lo,
        l_hi,
        a_mid_lo,
        a_mid_hi,
        b_mid_lo,
        b_mid_hi,
        probe_a,
        probe_b,
        probe_corner,
    ];
    if !all.iter().all(|p| finite(*p)) {
        return Ok(None);
    }
    let span_ray = |from: Point3, to: Point3| -> Option<(Line3, f64)> {
        let (len, dir) = (to - from).length_and_unit()?;
        if !len.is_finite() || len <= accept {
            return None;
        }
        Some((
            Line3 {
                point: from,
                direction: dir,
            },
            len,
        ))
    };
    let (Some(ray_sharp), Some(ray_a), Some(ray_b)) = (
        span_ray(l_lo, l_hi),
        span_ray(a_mid_lo, a_mid_hi),
        span_ray(b_mid_lo, b_mid_hi),
    ) else {
        return Ok(None);
    };
    let axis_shift = q_l.distance_along(local_axis_point, u_l);
    let wedge_t_min = ta0.min(tb0).min(t_lo) + axis_shift;
    let wedge_t_max = ta1.max(tb1).max(t_hi) + axis_shift;
    let wedge = FilletWedge {
        axis_point: local_axis_point,
        axis: u_l,
        radius: cylinder.radius,
        q_a,
        n_a: na,
        v_a,
        q_b,
        n_b: nb,
        v_b,
        t_min: wedge_t_min,
        t_max: wedge_t_max,
        end_lo,
        end_hi,
    };
    Ok(Some(RootFillet {
        sharp_edge: [l_lo, l_hi],
        strip_a: [a_lo, a_hi, l_hi, l_lo],
        strip_b: [b_lo, b_hi, l_hi, l_lo],
        probe_a,
        probe_b,
        probe_corner,
        setback,
        span_rays: [ray_sharp, ray_a, ray_b],
        wedge,
    }))
}

/// Whether [`fillet_end_planes`] accepts `end_count` end edges with `point_counts` sampled points
/// each. Callers copying point buffers into kernel types check this before allocating.
///
/// # Errors
/// [`SolidError::InvalidInput`] for more than [`MAX_SHEETS`] end edges or more than [`MAX_POINTS`]
/// total points across all end edges.
pub fn fillet_end_planes_counts(
    end_count: usize,
    point_counts: impl Iterator<Item = usize>,
) -> Result<()> {
    let bad = |reason| SolidError::InvalidInput {
        operation: FILLET_END_PLANES,
        reason,
    };
    if end_count > MAX_SHEETS {
        return Err(bad("too many end edges"));
    }
    let mut total: usize = 0;
    for count in point_counts {
        total = total.saturating_add(count);
        if total > MAX_POINTS {
            return Err(bad("too many points"));
        }
    }
    Ok(())
}

/// Validates and deduplicates the planar end faces bordering a candidate root fillet's non-tangent
/// boundary edges. Every sampled point on each end edge must lie within `tol` (or the kernel's
/// zone tolerance) of its face's plane, and all end edges together must lie on **exactly two**
/// distinct co-oriented planes (the fillet's low and high end planes).
///
/// `Ok(None)` is an answer, not a failure: an end edge has points off its plane, or the edges do
/// not span exactly two distinct planes.
///
/// # Errors
/// [`SolidError::InvalidInput`] for more than [`MAX_SHEETS`] end edges, more than [`MAX_POINTS`]
/// total points, non-finite planes, points or tolerance, a negative tolerance, or a zero-length
/// plane normal. [`SolidError::Cancelled`] when the kernel's cancel token is set.
pub fn fillet_end_planes(
    kernel: &Kernel,
    ends: &[(OutwardPlane, &[Point3])],
    tol: f64,
) -> Result<Option<[OutwardPlane; 2]>> {
    let bad = |reason| SolidError::InvalidInput {
        operation: FILLET_END_PLANES,
        reason,
    };
    kernel.check_cancelled(FILLET_END_PLANES)?;
    fillet_end_planes_counts(ends.len(), ends.iter().map(|(_, pts)| pts.len()))?;
    if !tol.is_finite() || tol < 0.0 {
        return Err(bad("the tolerance must be finite and not negative"));
    }
    let mut parsed: Vec<(Point3, Vec3, &[Point3])> = Vec::new();
    for (plane, pts) in ends {
        kernel.check_cancelled(FILLET_END_PLANES)?;
        if !(finite(plane.point) && finite(plane.outward) && pts.iter().all(|p| finite(*p))) {
            return Err(bad("planes and points must be finite"));
        }
        let n = direction(
            plane.outward,
            FILLET_END_PLANES,
            "an end plane's normal has zero length",
        )?;
        parsed.push((plane.point, n, *pts));
    }
    let accept = tol.max(kernel.tolerances.zone_tol_3d);
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    let mut distinct: [Option<(Point3, Vec3)>; 2] = [None, None];
    let mut count: usize = 0;
    for (pt, n, pts) in parsed {
        kernel.check_cancelled(FILLET_END_PLANES)?;
        if pts.iter().any(|p| p.distance_along(pt, n).abs() > accept) {
            return Ok(None);
        }
        let same = distinct.iter().flatten().any(|(existing_pt, existing_n)| {
            existing_n.dot(n) > 0.0
                && existing_n.cross(n).length() <= sine
                && pt.distance_along(*existing_pt, *existing_n).abs() <= accept
        });
        if !same {
            match distinct.get_mut(count) {
                Some(slot) => {
                    *slot = Some((pt, n));
                    count += 1;
                }
                None => return Ok(None),
            }
        }
    }
    match distinct {
        [Some((p0, n0)), Some((p1, n1))] => Ok(Some([
            OutwardPlane {
                point: p0,
                outward: n0,
            },
            OutwardPlane {
                point: p1,
                outward: n1,
            },
        ])),
        _ => Ok(None),
    }
}

/// Whether a fillet wedge point-membership query accepts `count` points. Callers copying point
/// buffers into kernel types check this before allocating.
///
/// # Errors
/// [`SolidError::InvalidInput`] for more than [`MAX_POINTS`] points.
pub fn fillet_wedge_points_count(count: usize, operation: &'static str) -> Result<()> {
    if count > MAX_POINTS {
        return Err(SolidError::InvalidInput {
            operation,
            reason: "too many points",
        });
    }
    Ok(())
}

struct ParsedFilletWedge {
    axis_point: Point3,
    u: Vec3,
    radius: f64,
    q_a: Point3,
    na: Vec3,
    va: Vec3,
    q_b: Point3,
    nb: Vec3,
    vb: Vec3,
    t_min: f64,
    t_max: f64,
    end_lo: Option<(Point3, Vec3)>,
    end_hi: Option<(Point3, Vec3)>,
}

fn parse_fillet_wedge(wedge: &FilletWedge, operation: &'static str) -> Result<ParsedFilletWedge> {
    let bad = |reason| SolidError::InvalidInput { operation, reason };
    if !(finite(wedge.axis_point)
        && finite(wedge.axis)
        && wedge.radius.is_finite()
        && finite(wedge.q_a)
        && finite(wedge.n_a)
        && finite(wedge.v_a)
        && finite(wedge.q_b)
        && finite(wedge.n_b)
        && finite(wedge.v_b)
        && wedge.t_min.is_finite()
        && wedge.t_max.is_finite()
        && [wedge.end_lo, wedge.end_hi]
            .iter()
            .flatten()
            .all(|ep| finite(ep.point) && finite(ep.outward)))
    {
        return Err(bad("the fillet wedge must be finite"));
    }
    if wedge.radius <= 0.0 || wedge.t_max < wedge.t_min {
        return Err(bad(
            "the fillet wedge's radius must be positive and its span ordered",
        ));
    }
    let u = direction(wedge.axis, operation, "the axis has zero length")?;
    let na = direction(wedge.n_a, operation, "a plane's normal has zero length")?;
    let va = direction(wedge.v_a, operation, "a tangent vector has zero length")?;
    let nb = direction(wedge.n_b, operation, "a plane's normal has zero length")?;
    let vb = direction(wedge.v_b, operation, "a tangent vector has zero length")?;
    let end_lo = match wedge.end_lo {
        Some(ep) => Some((
            ep.point,
            direction(
                ep.outward,
                operation,
                "an end plane's normal has zero length",
            )?,
        )),
        None => None,
    };
    let end_hi = match wedge.end_hi {
        Some(ep) => Some((
            ep.point,
            direction(
                ep.outward,
                operation,
                "an end plane's normal has zero length",
            )?,
        )),
        None => None,
    };
    Ok(ParsedFilletWedge {
        axis_point: wedge.axis_point,
        u,
        radius: wedge.radius,
        q_a: wedge.q_a,
        na,
        va,
        q_b: wedge.q_b,
        nb,
        vb,
        t_min: wedge.t_min,
        t_max: wedge.t_max,
        end_lo,
        end_hi,
    })
}

/// Whether `rad_vec.length() >= threshold`, scaled by its largest coordinate so large radii and
/// coordinates never overflow `length_squared`.
fn radial_at_least(rad_vec: Vec3, threshold: f64) -> bool {
    if threshold <= 0.0 {
        return true;
    }
    let scale = rad_vec.x.abs().max(rad_vec.y.abs()).max(rad_vec.z.abs());
    if !scale.is_finite() || scale == 0.0 {
        return false;
    }
    let (rx, ry, rz) = (rad_vec.x / scale, rad_vec.y / scale, rad_vec.z / scale);
    (rx * rx + ry * ry + rz * rz).sqrt() >= threshold / scale
}

/// Whether every point in `points` lies inside or on the boundary of the concave root fillet
/// corner volume `wedge`, within `slack` (true for no points).
///
/// # Errors
/// [`SolidError::InvalidInput`] for too many points, non-finite inputs, negative `slack`, a
/// non-positive radius, inverted axial span, or a zero-length axis or normal.
pub fn fillet_wedge_holds(wedge: &FilletWedge, points: &[Point3], slack: f64) -> Result<bool> {
    let bad = |reason| SolidError::InvalidInput {
        operation: FILLET_WEDGE,
        reason,
    };
    fillet_wedge_points_count(points.len(), FILLET_WEDGE)?;
    if !slack.is_finite() || slack < 0.0 {
        return Err(bad("the slack must be a finite number, zero or more"));
    }
    let w = parse_fillet_wedge(wedge, FILLET_WEDGE)?;
    if !points.iter().all(|p| finite(*p)) {
        return Err(bad("every point must be finite"));
    }
    let threshold = (w.radius - slack).max(0.0);
    Ok(points.iter().all(|p| {
        let from = *p - w.axis_point;
        let t = from.dot(w.u);
        let radial_ok = radial_at_least(from - (w.u * t), threshold);
        let ends_ok = w
            .end_lo
            .is_none_or(|(pt, n)| p.distance_along(pt, n) <= slack)
            && w.end_hi
                .is_none_or(|(pt, n)| p.distance_along(pt, n) <= slack);
        p.distance_along(w.q_a, w.na) >= -slack
            && p.distance_along(w.q_b, w.nb) >= -slack
            && p.distance_along(w.q_a, w.va) >= -slack
            && p.distance_along(w.q_b, w.vb) >= -slack
            && radial_ok
            && t >= w.t_min - slack
            && t <= w.t_max + slack
            && ends_ok
    }))
}

/// Whether **any** point in `points` lies strictly inside the open interior of `wedge`, separated
/// from its planar wall and end boundaries by more than `margin` (false for no points).
///
/// # Errors
/// [`SolidError::InvalidInput`] for too many points, non-finite inputs, negative `margin`, a
/// non-positive radius, inverted axial span, or a zero-length axis or normal.
/// [`SolidError::Cancelled`] when the kernel's cancel token is set.
pub fn fillet_wedge_interior(
    kernel: &Kernel,
    wedge: &FilletWedge,
    points: &[Point3],
    margin: f64,
) -> Result<bool> {
    let bad = |reason| SolidError::InvalidInput {
        operation: FILLET_WEDGE_INTERIOR,
        reason,
    };
    kernel.check_cancelled(FILLET_WEDGE_INTERIOR)?;
    fillet_wedge_points_count(points.len(), FILLET_WEDGE_INTERIOR)?;
    if !margin.is_finite() || margin < 0.0 {
        return Err(bad("the margin must be a finite number, zero or more"));
    }
    let w = parse_fillet_wedge(wedge, FILLET_WEDGE_INTERIOR)?;
    for (i, p) in points.iter().enumerate() {
        if i.trailing_zeros() >= 10 {
            kernel.check_cancelled(FILLET_WEDGE_INTERIOR)?;
        }
        if !finite(*p) {
            return Err(bad("every point must be finite"));
        }
    }
    for (i, p) in points.iter().enumerate() {
        if i.trailing_zeros() >= 10 {
            kernel.check_cancelled(FILLET_WEDGE_INTERIOR)?;
        }
        let from = *p - w.axis_point;
        let t = from.dot(w.u);
        if t > w.t_min + margin
            && t < w.t_max - margin
            && p.distance_along(w.q_a, w.na) > margin
            && p.distance_along(w.q_b, w.nb) > margin
            && p.distance_along(w.q_a, w.va) >= 0.0
            && p.distance_along(w.q_b, w.vb) >= 0.0
            && w.end_lo
                .is_none_or(|(pt, n)| p.distance_along(pt, n) < -margin)
            && w.end_hi
                .is_none_or(|(pt, n)| p.distance_along(pt, n) < -margin)
            && radial_at_least(from - (w.u * t), w.radius)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a reconstructed root fillet's `sharp_edge` runs parallel to `joint_ends` (within the
/// kernel's angular tolerance) and overlaps its axial span by more than `tol` (or the kernel's
/// zone tolerance).
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite endpoints or a negative or non-finite tolerance.
pub fn sharp_edge_meets_joint(
    kernel: &Kernel,
    sharp_edge: [Point3; 2],
    joint_ends: [Point3; 2],
    tol: f64,
) -> Result<bool> {
    let bad = |reason| SolidError::InvalidInput {
        operation: SHARP_EDGE_MEETS_JOINT,
        reason,
    };
    let [s0, s1] = sharp_edge;
    let [j0, j1] = joint_ends;
    if !(finite(s0) && finite(s1) && finite(j0) && finite(j1) && tol.is_finite()) {
        return Err(bad("the edge endpoints and tolerance must be finite"));
    }
    if tol < 0.0 {
        return Err(bad("the tolerance must be finite and not negative"));
    }
    let accept = tol.max(kernel.tolerances.zone_tol_3d);
    let sine = det::sin(kernel.tolerances.ang_tol_rad());
    let Some((len_j, u_j)) = (j1 - j0).length_and_unit() else {
        return Ok(false);
    };
    let Some((len_s, u_s)) = (s1 - s0).length_and_unit() else {
        return Ok(false);
    };
    if !len_j.is_finite()
        || !len_s.is_finite()
        || len_j <= accept
        || len_s <= accept
        || u_s.cross(u_j).length() > sine
    {
        return Ok(false);
    }
    let t0 = s0.distance_along(j0, u_j);
    let t1 = s1.distance_along(j0, u_j);
    let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
    Ok(hi.min(len_j) - lo.max(0.0) > accept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{CancelToken, KernelOptions};

    fn kernel() -> Kernel {
        Kernel::new(&KernelOptions::default())
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn plane(point: Vec3, outward: Vec3) -> OutwardPlane {
        OutwardPlane { point, outward }
    }

    /// The area of a planar polygon of 3D corners.
    fn area(corners: &[Point3]) -> f64 {
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for i in 0..corners.len() {
            sum += corners[i].cross(corners[(i + 1) % corners.len()]);
        }
        sum.length() * 0.5
    }

    #[test]
    fn a_slit_in_an_outline_is_left_out_tip_by_tip() {
        let k = kernel();
        let p = |x: f64, y: f64| v(x, y, 2.0);
        let at = |c: &[(f64, f64)]| c.iter().map(|(x, y)| p(*x, *y)).collect::<Vec<_>>();
        let plate = at(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)]);
        assert_eq!(without_slits(&k, &plate).unwrap(), None);
        // A rib 40 long from the edge y = 0, its end closed up on its line: the 100 x 60 plate as
        // it is without the rib.
        let one = at(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (50.0, 40.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (100.0, 60.0),
            (0.0, 60.0),
        ]);
        // Bent at y = 40, and branched there: one arm to x = 80, one to x = 20.
        let bent = at(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (80.0, 40.0),
            (50.0, 40.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (100.0, 60.0),
            (0.0, 60.0),
        ]);
        let branched = at(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (20.0, 40.0),
            (50.0, 40.0),
            (80.0, 40.0),
            (50.0, 40.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (100.0, 60.0),
            (0.0, 60.0),
        ]);
        for slit in [one, bent, branched] {
            assert!((area(&slit) - 6000.0).abs() < 1e-9);
            // Whichever corner the outline starts at, the way round it runs too.
            for start in 0..slit.len() {
                let mut turned = slit.clone();
                turned.rotate_left(start);
                for back in [false, true] {
                    if back {
                        turned.reverse();
                    }
                    let whole = without_slits(&k, &turned).unwrap().unwrap();
                    assert_eq!(whole.len(), 4, "from {start}: {whole:?}");
                    assert!(plate.iter().all(|c| whole.contains(c)), "{whole:?}");
                    assert!(
                        (area(&whole) - 6000.0).abs() < 1e-9,
                        "from {start}: {whole:?}"
                    );
                }
            }
        }
        // Two slits from one side, one from a corner of it, and a corner at x = 80 where no slit
        // opens: the side keeps that one alone, and the outline the corner at its end.
        let more = at(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 30.0),
            (20.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (50.0, 0.0),
            (80.0, 0.0),
            (100.0, 0.0),
            (70.0, 30.0),
            (100.0, 0.0),
            (100.0, 60.0),
            (0.0, 60.0),
        ]);
        for start in 0..more.len() {
            let mut turned = more.clone();
            turned.rotate_left(start);
            let whole = without_slits(&k, &turned).unwrap().unwrap();
            assert_eq!(whole.len(), 5, "from {start}: {whole:?}");
            assert!(whole.contains(&p(80.0, 0.0)), "from {start}: {whole:?}");
            assert!(plate.iter().all(|c| whole.contains(c)), "{whole:?}");
        }
        // A notch a thousandth wide is a notch, and a spike as thin is a spike: both stay.
        let notch = at(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (50.001, 40.0),
            (50.001, 0.0),
            (100.0, 0.0),
            (100.0, 60.0),
        ]);
        assert_eq!(without_slits(&k, &notch).unwrap(), None);
        let spike = at(&[(0.0, 0.0), (100.0, 0.0), (0.0, 0.001)]);
        assert_eq!(without_slits(&k, &spike).unwrap(), None);
        // Nothing but a slit is no sheet; too few corners, or one that is no number, is refused.
        let flat = at(&[(0.0, 0.0), (50.0, 0.0), (20.0, 0.0)]);
        assert_eq!(without_slits(&k, &flat).unwrap(), None);
        assert!(without_slits(&k, &plate[..2]).is_err());
        assert!(without_slits(&k, &[p(0.0, 0.0), p(1.0, f64::NAN), p(0.0, 1.0)]).is_err());
    }

    /// A plate 90 x 90 whose outline runs in from (0, 30) to a slot, round it and back out, and the
    /// same with a second slot behind the first: closed, it is the square with a hole 10 x 20 for each
    /// slot, whichever corner it starts at and either way round. Where the slot is only above the line,
    /// its side on the line stays.
    #[test]
    fn a_slit_that_leads_in_to_a_ring_is_closed_and_the_ring_a_hole() {
        let k = kernel();
        // off the axes: turned by a 3, 4, 5 triangle's angle
        let at = |c: &[(f64, f64)]| -> Vec<Point3> {
            c.iter()
                .map(|(x, y)| v(0.6 * x - 0.8 * y, 0.8 * x + 0.6 * y, 7.0))
                .collect()
        };
        let square = at(&[(0.0, 0.0), (90.0, 0.0), (90.0, 90.0), (0.0, 90.0)]);
        let one = at(&[
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 30.0),
            (40.0, 30.0),
            (40.0, 40.0),
            (50.0, 40.0),
            (50.0, 30.0),
            (70.0, 30.0),
            (50.0, 30.0),
            (50.0, 20.0),
            (40.0, 20.0),
            (40.0, 30.0),
            (0.0, 30.0),
        ]);
        let two = at(&[
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 30.0),
            (20.0, 30.0),
            (20.0, 40.0),
            (30.0, 40.0),
            (30.0, 30.0),
            (40.0, 30.0),
            (40.0, 40.0),
            (50.0, 40.0),
            (50.0, 20.0),
            (40.0, 20.0),
            (40.0, 30.0),
            (30.0, 30.0),
            (30.0, 20.0),
            (20.0, 20.0),
            (20.0, 30.0),
            (0.0, 30.0),
        ]);
        let above = at(&[
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 30.0),
            (40.0, 30.0),
            (40.0, 40.0),
            (50.0, 40.0),
            (50.0, 30.0),
            (70.0, 30.0),
            (0.0, 30.0),
        ]);
        let slot = |x: f64, y: f64| at(&[(x, y), (x + 10.0, y), (x + 10.0, 40.0), (x, 40.0)]);
        // A slit to a corner of a hole 10 x 0.000015, half as wide again as the zone tolerance: a hole.
        let thin = 30.000015;
        assert!(k.tolerances.zone_tol_3d < 1.5e-5 && k.tolerances.zone_tol_3d > 0.75e-5);
        let sliver = at(&[
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 30.0),
            (40.0, 30.0),
            (40.0, thin),
            (50.0, thin),
            (50.0, 30.0),
            (40.0, 30.0),
            (0.0, 30.0),
        ]);
        let sliver_hole = at(&[(40.0, 30.0), (50.0, 30.0), (50.0, thin), (40.0, thin)]);
        let cases = [
            (sliver, vec![sliver_hole]),
            (one, vec![slot(40.0, 20.0)]),
            (two, vec![slot(20.0, 20.0), slot(40.0, 20.0)]),
            (above, vec![slot(40.0, 30.0)]),
        ];
        let same = |a: &[Point3], b: &[Point3]| {
            a.len() == b.len()
                && a.iter()
                    .all(|p| b.iter().any(|q| (*p - *q).length() < 1e-9))
        };
        for (polygon, holes) in cases {
            for start in 0..polygon.len() {
                for back in [false, true] {
                    let mut ring = polygon.clone();
                    ring.rotate_left(start);
                    if back {
                        ring.reverse();
                    }
                    let whole = whole_outline(&k, &ring).unwrap().unwrap();
                    let said = format!("from {start}, back {back}: {whole:?}");
                    assert!(same(&whole.outline, &square), "{said}");
                    assert_eq!(whole.holes.len(), holes.len(), "{said}");
                    for hole in &holes {
                        assert!(whole.holes.iter().any(|h| same(h, hole)), "{said}");
                    }
                    let turn = turned_about(&whole.outline);
                    assert!(whole.holes.iter().all(|h| turned_about(h).dot(turn) < 0.0));
                }
            }
        }
        // An outline without a slit has nothing to close; one with slits alone has no holes.
        assert_eq!(whole_outline(&k, &square).unwrap(), None);
        let slit = at(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 40.0),
            (50.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
        ]);
        let whole = whole_outline(&k, &slit).unwrap().unwrap();
        assert!((area(&whole.outline) - 4050.0).abs() < 1e-9 && whole.holes.is_empty());
        // Two squares joined by a neck of no width are no sheet with a hole: left as they are.
        let neck = at(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (20.0, 5.0),
            (20.0, 0.0),
            (30.0, 0.0),
            (30.0, 10.0),
            (20.0, 10.0),
            (20.0, 5.0),
            (10.0, 5.0),
            (10.0, 10.0),
            (0.0, 10.0),
        ]);
        assert_eq!(whole_outline(&k, &neck).unwrap(), None);
        // A slot a thousandth beside the line leaves a strip of plate there: nothing lies on itself.
        let strip = at(&[
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 30.001),
            (40.0, 30.001),
            (40.0, 40.0),
            (50.0, 40.0),
            (50.0, 20.0),
            (40.0, 20.0),
            (40.0, 30.0),
            (0.0, 30.0),
        ]);
        assert_eq!(whole_outline(&k, &strip).unwrap(), None);
        assert!(whole_outline(&k, &square[..2]).is_err());
    }

    /// A plate's halves either side of y = 30, a slot in both, and the wall on that line in two parts:
    /// the halves are sewn first, wherever they come among the sheets. Not without the slot, where the
    /// three meet in one piece, nor where no wall was moved in parts. With the slot in the one half
    /// alone the wall and the other half run past it, and the three still end there in two pieces.
    #[test]
    fn a_plates_halves_under_a_wall_over_a_slot_are_sewn_first() {
        let k = kernel();
        let flat = |c: &[(f64, f64)]| c.iter().map(|(x, y)| v(*x, *y, 2.0)).collect::<Vec<_>>();
        let up = |c: &[(f64, f64)]| c.iter().map(|(x, z)| v(*x, 30.0, *z)).collect::<Vec<_>>();
        let notched = |out: f64, far: f64| {
            flat(&[
                (0.0, 30.0),
                (40.0, 30.0),
                (40.0, out),
                (50.0, out),
                (50.0, 30.0),
                (90.0, 30.0),
                (90.0, far),
                (0.0, far),
            ])
        };
        let near = flat(&[(0.0, 30.0), (90.0, 30.0), (90.0, 0.0), (0.0, 0.0)]);
        let far = flat(&[(0.0, 30.0), (90.0, 30.0), (90.0, 90.0), (0.0, 90.0)]);
        let wall = up(&[(0.0, 2.0), (90.0, 2.0), (90.0, 24.0), (0.0, 24.0)]);
        let over = up(&[
            (0.0, 2.0),
            (40.0, 2.0),
            (40.0, 4.0),
            (50.0, 4.0),
            (50.0, 2.0),
            (90.0, 2.0),
            (90.0, 24.0),
            (0.0, 24.0),
        ]);
        let first = |sheets: [(&Vec<Point3>, bool); 3]| {
            sewn_first(&k, &sheets.map(|(corners, stood)| (corners.clone(), stood))).unwrap()
        };
        let (low, high) = (notched(20.0, 0.0), notched(40.0, 90.0));
        assert_eq!(
            first([(&low, false), (&high, false), (&over, true)]),
            [[0, 1]]
        );
        assert_eq!(
            first([(&over, true), (&low, false), (&high, false)]),
            [[1, 2]]
        );
        assert_eq!(
            first([(&low, false), (&over, true), (&high, false)]),
            [[0, 2]]
        );
        assert_eq!(
            first([(&near, false), (&wall, true), (&high, false)]),
            [[0, 2]]
        );
        let none: [[usize; 2]; 0] = [];
        assert_eq!(first([(&near, false), (&wall, true), (&far, false)]), none);
        assert_eq!(first([(&low, false), (&high, false), (&over, false)]), none);
        // A corner in the middle of a straight side: the sewing parts all three there, and chooses twice.
        let corner = flat(&[
            (0.0, 30.0),
            (45.0, 30.0),
            (90.0, 30.0),
            (90.0, 0.0),
            (0.0, 0.0),
        ]);
        let parted = [(&corner, false), (&wall, true), (&far, false)];
        assert_eq!(first(parted), [[0, 2]]);
        // A slot at the one end in the one half and at the other end in the other: the halves meet in
        // one piece, and each also ends with the wall alone. Not with a slot in the one half only.
        let end_low = flat(&[
            (10.0, 30.0),
            (90.0, 30.0),
            (90.0, 0.0),
            (0.0, 0.0),
            (0.0, 20.0),
            (10.0, 20.0),
        ]);
        let end_high = flat(&[
            (0.0, 30.0),
            (80.0, 30.0),
            (80.0, 40.0),
            (90.0, 40.0),
            (90.0, 90.0),
            (0.0, 90.0),
        ]);
        assert_eq!(
            first([(&end_low, false), (&wall, true), (&end_high, false)]),
            [[0, 2]]
        );
        assert_eq!(
            first([(&end_low, false), (&wall, true), (&far, false)]),
            none
        );
        assert!(sewn_first(&k, &[(low[..2].to_vec(), true)]).is_err());
        // Two such plates in line under one long wall: both pairs of halves.
        let along =
            |c: &[Point3]| -> Vec<Point3> { c.iter().map(|p| *p + v(110.0, 0.0, 0.0)).collect() };
        let long = up(&[
            (0.0, 2.0),
            (40.0, 2.0),
            (40.0, 4.0),
            (50.0, 4.0),
            (50.0, 2.0),
            (90.0, 2.0),
            (90.0, 4.0),
            (110.0, 4.0),
            (110.0, 2.0),
            (150.0, 2.0),
            (150.0, 4.0),
            (160.0, 4.0),
            (160.0, 2.0),
            (200.0, 2.0),
            (200.0, 24.0),
            (0.0, 24.0),
        ]);
        let sheets = [
            (low.clone(), false),
            (along(&high), false),
            (long, true),
            (along(&low), false),
            (high.clone(), false),
        ];
        let mut pairs = sewn_first(&k, &sheets).unwrap();
        pairs.sort_unstable();
        assert_eq!(pairs, [[0, 4], [1, 3]]);
        // Polled before each of the wall's 8 sides, and as its two feet on the line and then those the
        // halves share are held against each half's: 2 for each half and 2 for the two, 14 in all.
        let slotted = [(low.clone(), false), (high.clone(), false), (over, true)];
        let polled = |n: u64| {
            let mut k = kernel();
            k.set_cancel_token(CancelToken::after_polls(n));
            k
        };
        for n in [1, 2, 9, 14] {
            let stopped = sewn_first(&polled(n), &slotted);
            assert!(matches!(stopped, Err(SolidError::Cancelled { .. })), "{n}");
        }
        assert_eq!(sewn_first(&polled(15), &slotted).unwrap(), [[0, 1]]);
        // One stretch along 1000 others is held against them 256 at a time: 4 polls.
        let others: Vec<SideOnLine> = (0..1000_u32)
            .map(|i| (f64::from(i), f64::from(i) + 0.5, v(0.0, 1.0, 0.0)))
            .collect();
        let long_one = [(0.0, 1000.0, v(0.0, -1.0, 0.0))];
        let held = |n: u64| shared(&polled(n), &long_one, &others, 1e-6);
        assert!(matches!(held(4), Err(SolidError::Cancelled { .. })));
        assert_eq!(held(5).unwrap(), others);
        // Stopped before each side of the wall, and of the outline searched for a slit.
        let mut k = kernel();
        k.set_cancel_token(CancelToken::after_polls(3));
        assert!(matches!(
            sewn_first(&k, &sheets),
            Err(SolidError::Cancelled { .. })
        ));
        k.set_cancel_token(CancelToken::after_polls(3));
        assert!(matches!(
            parted_at_a_slit(&k, &far.iter().map(|c| (*c, None)).collect::<Vec<_>>()),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn two_perpendicular_planes_meet_in_the_line_through_both() {
        // y = 1 and x = 1 meet along the z direction through (1, 1, anything).
        let k = kernel();
        let a = plane(v(5.0, 1.0, 3.0), v(0.0, 1.0, 0.0));
        let b = plane(v(1.0, -4.0, 9.0), v(2.0, 0.0, 0.0));
        let line = planes_meeting(&k, &a, &b).unwrap().unwrap();
        assert!(line.direction.z.abs() > 1.0 - 1e-12, "{line:?}");
        assert!(line.direction.x.abs() < 1e-12 && line.direction.y.abs() < 1e-12);
        assert!(
            (line.point.x - 1.0).abs() < 1e-12 && (line.point.y - 1.0).abs() < 1e-12,
            "{line:?}"
        );
        // At an angle: x + y = 2 and x - y = 0 meet where x = y = 1.
        let s = 0.5_f64.sqrt();
        let c = plane(v(1.0, 1.0, 0.0), v(s, s, 0.0));
        let d = plane(v(7.0, 7.0, 0.0), v(s, -s, 0.0));
        let line = planes_meeting(&k, &c, &d).unwrap().unwrap();
        assert!(
            (line.point.x - 1.0).abs() < 1e-12 && (line.point.y - 1.0).abs() < 1e-12,
            "{line:?}"
        );
    }

    #[test]
    fn parallel_planes_do_not_meet_whichever_way_they_face() {
        let k = kernel();
        let a = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        assert_eq!(
            planes_meeting(&k, &a, &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0))).unwrap(),
            None
        );
        assert_eq!(
            planes_meeting(&k, &a, &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, -1.0))).unwrap(),
            None
        );
    }

    #[test]
    fn nearly_parallel_planes_under_no_angular_tolerance_meet_on_both_or_not_at_all() {
        let mut k = kernel();
        k.tolerances.ang_tol_deg = 0.0;
        let zone = k.tolerances.zone_tol_3d;
        // x = 1 and the plane through (1, 0, 0) with normal (1, 2^-27, 0): they meet in the line
        // through (1, 0, 0) along z, which is its point nearest the origin. (1 - c^2 rounds to
        // 0 here, and the old form gave the origin, 1 off the first plane.)
        let a = plane(v(1.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let b = plane(v(1.0, 0.0, 0.0), v(1.0, det::powi(2.0_f64, -27), 0.0));
        let line = planes_meeting(&k, &a, &b).unwrap().unwrap();
        assert!((line.point - v(1.0, 0.0, 0.0)).length() < 1e-12, "{line:?}");
        assert!(line.direction.z.abs() > 1.0 - 1e-12, "{line:?}");
        // Whatever the tilt down to the last bits, a line given lies on both planes.
        for e in 20..=60 {
            let t = det::powi(2.0_f64, -e);
            let c = plane(v(3.0, -7.0, 2.0), v(1.0, 1.0, 0.0));
            let d = plane(v(-5.0, 4.0, 9.0), v(1.0 + t, 1.0, 0.0));
            if let Some(l) = planes_meeting(&k, &c, &d).unwrap() {
                for p in [&c, &d] {
                    let n = p.outward.unitize().unwrap();
                    assert!(
                        l.point.distance_along(p.point, n).abs() <= zone,
                        "2^-{e}: {l:?}"
                    );
                }
            }
        }
        // The plane through (M, M, 0) with normal (1, 1, 0) (M = f64::MAX) and z = 0 meet in the
        // line through (M, M, 0) along (1, -1, 0), but its point nearest the origin, (M, M, 0), is
        // built from the offset M·√2, which overflows: the point comes out (inf, inf, NaN), off
        // both planes by NaN. No point can be placed, so none is given.
        let far = plane(v(f64::MAX, f64::MAX, 0.0), v(1.0, 1.0, 0.0));
        let floor = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        assert_eq!(planes_meeting(&k, &far, &floor).unwrap(), None);
    }

    #[test]
    fn an_l_brackets_two_sheets_meet_on_their_joint_line_and_total_the_closed_form() {
        // A 2 mm L bracket, legs 40 and 30 mm outside, 20 mm wide (profile (0,0) (40,0) (40,2)
        // (2,2) (2,30) (0,30), extruded along z). Leg A's halfway plane is y = 1: its faces
        // y = 0 (x 0..40) and y = 2 (x 2..40) share x 2..40. Leg B's is x = 1: faces x = 0 (y
        // 0..30) and x = 2 (y 2..30) share y 2..30.
        let k = kernel();
        let sheet_a = [
            v(2.0, 1.0, 0.0),
            v(40.0, 1.0, 0.0),
            v(40.0, 1.0, 20.0),
            v(2.0, 1.0, 20.0),
        ];
        let sheet_b = [
            v(1.0, 2.0, 0.0),
            v(1.0, 30.0, 0.0),
            v(1.0, 30.0, 20.0),
            v(1.0, 2.0, 20.0),
        ];
        let joint = planes_meeting(
            &k,
            &plane(v(0.0, 1.0, 0.0), v(0.0, 1.0, 0.0)),
            &plane(v(1.0, 0.0, 0.0), v(1.0, 0.0, 0.0)),
        )
        .unwrap()
        .unwrap();
        // Before: 38 x 20 and 28 x 20.
        assert!((area(&sheet_a) - 760.0).abs() < 1e-9 && (area(&sheet_b) - 560.0).abs() < 1e-9);
        // The edges at x = 2 (corner 3 to corner 0) and y = 2 (corner 3 to corner 0) move on.
        let a = moved(move_edge_onto_line(&k, &sheet_a, 3, &joint).unwrap());
        let b = moved(move_edge_onto_line(&k, &sheet_b, 3, &joint).unwrap());
        assert!(
            a.iter().any(|p| (p.x - 1.0).abs() < 1e-12
                && (p.y - 1.0).abs() < 1e-12
                && p.z.abs() < 1e-12),
            "{a:?}"
        );
        assert!(
            b.iter().any(|p| (p.x - 1.0).abs() < 1e-12
                && (p.y - 1.0).abs() < 1e-12
                && (p.z - 20.0).abs() < 1e-12),
            "{b:?}"
        );
        assert!((area(&a) - 780.0).abs() < 1e-9, "{}", area(&a));
        assert!((area(&b) - 580.0).abs() < 1e-9, "{}", area(&b));
        assert!((area(&a) + area(&b) - 1360.0).abs() < 1e-9);
    }

    #[test]
    fn an_edge_past_the_line_is_trimmed_back_to_it() {
        // A sheet 40 x 20 in z = 0; a wall stands on the line x = 5: the sheet is trimmed to 35.
        let k = kernel();
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ];
        let wall = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        let trimmed = moved(move_edge_onto_line(&k, &sheet, 3, &wall).unwrap());
        assert!((area(&trimmed) - 700.0).abs() < 1e-9, "{trimmed:?}");
    }

    #[test]
    fn an_edge_that_cannot_move_onto_the_line_is_none_and_nonsense_is_refused() {
        let k = kernel();
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ];
        // The edge at x = 0 is not parallel to a line along x.
        let across = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &sheet, 3, &across).unwrap(),
            EdgeMove::NotParallel
        );
        // A line out of the sheet's plane does not meet its neighbouring edges.
        let off = Line3 {
            point: v(5.0, 0.0, 3.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 3, &off).is_err());
        // Index past the corners, too few corners, non-finite input.
        let on = Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 4, &on).is_err());
        assert!(move_edge_onto_line(&k, &sheet, usize::MAX, &on).is_err());
        // The last edge (corner 3 back to corner 0) wraps round and is the one that moves.
        assert!(matches!(
            move_edge_onto_line(&k, &sheet, 3, &on).unwrap(),
            EdgeMove::Moved(_)
        ));
        assert!(move_edge_onto_line(&k, &sheet[..2], 0, &on).is_err());
        let nan = [v(f64::NAN, 0.0, 0.0), sheet[1], sheet[2], sheet[3]];
        assert!(move_edge_onto_line(&k, &nan, 3, &on).is_err());
        let nan_line = Line3 {
            point: v(0.0, f64::INFINITY, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert!(move_edge_onto_line(&k, &sheet, 3, &nan_line).is_err());
    }

    /// The corners of a move that was made.
    fn moved(m: EdgeMove) -> Vec<Point3> {
        match m {
            EdgeMove::Moved(corners) => corners,
            other => panic!("not moved: {other:?}"),
        }
    }

    /// A 40 x 20 sheet in z = 0, its corners anticlockwise from the origin.
    fn plate() -> [Point3; 4] {
        [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ]
    }

    fn segment(a: Point3, b: Point3) -> Along {
        Along::Segment([a, b])
    }

    /// The step along x = `x`, in the plane of [`plate`].
    fn upright(x: f64) -> Line3 {
        Line3 {
            point: v(x, 7.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        }
    }

    fn level(y: f64) -> Line3 {
        Line3 {
            point: v(-3.0, y, 0.0),
            direction: v(1.0, 0.0, 0.0),
        }
    }

    fn close(got: &[Point3], want: &[[f64; 2]]) -> bool {
        got.len() == want.len()
            && got
                .iter()
                .zip(want)
                .all(|(g, w)| (*g - v(w[0], w[1], 0.0)).length() < 1e-12)
    }

    #[test]
    fn the_part_of_a_side_on_another_wall_moves_and_the_rest_stays() {
        // The 40 x 20 plate's bottom, y = 0, moved to y = -2 over x 5..35: a tab of 30 x 2, so
        // 860. In the old outline the cuts change nothing.
        let k = kernel();
        let contact = Contact {
            line: level(-2.0),
            ends: [Some(upright(5.0)), Some(upright(35.0))],
        };
        let s = step_side(&k, &plate(), 0, &[contact]).unwrap().unwrap();
        let want = [
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, -2.0],
            [35.0, -2.0],
            [35.0, 0.0],
            [40.0, 0.0],
            [40.0, 20.0],
            [0.0, 20.0],
        ];
        assert!(close(&s.corners, &want), "{s:?}");
        assert!((area(&s.corners) - 860.0).abs() < 1e-9);
        assert!(
            close(&s.cuts, &[[5.0, 0.0], [5.0, 0.0], [35.0, 0.0], [35.0, 0.0]]),
            "{s:?}"
        );
        assert_eq!(s.parts, [2]);
        // The part can be moved again as any side is: its steps grow with it.
        let again = moved(move_edge_onto_line(&k, &s.corners, 2, &level(-3.0)).unwrap());
        assert!((area(&again) - 890.0).abs() < 1e-9, "{again:?}");
    }

    #[test]
    fn a_part_that_reaches_the_sides_own_end_slides_that_corner() {
        // Over x 0..30 the first corner slides down the left side: 800 + 60. Over x 10..40 the
        // last one does, and it is the outline's first corner when the side closes it.
        let k = kernel();
        let from_start = Contact {
            line: level(-2.0),
            ends: [None, Some(upright(30.0))],
        };
        let s = step_side(&k, &plate(), 0, &[from_start]).unwrap().unwrap();
        assert!((area(&s.corners) - 860.0).abs() < 1e-9, "{s:?}");
        assert_eq!((s.parts, s.cuts.len()), (vec![0], 2));
        let mut turned = plate();
        turned.rotate_left(1);
        let to_end = Contact {
            line: level(-2.0),
            ends: [Some(upright(10.0)), None],
        };
        let s = step_side(&k, &turned, 3, &[to_end]).unwrap().unwrap();
        let want = [
            [40.0, -2.0],
            [40.0, 20.0],
            [0.0, 20.0],
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, -2.0],
        ];
        assert!(close(&s.corners, &want), "{s:?}");
        assert_eq!(s.parts, [5]);
        // The whole side: as `move_edge_onto_line` moves it.
        let whole = Contact {
            line: level(-2.0),
            ends: [None, None],
        };
        let s = step_side(&k, &plate(), 0, &[whole]).unwrap().unwrap();
        let same = moved(move_edge_onto_line(&k, &plate(), 0, &level(-2.0)).unwrap());
        assert_eq!((s.corners, s.cuts, s.parts), (same, Vec::new(), vec![0]));
    }

    #[test]
    fn two_parts_step_apart_along_slanted_lines_and_onto_their_own() {
        // x 0..10 to y = -2 and x 20..40 to y = -4, the second's step leaning 1 in 1: it meets
        // y = 0 at x = 20 and y = -4 at x = 24. 800 + 10 * 2 + (20 + 16) / 2 * 4.
        let k = kernel();
        let lean = Some(Line3 {
            point: v(20.0, 0.0, 0.0),
            direction: v(1.0, -1.0, 0.0),
        });
        let contacts = [
            Contact {
                line: level(-2.0),
                ends: [None, Some(upright(10.0))],
            },
            Contact {
                line: level(-4.0),
                ends: [lean, None],
            },
        ];
        let s = step_side(&k, &plate(), 0, &contacts).unwrap().unwrap();
        assert!((area(&s.corners) - 892.0).abs() < 1e-9, "{s:?}");
        assert_eq!(s.parts, [0, 4]);
        // The other way round they are not in order along the side.
        let [first, second] = contacts;
        assert_eq!(step_side(&k, &plate(), 0, &[second, first]).unwrap(), None);
    }

    #[test]
    fn a_side_that_cannot_be_stepped_is_none_and_nonsense_is_refused() {
        let k = kernel();
        let on = |line: Line3, ends: [Option<Line3>; 2]| {
            step_side(&k, &plate(), 0, &[Contact { line, ends }]).unwrap()
        };
        let inside = [Some(upright(5.0)), Some(upright(35.0))];
        // Already on its line; not parallel to it; a step past the side's end, or parallel to it.
        assert_eq!(on(level(0.0), inside), None);
        assert_eq!(on(upright(3.0), inside), None);
        assert_eq!(on(level(-2.0), [Some(upright(-5.0)), None]), None);
        assert_eq!(on(level(-2.0), [Some(level(-1.0)), None]), None);
        assert_eq!(step_side(&k, &plate(), 0, &[]).unwrap(), None);
        // Moved up through the top side, a part would cross it; the whole side would fold.
        assert_eq!(on(level(25.0), inside), None);
        assert_eq!(on(level(25.0), [None, None]), None);
        let contact = Contact {
            line: level(-2.0),
            ends: inside,
        };
        assert!(step_side(&k, &plate(), 4, &[contact]).is_err());
        assert!(step_side(&k, &plate()[..2], 0, &[contact]).is_err());
        let nowhere = Contact {
            line: Line3 {
                point: v(f64::NAN, 0.0, 0.0),
                ..level(0.0)
            },
            ends: inside,
        };
        assert!(step_side(&k, &plate(), 0, &[nowhere]).is_err());
    }

    /// `polygon` turned round (its corners the other way) and started at each corner, with the
    /// index of side `edge` in each: false for the way it came.
    fn every_way(polygon: &[Point3], edge: usize) -> Vec<(Vec<Point3>, usize, bool)> {
        let n = polygon.len();
        let mut ways = Vec::new();
        for by in 0..n {
            let mut on = polygon.to_vec();
            on.rotate_left(by);
            let k = (edge + n - by) % n;
            let mut back = on.clone();
            back.reverse();
            ways.push((on, k, false));
            // Side k runs from corner k to k + 1, which are n - 1 - k and n - 2 - k the other way.
            ways.push((back, (2 * n - 2 - k) % n, true));
        }
        ways
    }

    /// The area of `polygon` with side `edge` stepped as `line` and `ends` say, in every way it can
    /// be given ([`every_way`]): `None` where it is not stepped, the same for all of them.
    fn area_every_way(
        polygon: &[Point3],
        edge: usize,
        line: Line3,
        ends: [Option<f64>; 2],
    ) -> Option<f64> {
        let k = kernel();
        let [p, q] = ends.map(|end| end.map(upright));
        let areas: Vec<Option<f64>> = every_way(polygon, edge)
            .into_iter()
            .map(|(on, side, back)| {
                let ends = if back { [q, p] } else { [p, q] };
                let made = step_side(&k, &on, side, &[Contact { line, ends }]).unwrap();
                made.map(|s| area(&s.corners))
            })
            .collect();
        let same = areas.iter().all(|a| match (a, areas[0]) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            (a, b) => a.is_none() && b.is_none(),
        });
        assert!(same, "{areas:?}");
        areas[0]
    }

    #[test]
    fn a_part_moved_onto_the_far_side_of_the_sheet_is_not_stepped() {
        // The 40 x 20 plate's bottom moved to its top, y = 20, over x 5..35: two strips 5 wide would
        // be left, joined by a bridge of no width along the top. Whatever corner the outline starts
        // at, and either way round.
        let inside = [Some(5.0), Some(35.0)];
        assert_eq!(area_every_way(&plate(), 0, level(20.0), inside), None);
        // Just inside it is made: 800 - 30 * 19.99.
        let near = area_every_way(&plate(), 0, level(19.99), inside).unwrap();
        assert!((near - 200.3).abs() < 1e-9, "{near}");
        // The whole side closes the sheet up, as a move of it does.
        let whole = area_every_way(&plate(), 0, level(20.0), [None, None]).unwrap();
        assert!(whole.abs() < 1e-9, "{whole}");
        // Over x 0..35 the sheet ends at x = 35: 5 * 20 is left, and the slit along the top goes.
        let k = kernel();
        let to_start = Contact {
            line: level(20.0),
            ends: [None, Some(upright(35.0))],
        };
        let s = step_side(&k, &plate(), 0, &[to_start]).unwrap().unwrap();
        let left = without_slits(&k, &s.corners).unwrap().unwrap();
        assert!(left.iter().all(|c| c.x > 35.0 - 1e-12), "{left:?}");
        assert!((area(&left) - 100.0).abs() < 1e-9, "{left:?}");
    }

    #[test]
    fn a_part_moved_up_between_the_sides_of_a_notch_is_not_stepped() {
        // The plate with a notch in its top over x 5..15, down to y = 5. Its bottom moved up to
        // y = 10 over the same x: the steps would lie on the notch's sides from y = 5 to 10.
        let notched = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(15.0, 20.0, 0.0),
            v(15.0, 5.0, 0.0),
            v(5.0, 5.0, 0.0),
            v(5.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
        ];
        let over = [Some(5.0), Some(15.0)];
        assert_eq!(area_every_way(&notched, 0, level(10.0), over), None);
        // Onto the notch's bottom, y = 5, it would leave no width there either. Below it, at y = 4,
        // it is made: 800 - 10 * 15 - 10 * 4.
        assert_eq!(area_every_way(&notched, 0, level(5.0), over), None);
        let below = area_every_way(&notched, 0, level(4.0), over).unwrap();
        assert!((below - 610.0).abs() < 1e-9, "{below}");
    }

    #[test]
    fn two_sides_of_a_notch_stepped_onto_one_line_leave_a_slit() {
        // A 40 x 30 plate with a notch in its left end, y 13..17 and 20 deep: 1200 - 80. Both sides
        // of it go to y = 15 over x 0..10, out of the sheet: the second lies on the first there, and
        // the sheet is whole, 40 more.
        let k = kernel();
        let notched = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 30.0, 0.0),
            v(0.0, 30.0, 0.0),
            v(0.0, 17.0, 0.0),
            v(20.0, 17.0, 0.0),
            v(20.0, 13.0, 0.0),
            v(0.0, 13.0, 0.0),
        ];
        let over = |ends| {
            [Contact {
                line: level(15.0),
                ends,
            }]
        };
        let lower = over([Some(upright(10.0)), None]);
        let s = step_side(&k, &notched, 6, &lower).unwrap().unwrap();
        assert!((area(&s.corners) - 1140.0).abs() < 1e-9, "{s:?}");
        let upper = over([None, Some(upright(10.0))]);
        let s = step_side(&k, &s.corners, 4, &upper).unwrap().unwrap();
        assert!((area(&s.corners) - 1160.0).abs() < 1e-9, "{s:?}");
    }

    #[test]
    fn a_crossing_whose_numbers_overflow_is_refused() {
        // The step x = 1.7e308 and a line whose point is at x = -1.7e308: the distance between the
        // two points overflows, and with it where they cross.
        let k = kernel();
        let far = Line3 {
            point: v(-1.7e308, -2.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let step = upright(1.7e308);
        let met = crossing(&k, (step.point, step.direction), (far.point, far.direction));
        assert!(met.is_err(), "{met:?}");
        let ends = [None, Some(step)];
        let made = step_side(&k, &plate(), 0, &[Contact { line: far, ends }]);
        assert!(made.is_err(), "{made:?}");
    }

    #[test]
    fn a_contact_beside_the_polygons_plane_is_refused() {
        // The plate lies in z = 0. Steps straight up from (5, 0, 0) and (35, 0, 0) meet a line
        // along the bottom side 2 above it, at (5, 0, 2) and (35, 0, 2): every crossing is there,
        // but the outline would leave its plane.
        let k = kernel();
        let line = |point: Point3, direction: Vec3| Line3 { point, direction };
        let step = |target: Line3, dir: Vec3| {
            let ends = [
                Some(line(v(5.0, 0.0, 0.0), dir)),
                Some(line(v(35.0, 0.0, 0.0), dir)),
            ];
            step_side(&k, &plate(), 0, &[Contact { line: target, ends }])
        };
        let along = v(1.0, 0.0, 0.0);
        let refused = |r: Result<Option<Stepped>>| matches!(r, Err(SolidError::InvalidInput { reason, .. }) if reason == OUTSIDE);
        let up = v(0.0, 0.0, 1.0);
        assert!(refused(step(line(v(0.0, 0.0, 2.0), along), up)));
        // Steps that lean out by 1 in 256 (0.22 degrees, within the angular tolerance of 0.5) meet
        // a line at y = -2 that is 2 / 256 = 0.0078 above the plane, past the zone tolerance.
        let lean = v(0.0, -256.0, 1.0);
        let above = line(v(0.0, -2.0, 2.0 / 256.0), along);
        assert!(refused(step(above, lean)));
        // In the plane the same steps are made: 800 + 30 * 2.
        let s = step(level(-2.0), v(0.0, -1.0, 0.0)).unwrap().unwrap();
        assert!((area(&s.corners) - 860.0).abs() < 1e-9, "{s:?}");
        // A contact after one that makes no outline is held against the plane too.
        let off = Contact {
            line: level(0.0),
            ends: [None, Some(upright(10.0))],
        };
        let beside = Contact {
            line: level(-2.0),
            ends: [Some(line(v(20.0, 0.0, 0.0), up)), None],
        };
        assert!(refused(step_side(&k, &plate(), 0, &[off, beside])));
    }

    #[test]
    fn a_step_does_not_depend_on_where_its_lines_point_lies() {
        // The bottom side stepped over x 8..32 onto y = -x / 256 (0.22 degrees off it, within the
        // angular tolerance): corners at (8, -1/32) and (32, -1/8), so the plate grows by
        // 24 * (1/32 + 1/8) / 2 = 1.875. The line's stored point may be the side's own corner,
        // (0, 0), or any other on it.
        let k = kernel();
        let stepped = |x: f64| {
            let contact = Contact {
                line: Line3 {
                    point: v(x, -x / 256.0, 0.0),
                    direction: v(256.0, -1.0, 0.0),
                },
                ends: [Some(upright(8.0)), Some(upright(32.0))],
            };
            step_side(&k, &plate(), 0, &[contact]).unwrap()
        };
        let want = [
            [0.0, 0.0],
            [8.0, 0.0],
            [8.0, -0.03125],
            [32.0, -0.125],
            [32.0, 0.0],
            [40.0, 0.0],
            [40.0, 20.0],
            [0.0, 20.0],
        ];
        for x in [0.0, 16.0, -512.0] {
            let s = stepped(x).unwrap_or_else(|| panic!("not stepped from x = {x}"));
            assert!(close(&s.corners, &want), "{x}: {s:?}");
            assert!((area(&s.corners) - 801.875).abs() < 1e-9, "{x}: {s:?}");
        }
        // A part its line leaves where it is stays in the side, whichever contact it is, and the
        // other is stepped: 800 + 10 * 2 and 800 + 5 * 2. With neither moved nothing is stepped.
        let part = |y: f64, from: f64, to: f64| Contact {
            line: level(y),
            ends: [Some(upright(from)), Some(upright(to))],
        };
        let both = |first: f64, second: f64| {
            let contacts = [part(first, 5.0, 10.0), part(second, 20.0, 30.0)];
            step_side(&k, &plate(), 0, &contacts).unwrap()
        };
        for (first, second, want, parts) in [
            (0.0, -2.0, 820.0, vec![2]),
            (-2.0, 0.0, 810.0, vec![2]),
            (-2.0, -2.0, 830.0, vec![2, 6]),
        ] {
            let s = both(first, second).unwrap();
            assert!((area(&s.corners) - want).abs() < 1e-9, "{s:?}");
            assert_eq!((s.cuts.len(), &s.parts), (4 * parts.len(), &parts));
        }
        assert_eq!(both(0.0, 0.0), None);
        // The same where the part left in place runs to the side's own end: x 30..40 stays and
        // 5..10 goes down, then 0..10 stays and 20..40 goes down with the side's last corner.
        let to_end = Contact {
            line: level(0.0),
            ends: [Some(upright(30.0)), None],
        };
        let s = step_side(&k, &plate(), 0, &[part(-2.0, 5.0, 10.0), to_end]);
        assert!((area(&s.unwrap().unwrap().corners) - 810.0).abs() < 1e-9);
        let from_start = Contact {
            line: level(0.0),
            ends: [None, Some(upright(10.0))],
        };
        let last = Contact {
            line: level(-2.0),
            ends: [Some(upright(20.0)), None],
        };
        let s = step_side(&k, &plate(), 0, &[from_start, last]);
        assert!((area(&s.unwrap().unwrap().corners) - 840.0).abs() < 1e-9);
        // Corners all on the side's line span no plane to step in.
        let flat = [v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0), v(20.0, 0.0, 0.0)];
        let one = [part(-2.0, 5.0, 10.0)];
        assert_eq!(step_side(&k, &flat, 0, &one).unwrap(), None);
    }

    #[test]
    fn a_step_past_the_sides_end_is_none_also_where_the_part_runs_to_the_other_end() {
        // The bottom side's far part goes up to y = 2, its step leaning back 10 in 1. From (35, 0)
        // that meets y = 2 at (15, 2): between the two heights the plate loses 5 to 25 of its
        // width, 30 in all. From (45, 0), past the side's end, it would meet it at (25, 2), still
        // before the corner's new place (40, 2), but there is nothing to cut at x = 45.
        let k = kernel();
        let lean = |x: f64, back: f64| {
            Some(Line3 {
                point: v(x, 0.0, 0.0),
                direction: v(-20.0 * back, 2.0, 0.0),
            })
        };
        let line = level(2.0);
        let mut turned = plate();
        turned.rotate_left(1);
        // The outline as it is, and starting at the side's far corner.
        for (outline, edge) in [(plate(), 0), (turned, 3)] {
            let on = |ends| step_side(&k, &outline, edge, &[Contact { line, ends }]).unwrap();
            // The same from the side's first corner: a step from (5, 0) to (25, 2), or from (-5, 0).
            for ends in [[lean(35.0, 1.0), None], [None, lean(5.0, -1.0)]] {
                let s = on(ends).unwrap();
                assert!((area(&s.corners) - 770.0).abs() < 1e-9, "{s:?}");
            }
            assert_eq!(on([lean(45.0, 1.0), None]), None);
            assert_eq!(on([None, lean(-5.0, -1.0)]), None);
        }
        // Nor after a part that is stepped, nor where the part stays on the side's line.
        let first = Contact {
            line: level(-2.0),
            ends: [Some(upright(5.0)), Some(upright(10.0))],
        };
        for y in [2.0, 0.0] {
            let last = Contact {
                line: level(y),
                ends: [lean(45.0, 1.0), None],
            };
            assert_eq!(step_side(&k, &plate(), 0, &[first, last]).unwrap(), None);
        }
    }

    #[test]
    fn a_corner_on_its_parts_line_stays_where_the_side_beside_it_runs_on_in_one_line() {
        // The plate's bottom side with more corners on it, x 10..30 the side stepped: a part of it
        // on y = 0 that runs to its corner stays, and x 17..22 goes down by 2. 800 + 5 * 2.
        let k = kernel();
        let part = |y: f64, ends: [Option<f64>; 2]| Contact {
            line: level(y),
            ends: ends.map(|end| end.map(upright)),
        };
        let [first, down, last] = [
            part(0.0, [None, Some(12.0)]),
            part(-2.0, [Some(17.0), Some(22.0)]),
            part(0.0, [Some(28.0), None]),
        ];
        let split = [
            v(10.0, 0.0, 0.0),
            v(30.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 20.0, 0.0),
            v(0.0, 20.0, 0.0),
            v(0.0, 0.0, 0.0),
        ];
        let want = [
            [10.0, 0.0],
            [17.0, 0.0],
            [17.0, -2.0],
            [22.0, -2.0],
            [22.0, 0.0],
            [30.0, 0.0],
            [40.0, 0.0],
            [40.0, 20.0],
            [0.0, 20.0],
            [0.0, 0.0],
        ];
        for contacts in [vec![first, down], vec![down, last], vec![first, down, last]] {
            let s = step_side(&k, &split, 0, &contacts).unwrap().unwrap();
            assert!(close(&s.corners, &want), "{s:?}");
            assert!((area(&s.corners) - 810.0).abs() < 1e-9, "{s:?}");
            assert_eq!((s.cuts.len(), s.parts), (4, vec![2]));
        }
        // The outline the other way round: the side is the fifth, and its parts come in the other
        // order, each from its end.
        let mut back = split;
        back.reverse();
        let turned = |c: Contact| Contact {
            ends: [c.ends[1], c.ends[0]],
            ..c
        };
        let contacts = [turned(last), turned(down), turned(first)];
        let s = step_side(&k, &back, 4, &contacts).unwrap().unwrap();
        assert!((area(&s.corners) - 810.0).abs() < 1e-9, "{s:?}");
        assert_eq!(s.parts, [6]);
        // The sides beside it 0.05 in 10 off its line (0.29 degrees, within the angular tolerance of
        // 0.5): two triangles of 0.25 less.
        let mut bent = split;
        bent[2] = v(40.0, 0.05, 0.0);
        bent[5] = v(0.0, 0.05, 0.0);
        let s = step_side(&k, &bent, 0, &[first, down, last]);
        assert!((area(&s.unwrap().unwrap().corners) - 809.5).abs() < 1e-9);
        // The sides beside it with no length.
        let mut closed = split;
        closed[2] = split[1];
        closed[5] = split[0];
        let s = step_side(&k, &closed, 0, &[first, down, last]);
        let s = s.unwrap().unwrap();
        // The trapezium 20 and 40 wide, 20 high, and the same 5 * 2.
        assert!((area(&s.corners) - 610.0).abs() < 1e-9, "{s:?}");
        // A part whose line only starts at the corner, down by 1 in 256 (0.22 degrees) to x = 26:
        // 16 * (16 / 256) / 2 more.
        let slanted = Contact {
            line: Line3 {
                point: v(10.0, 0.0, 0.0),
                direction: v(256.0, -1.0, 0.0),
            },
            ends: [None, Some(upright(26.0))],
        };
        let s = step_side(&k, &split, 0, &[slanted]).unwrap().unwrap();
        assert!((area(&s.corners) - 800.5).abs() < 1e-9, "{s:?}");
        assert_eq!(s.parts, [0]);
        // A corner that has to leave the line still has nothing to slide along.
        for ends in [[None, Some(12.0)], [Some(28.0), None]] {
            assert_eq!(step_side(&k, &split, 0, &[part(-2.0, ends)]).unwrap(), None);
        }
    }

    #[test]
    fn the_search_for_crossed_sides_stops_when_cancelled() {
        // The token is polled before each side changed. A move changes three. A step over x 5..35
        // changes the side before (1), the bottom in five pieces (5) and the side after (1): seven.
        // Then before the part and each of its two steps, held against the sides they may lie on.
        let polled = |n: u64| {
            let mut k = kernel();
            k.set_cancel_token(CancelToken::after_polls(n));
            k
        };
        let step = |n: u64| {
            let ends = [Some(upright(5.0)), Some(upright(35.0))];
            let line = level(-2.0);
            step_side(&polled(n), &plate(), 0, &[Contact { line, ends }])
        };
        let shift = |n: u64| move_edge_onto_line(&polled(n), &plate(), 0, &level(-2.0));
        for n in [1, 7, 8, 10] {
            assert!(matches!(step(n), Err(SolidError::Cancelled { .. })), "{n}");
        }
        for n in [1, 3] {
            assert!(matches!(shift(n), Err(SolidError::Cancelled { .. })), "{n}");
        }
        let s = step(11).unwrap().unwrap();
        assert!((area(&s.corners) - 860.0).abs() < 1e-9, "{s:?}");
        assert!((area(&moved(shift(4).unwrap())) - 880.0).abs() < 1e-9);
    }

    #[test]
    fn a_side_lies_along_a_longer_edge_it_is_part_of_either_way_round() {
        let k = kernel();
        let sheet = plate();
        // The bottom side, x 0..40 at y = 0, lies within an edge from x = -5 to 45 seen either
        // way; the side x = 40 lies along none of it.
        let long = segment(v(-5.0, 0.0, 0.0), v(45.0, 0.0, 0.0));
        assert_eq!(sides_along(&k, &sheet, &long, 1e-6).unwrap(), vec![0]);
        let back = segment(v(45.0, 0.0, 0.0), v(-5.0, 0.0, 0.0));
        assert_eq!(sides_along(&k, &sheet, &back, 1e-6).unwrap(), vec![0]);
        // An edge shorter than the side: the side runs past its ends, so it is not along it.
        let short = segment(v(10.0, 0.0, 0.0), v(30.0, 0.0, 0.0));
        assert!(sides_along(&k, &sheet, &short, 1e-6).unwrap().is_empty());
        // Ends past the edge's within the slack still count; past it they do not.
        let near = segment(v(0.001, 0.0, 0.0), v(39.999, 0.0, 0.0));
        assert_eq!(sides_along(&k, &sheet, &near, 1e-2).unwrap(), vec![0]);
        assert!(sides_along(&k, &sheet, &near, 1e-4).unwrap().is_empty());
        // Off the edge's line by more than the slack: not along it.
        let off = segment(v(-5.0, 0.01, 0.0), v(45.0, 0.01, 0.0));
        assert!(sides_along(&k, &sheet, &off, 1e-3).unwrap().is_empty());
        assert_eq!(sides_along(&k, &sheet, &off, 2e-2).unwrap(), vec![0]);
    }

    #[test]
    fn sides_on_a_whole_line_are_found_wherever_they_lie_on_it() {
        let k = kernel();
        // An L-shaped polygon with two sides on y = 0 (x 0..10 and x 20..30).
        let l = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 5.0, 0.0),
            v(20.0, 5.0, 0.0),
            v(20.0, 0.0, 0.0),
            v(30.0, 0.0, 0.0),
            v(30.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let line = Along::Line(Line3 {
            point: v(100.0, 0.0, 0.0),
            direction: v(-3.0, 0.0, 0.0),
        });
        assert_eq!(sides_along(&k, &l, &line, 1e-9).unwrap(), vec![0, 4]);
        // A line crossing the sides, not along them: none.
        let across = Along::Line(Line3 {
            point: v(5.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        });
        assert!(sides_along(&k, &l, &across, 1e-9).unwrap().is_empty());
    }

    #[test]
    fn an_edge_seen_as_a_point_has_no_side_along_it() {
        // A wall's edge square to the halfway plane is seen there as a point: no side, no error.
        let k = kernel();
        let point = segment(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
        assert!(sides_along(&k, &plate(), &point, 1e-6).unwrap().is_empty());
        let within_slack = segment(v(0.0, 0.0, 0.0), v(1e-7, 0.0, 0.0));
        assert!(sides_along(&k, &plate(), &within_slack, 1e-6)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn sides_along_refuses_nonsense() {
        let k = kernel();
        let edge = segment(v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0));
        let sheet = plate();
        assert!(sides_along(&k, &sheet[..2], &edge, 1e-6).is_err());
        let nan = [v(f64::NAN, 0.0, 0.0), sheet[1], sheet[2], sheet[3]];
        assert!(sides_along(&k, &nan, &edge, 1e-6).is_err());
        let far = segment(v(0.0, 0.0, 0.0), v(f64::INFINITY, 0.0, 0.0));
        assert!(sides_along(&k, &sheet, &far, 1e-6).is_err());
        assert!(sides_along(&k, &sheet, &edge, -1.0).is_err());
        assert!(sides_along(&k, &sheet, &edge, f64::NAN).is_err());
        let still = Along::Line(Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(0.0, 0.0, 0.0),
        });
        assert!(sides_along(&k, &sheet, &still, 1e-6).is_err());
    }

    #[test]
    fn an_edge_no_longer_than_the_slack_matches_no_side() {
        // A square 1 x 1 and a slack of 2: its left side (x = 0) is within the slack of the edge
        // along its right side, (1, 0)-(1, 1), so a match there could be either side. An edge no
        // longer than the slack matches none; with a slack of 1e-6 the right side matches.
        let k = kernel();
        let square = [
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
        ];
        let right = segment(v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0));
        assert!(sides_along(&k, &square, &right, 2.0).unwrap().is_empty());
        assert_eq!(sides_along(&k, &square, &right, 1e-6).unwrap(), vec![1]);
    }

    #[test]
    fn a_segment_too_long_to_measure_is_refused_not_unmatched() {
        // Ends at x = -1e308 and 1e308, each finite: their difference overflows, so whether the
        // plate's bottom side lies within it cannot be read. Refused, not "no side".
        let k = kernel();
        let huge = segment(v(-1e308, 0.0, 0.0), v(1e308, 0.0, 0.0));
        assert!(sides_along(&k, &plate(), &huge, 1e-6).is_err());
    }

    /// The arc about `(x, y)` of `radius` from angle `start` through `sweep`, as side `side` of an
    /// outline in z = 0.
    fn round(side: usize, (x, y): (f64, f64), radius: f64, start: f64, sweep: f64) -> CurvedSide {
        CurvedSide {
            side,
            curve: Seg2::Arc {
                center: Point2::new(x, y),
                radius,
                start,
                sweep,
            },
            frame: Frame {
                origin: v(0.0, 0.0, 0.0),
                x: v(1.0, 0.0, 0.0),
                y: v(0.0, 1.0, 0.0),
            },
        }
    }

    /// A 40 x 20 sheet in z = 0 whose two top corners are rounded with radius 5: corners
    /// anticlockwise from the origin, the rounds sides 2 and 4.
    fn rounded_plate() -> ([Point3; 6], [CurvedSide; 2]) {
        let quarter = TAU / 4.0;
        (
            [
                v(0.0, 0.0, 0.0),
                v(40.0, 0.0, 0.0),
                v(40.0, 15.0, 0.0),
                v(35.0, 20.0, 0.0),
                v(5.0, 20.0, 0.0),
                v(0.0, 15.0, 0.0),
            ],
            [
                round(2, (35.0, 15.0), 5.0, 0.0, quarter),
                round(4, (5.0, 15.0), 5.0, quarter, quarter),
            ],
        )
    }

    #[test]
    fn a_straight_side_between_straight_ones_moves_and_the_rounds_stay() {
        // The bottom onto y = -2: its corners slide down x = 0 and x = 40, the others stay. The
        // top lies between two rounds, and the left side beside one: not moved, the round named.
        let k = kernel();
        let (sheet, rounds) = rounded_plate();
        let level = |y: f64| Line3 {
            point: v(0.0, y, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let got = moved(move_side_onto_line(&k, &sheet, &rounds, 0, &level(-2.0)).unwrap());
        assert!((got[0] - v(0.0, -2.0, 0.0)).length() < 1e-12, "{got:?}");
        assert!((got[1] - v(40.0, -2.0, 0.0)).length() < 1e-12, "{got:?}");
        assert_eq!(got[2..], sheet[2..]);
        assert_eq!(
            move_side_onto_line(&k, &sheet, &rounds, 3, &level(25.0)).unwrap(),
            EdgeMove::Curved { side: 2 }
        );
        let upright = Line3 {
            point: v(-1.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert_eq!(
            move_side_onto_line(&k, &sheet, &rounds, 5, &upright).unwrap(),
            EdgeMove::Curved { side: 4 }
        );
        let past = [round(6, (0.0, 0.0), 1.0, 0.0, 1.0)];
        assert!(move_side_onto_line(&k, &sheet, &past, 0, &level(-2.0)).is_err());
    }

    #[test]
    fn a_moved_side_is_held_against_the_curve_and_not_its_chord() {
        // A 20 x 10 sheet whose top has a dip: the half circle of radius 4 about (10, 10), down to
        // y = 6, from (14, 10) to (6, 10). Its chord is the straight y = 10. The bottom moved up to
        // y = 5 clears the dip; to y = 7 it crosses it (at x = 10 +- sqrt(16 - 9)), though never
        // the chord. y = 6 touches it only, which crosses nothing.
        let k = kernel();
        let half = TAU / 2.0;
        let dipped = [
            v(0.0, 0.0, 0.0),
            v(20.0, 0.0, 0.0),
            v(20.0, 10.0, 0.0),
            v(14.0, 10.0, 0.0),
            v(6.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let dip = [round(3, (10.0, 10.0), 4.0, 0.0, -half)];
        let to = |y: f64| {
            let line = Line3 {
                point: v(0.0, y, 0.0),
                direction: v(1.0, 0.0, 0.0),
            };
            move_side_onto_line(&k, &dipped, &dip, 0, &line).unwrap()
        };
        assert!(matches!(to(5.0), EdgeMove::Moved(_)));
        assert!(matches!(to(6.0), EdgeMove::Moved(_)));
        assert_eq!(to(7.0), EdgeMove::Crosses { side: 3 });
        // The same half circle bulging up instead: a notch cut from the bottom up to y = 9, its end
        // (side 2) moved on to y = 12, passes the chord y = 10 and stays below the curve's y = 14.
        // Moved to y = 15 it passes the curve: its two sides, x = 9 and x = 11, cross it.
        let notched = [
            v(0.0, 0.0, 0.0),
            v(9.0, 0.0, 0.0),
            v(9.0, 9.0, 0.0),
            v(11.0, 9.0, 0.0),
            v(11.0, 0.0, 0.0),
            v(20.0, 0.0, 0.0),
            v(20.0, 10.0, 0.0),
            v(14.0, 10.0, 0.0),
            v(6.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let bulge = [round(7, (10.0, 10.0), 4.0, 0.0, half)];
        let to = |y: f64| {
            let line = Line3 {
                point: v(0.0, y, 0.0),
                direction: v(1.0, 0.0, 0.0),
            };
            move_side_onto_line(&k, &notched, &bulge, 2, &line).unwrap()
        };
        assert!(matches!(to(12.0), EdgeMove::Moved(_)));
        assert_eq!(to(15.0), EdgeMove::Crosses { side: 7 });
    }

    #[test]
    fn a_slit_beside_rounded_corners_is_left_out_and_the_rounds_kept() {
        // The rounded plate with a slit from (20, 0) up to (20, 10): without it, its six corners,
        // the rounds (sides 5 and 7 with the slit's three corners before them) leaving the third
        // and the fifth. Whichever corner the outline starts at, the rounds leave theirs. With no
        // slit there is nothing to leave out.
        let k = kernel();
        let (plate, _) = rounded_plate();
        let at = |x: f64, y: f64| v(x, y, 0.0);
        let run = [at(20.0, 0.0), at(20.0, 10.0), at(20.0, 0.0)];
        let slit = [&plate[..1], &run[..], &plate[1..]].concat();
        assert_eq!(without_slits_beside(&k, &plate, &[2, 4]).unwrap(), None);
        for start in 0..slit.len() {
            let mut turned = slit.clone();
            turned.rotate_left(start);
            let n = slit.len();
            let rounds = [5, 7].map(|side: usize| (side + n - start) % n);
            let got = without_slits_beside(&k, &turned, &rounds).unwrap().unwrap();
            assert_eq!(got.len(), 6, "{start}: {got:?}");
            for (corner, leaves) in [(plate[2], rounds[0]), (plate[4], rounds[1])] {
                let kept = got.iter().find(|(c, _)| *c == corner);
                assert_eq!(kept.map(|(_, curve)| *curve), Some(Some(leaves)), "{start}");
            }
            assert_eq!(got.iter().filter(|(_, curve)| curve.is_some()).count(), 2);
        }
    }

    #[test]
    fn a_straight_side_is_stepped_beside_the_rounds_and_they_stay() {
        // The rounded plate's bottom, moved to y = -2 from x = 10 to 30: four corners more, and the
        // six it had where they were. Its top lies between the two rounds: from x = 30 to 10 it goes
        // up to y = 25 as the bottom does, but not where the part runs to a round, whose corner would
        // slide along the curve. A round itself is no side to step.
        let k = kernel();
        let (sheet, rounds) = rounded_plate();
        let level = |y: f64| Line3 {
            point: v(0.0, y, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let at = |x: f64| {
            Some(Line3 {
                point: v(x, 0.0, 0.0),
                direction: v(0.0, 1.0, 0.0),
            })
        };
        let step = |edge: usize, y: f64, ends: [Option<Line3>; 2]| {
            let line = level(y);
            step_side_beside(&k, &sheet, &rounds, edge, &[Contact { line, ends }]).unwrap()
        };
        for (edge, from, y, [x0, x1]) in
            [(0, 0.0, -2.0, [10.0, 30.0]), (3, 20.0, 25.0, [30.0, 10.0])]
        {
            let s = step(edge, y, [at(x0), at(x1)]).unwrap();
            assert_eq!((s.corners.len(), s.parts.as_slice()), (10, &[edge + 2][..]));
            let want = [(x0, from), (x0, y), (x1, y), (x1, from)];
            for (got, (x, y)) in s.corners[edge + 1..edge + 5].iter().zip(want) {
                assert!((*got - v(x, y, 0.0)).length() < 1e-12, "{s:?}");
            }
            assert_eq!(s.corners[..=edge], sheet[..=edge]);
            assert_eq!(s.corners[edge + 5..], sheet[edge + 1..]);
        }
        assert_eq!(step(3, 25.0, [None, at(10.0)]), None);
        assert_eq!(step(3, 25.0, [at(30.0), None]), None);
        assert_eq!(step(2, 25.0, [at(38.0), at(36.0)]), None);
        // At the bottom's own end there is a straight side to slide along.
        let s = step(0, -2.0, [None, at(30.0)]).unwrap();
        assert!((s.corners[0] - v(0.0, -2.0, 0.0)).length() < 1e-12, "{s:?}");
        let past = [round(6, (0.0, 0.0), 1.0, 0.0, 1.0)];
        assert!(step_side_beside(&k, &sheet, &past, 0, &[]).is_err());
    }

    #[test]
    fn a_step_is_held_against_the_curve_and_not_its_chord() {
        // A 20 x 10 sheet whose top has a half circle of radius 4 about (10, 10) from x = 14 to 6: a
        // dip down to y = 6, or a dome up to y = 14. Its chord is y = 10 either way. The bottom goes
        // up from x = 9 to 11. Under the dip to y = 5 it clears it, and to y = 7 it crosses it, below
        // the chord. Under the dome to y = 10 it lies on the chord, and there is sheet above it.
        let k = kernel();
        let half = TAU / 2.0;
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(20.0, 0.0, 0.0),
            v(20.0, 10.0, 0.0),
            v(14.0, 10.0, 0.0),
            v(6.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let up_to = |sweep: f64, y: f64| {
            let line = Line3 {
                point: v(0.0, y, 0.0),
                direction: v(1.0, 0.0, 0.0),
            };
            let ends = [9.0, 11.0].map(|x| {
                Some(Line3 {
                    point: v(x, 0.0, 0.0),
                    direction: v(0.0, 1.0, 0.0),
                })
            });
            let curve = [round(3, (10.0, 10.0), 4.0, 0.0, sweep)];
            step_side_beside(&k, &sheet, &curve, 0, &[Contact { line, ends }]).unwrap()
        };
        assert!(up_to(-half, 5.0).is_some());
        assert_eq!(up_to(-half, 7.0), None);
        assert!(up_to(half, 10.0).is_some());
        assert_eq!(up_to(half, 15.0), None);
    }

    #[test]
    fn a_slot_in_a_rounded_plate_is_a_hole_and_every_curve_is_kept() {
        // The rounded plate with a slit from (20, 0) up to a slot 10 wide from y = 4 to 10, whose far
        // end is the half circle of radius 5 about (20, 10): the plate's six corners and its two
        // rounds, and the slot, four corners and its curve. Whichever corner the outline starts at.
        let k = kernel();
        let (plate, rounds) = rounded_plate();
        let at = |x: f64, y: f64| v(x, y, 0.0);
        let run = [
            at(20.0, 0.0),
            at(20.0, 4.0),
            at(15.0, 4.0),
            at(15.0, 10.0),
            at(25.0, 10.0),
            at(25.0, 4.0),
            at(20.0, 4.0),
            at(20.0, 0.0),
        ];
        let half = TAU / 2.0;
        let ring = [&plate[..1], &run[..], &plate[1..]].concat();
        let n = ring.len();
        assert_eq!(whole_outline_beside(&k, &plate, &rounds).unwrap(), None);
        for start in 0..n {
            let mut turned = ring.clone();
            turned.rotate_left(start);
            let side = |side: usize| (side + n - start) % n;
            let curves = [
                CurvedSide {
                    side: side(10),
                    ..rounds[0]
                },
                CurvedSide {
                    side: side(12),
                    ..rounds[1]
                },
                round(side(4), (20.0, 10.0), 5.0, half, -half),
            ];
            let whole = whole_outline_beside(&k, &turned, &curves).unwrap().unwrap();
            assert_eq!(whole.outline.len(), 6, "from {start}: {whole:?}");
            let leaves = [None, None, Some(side(10)), None, Some(side(12)), None];
            for corner in plate.into_iter().zip(leaves) {
                assert!(whole.outline.contains(&corner), "from {start}: {whole:?}");
            }
            let [slot] = whole.holes.as_slice() else {
                panic!("from {start}: {whole:?}")
            };
            assert_eq!(slot.len(), 4, "from {start}: {whole:?}");
            let corners = [run[2], run[3], run[4], run[5]];
            for corner in corners.into_iter().zip([None, Some(side(4)), None, None]) {
                assert!(slot.contains(&corner), "from {start}: {whole:?}");
            }
        }
    }

    #[test]
    fn a_floor_with_a_round_end_is_read_on_a_joint_line_as_far_as_its_curve() {
        // A floor in z = 0 from x = 0 to 10, 10 wide about y = 0, with a half round end of radius 5
        // about (10, 0). A rib on y = 0 from x = 0 to 15 stands across it: a T all the way to the
        // round's end at x = 15, past the chord at x = 10. On y = 3 the round ends at
        // x = 10 + sqrt(25 - 9) = 14, and so does the T. On y = 4.99 the round meets the line at a
        // slope of 1 in 16, at x = 10 + sqrt(25 - 24.9001) = 10.316069612585582.
        let k = kernel();
        let half = TAU / 2.0;
        let floor = [
            v(0.0, -5.0, 0.0),
            v(10.0, -5.0, 0.0),
            v(10.0, 5.0, 0.0),
            v(0.0, 5.0, 0.0),
        ];
        let end = [round(1, (10.0, 0.0), 5.0, -half / 2.0, half)];
        for (y, to) in [(0.0, 15.0), (3.0, 14.0), (4.99, 10.316_069_612_585_582)] {
            let rib = quad(
                v(0.0, y, 0.0),
                v(15.0, y, 0.0),
                v(15.0, y, 8.0),
                v(0.0, y, 8.0),
            );
            let sheets = [
                SheetOnPlane {
                    corners: &floor,
                    curves: &end,
                    plane: plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0)),
                },
                SheetOnPlane {
                    corners: &rib,
                    curves: &[],
                    plane: plane(v(0.0, y, 0.0), v(0.0, 1.0, 0.0)),
                },
            ];
            let line = Line3 {
                point: v(0.0, y, 0.0),
                direction: v(1.0, 0.0, 0.0),
            };
            let meeting = Meeting {
                line,
                sheets: vec![0, 1],
            };
            let got = joint_lines(&k, &sheets, &[meeting]).unwrap();
            assert_eq!(got.len(), 1, "{y}: {got:?}");
            assert_eq!(got[0].meet, WallsMeet::Tee, "{y}");
            assert!(
                (got[0].ends[0] - v(0.0, y, 0.0)).length() < 1e-4
                    && (got[0].ends[1] - v(to, y, 0.0)).length() < 1e-4,
                "{y}: {got:?}"
            );
        }
    }

    #[test]
    fn a_round_that_touches_a_joint_line_leaves_it_where_it_touches() {
        // A floor in z = 0 whose edge from (0, 0) to (10, 0) lies on the line y = 0 and runs on into
        // a round of radius 5 about (10, -5), down to (15, -5): the two touch at x = 10, and the
        // floor lies on both sides of the line from there to x = 20. A rib stands on that length: a
        // T from x = 10 to 20, whichever way the floor faces.
        let k = kernel();
        let quarter = TAU / 4.0;
        let floor = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(15.0, -5.0, 0.0),
            v(15.0, -10.0, 0.0),
            v(20.0, -10.0, 0.0),
            v(20.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let bend = [round(1, (10.0, -5.0), 5.0, quarter, -quarter)];
        let rib = quad(
            v(10.0, 0.0, 0.0),
            v(20.0, 0.0, 0.0),
            v(20.0, 0.0, 8.0),
            v(10.0, 0.0, 8.0),
        );
        for up in [1.0, -1.0] {
            let sheets = [
                SheetOnPlane {
                    corners: &floor,
                    curves: &bend,
                    plane: plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, up)),
                },
                SheetOnPlane {
                    corners: &rib,
                    curves: &[],
                    plane: plane(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
                },
            ];
            let line = Line3 {
                point: v(0.0, 0.0, 0.0),
                direction: v(1.0, 0.0, 0.0),
            };
            let meeting = Meeting {
                line,
                sheets: vec![0, 1],
            };
            let got = joint_lines(&k, &sheets, &[meeting]).unwrap();
            assert_eq!(got.len(), 1, "{up}: {got:?}");
            assert_eq!(got[0].meet, WallsMeet::Tee, "{up}");
            assert!(
                ends_are(&got[0], v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0)),
                "{up}: {got:?}"
            );
        }
    }

    #[test]
    fn a_move_through_a_notch_crosses_the_outline_and_is_not_made() {
        // A square 10 x 10 with a notch 4 wide cut down from its top to y = 3 (sides 3 and 5 at
        // x = 7 and x = 3). The bottom moved up to y = 2 stays below the notch: made, its corners
        // at (0, 2) and (10, 2). Moved to y = 5 it would run through the notch, crossing side 3
        // (x = 7, y 3..10) at (7, 5): not made.
        let k = kernel();
        let notched = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(7.0, 10.0, 0.0),
            v(7.0, 3.0, 0.0),
            v(3.0, 3.0, 0.0),
            v(3.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let at = |y: f64| Line3 {
            point: v(0.0, y, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let low = moved(move_edge_onto_line(&k, &notched, 0, &at(2.0)).unwrap());
        assert!((low[0] - v(0.0, 2.0, 0.0)).length() < 1e-12, "{low:?}");
        assert!((low[1] - v(10.0, 2.0, 0.0)).length() < 1e-12, "{low:?}");
        assert_eq!(
            move_edge_onto_line(&k, &notched, 0, &at(5.0)).unwrap(),
            EdgeMove::Crosses { side: 3 }
        );
    }

    #[test]
    fn a_move_meets_its_neighbours_on_the_directions_unitize_gives_to_the_last_bit() {
        // The trapezium (0, 0), (10, 0), (13, 1), (-3, 1): its bottom moved onto y = -0.7 meets
        // the side from (-3, 1) along (3, -1) at x = -3 + 3 * 1.7 = 2.1, and the side from
        // (10, 0) along (3, 1) at x = 10 - 3 * 0.7 = 7.9. Each corner is the crossing on a
        // direction made unit by `Vec3::unitize`, as every move made it before #24285, so a
        // square-capped wall keeps its sheet to the last bit: (2.0999999999999988,
        // -0.6999999999999997) and (7.9, -0.7000000000000001). Scaled by their largest coordinate
        // first (`Vec3::length_and_unit`), (3, -1) and (3, 1) round to other units and the
        // corners to (2.1000000000000005, -0.7000000000000002) and (7.8999999999999995, ...).
        let polygon = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(13.0, 1.0, 0.0),
            v(-3.0, 1.0, 0.0),
        ];
        let line = Line3 {
            point: v(0.0, -0.7, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let got = moved(move_edge_onto_line(&kernel(), &polygon, 0, &line).unwrap());
        for (g, w) in got.iter().zip([v(2.1, -0.7, 0.0), v(7.9, -0.7, 0.0)]) {
            assert!((*g - w).length() < 1e-12, "{got:?}");
        }
        assert_eq!(
            got,
            vec![
                v(2.0999999999999988, -0.6999999999999997, 0.0),
                v(7.9, -0.7000000000000001, 0.0),
                polygon[2],
                polygon[3],
            ]
        );
    }

    #[test]
    fn a_move_under_no_angular_tolerance_beside_a_nearly_parallel_side_is_made() {
        // With no angular tolerance, the side from (-1, 1e-13) to (0, 0) beside the bottom of
        // (0, 0), (10, 0), (10, 10), (-1, 1e-13) crosses the x axis (their cross has length
        // 1e-13, not zero). Moving the bottom onto the x axis, where it lies already, meets its
        // corners there again: (0, 0) (the side through (-1, 1e-13) with slope -1e-13 meets y = 0
        // at x = 0) and (10, 0). The plane's normal from that cross, 1e-13 long, is below
        // `Vec3::unitize`'s cutoff (a squared length of 1e-24) but is a direction.
        let mut k = kernel();
        k.tolerances.ang_tol_deg = 0.0;
        let polygon = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(-1.0, 1e-13, 0.0),
        ];
        let x_axis = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let got = moved(move_edge_onto_line(&k, &polygon, 0, &x_axis).unwrap());
        for (g, w) in got.iter().zip(polygon) {
            assert!((*g - w).length() < 1e-12, "{got:?}");
        }
        assert_eq!(got.len(), 4);
    }

    #[test]
    fn a_side_beside_the_move_parallel_to_the_line_is_not_parallel() {
        // The bottom of a 10 x 10 square split at (5, 0): side 1, x 5..10, is parallel to y = 1,
        // but side 0 beside it (x 0..5 at y = 0) is too, so its corner has nowhere to slide.
        let k = kernel();
        let split = [
            v(0.0, 0.0, 0.0),
            v(5.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 10.0, 0.0),
            v(0.0, 10.0, 0.0),
        ];
        let line = Line3 {
            point: v(0.0, 1.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &split, 1, &line).unwrap(),
            EdgeMove::NotParallel
        );
    }

    #[test]
    fn the_sides_on_a_line_within_the_zone_tolerance_are_found() {
        // The left side, x = 0 (corner 3 to 0), on the line x = 0 and on lines 1e-6 either side
        // (within the zone tolerance): on it. 1e-4 out it is not, and a move puts it there: the
        // sheet grows by 20e-4.
        let k = kernel();
        let sheet = plate();
        let at = |x: f64| Line3 {
            point: v(x, 7.0, 0.0),
            direction: v(0.0, -2.0, 0.0),
        };
        for x in [0.0, 1e-6, -1e-6] {
            assert_eq!(sides_on_line(&k, &sheet, &at(x)).unwrap(), vec![3], "{x}");
        }
        assert!(sides_on_line(&k, &sheet, &at(-1e-4)).unwrap().is_empty());
        // Only one end on it: not on it.
        let slant = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(0.01, 1.0, 0.0),
        };
        assert!(sides_on_line(&k, &sheet, &slant).unwrap().is_empty());
        let grown = moved(move_edge_onto_line(&k, &sheet, 3, &at(-1e-4)).unwrap());
        assert!(
            (area(&grown) - (800.0 + 20.0 * 1e-4)).abs() < 1e-9,
            "{grown:?}"
        );
        // Nonsense is refused.
        assert!(sides_on_line(&k, &sheet[..2], &at(0.0)).is_err());
        let still = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(0.0, 0.0, 0.0),
        };
        assert!(sides_on_line(&k, &sheet, &still).is_err());
    }

    #[test]
    fn a_move_past_where_the_sides_beside_it_cross_is_not_made() {
        // A trapezoid narrowing upward, its top side from (4, 10) to (6, 10), the sides beside it
        // meeting at (5, 12.5). Moved to y = 12 the top shrinks to 0.4 wide: made. Moved to
        // y = 15 its corners would slide past each other to (6, 15) and (4, 15), the top turned
        // round: not made.
        let k = kernel();
        let sheet = [
            v(0.0, 0.0, 0.0),
            v(4.0, 10.0, 0.0),
            v(6.0, 10.0, 0.0),
            v(10.0, 0.0, 0.0),
        ];
        let at = |y: f64| Line3 {
            point: v(0.0, y, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let top = moved(move_edge_onto_line(&k, &sheet, 1, &at(12.0)).unwrap());
        assert!((top[1] - v(4.8, 12.0, 0.0)).length() < 1e-12, "{top:?}");
        assert!((top[2] - v(5.2, 12.0, 0.0)).length() < 1e-12, "{top:?}");
        assert_eq!(
            move_edge_onto_line(&k, &sheet, 1, &at(15.0)).unwrap(),
            EdgeMove::Folds { side: 1 }
        );
        // A narrow one, its top 0.001 wide: moved to y = 2.1 the top would turn round by 0.0012
        // (its corners to x = 0.0021 and 0.0009), past the zone tolerance: not made, however
        // short the side.
        let narrow = [
            v(0.0, 0.0, 0.0),
            v(0.001, 1.0, 0.0),
            v(0.002, 1.0, 0.0),
            v(0.003, 0.0, 0.0),
        ];
        assert_eq!(
            move_edge_onto_line(&k, &narrow, 1, &at(2.1)).unwrap(),
            EdgeMove::Folds { side: 1 }
        );
    }

    #[test]
    fn a_move_that_would_fold_the_sheet_is_not_made() {
        // Moving the left side of the 40 x 20 sheet to x = 45 turns the bottom and top sides
        // round past their far corners (x = 40): not made. To x = 40 the sheet closes up to
        // nothing (no fold); to x = 30 it is trimmed to 10 x 20.
        let k = kernel();
        let sheet = plate();
        let at = |x: f64| Line3 {
            point: v(x, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &sheet, 3, &at(45.0)).unwrap(),
            EdgeMove::Folds { side: 2 }
        );
        let closed = moved(move_edge_onto_line(&k, &sheet, 3, &at(40.0)).unwrap());
        assert!(area(&closed) < 1e-9, "{closed:?}");
        let trimmed = moved(move_edge_onto_line(&k, &sheet, 3, &at(30.0)).unwrap());
        assert!((area(&trimmed) - 200.0).abs() < 1e-9, "{trimmed:?}");
        // The bottom side moved up past the top (y = 25) turns the left side (corner 3 to 0)
        // round, the side before it, which is looked at first.
        let up = Line3 {
            point: v(0.0, 25.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &sheet, 0, &up).unwrap(),
            EdgeMove::Folds { side: 3 }
        );
    }

    #[test]
    fn a_side_beside_one_closed_up_is_not_moved_and_says_which() {
        // A rib's sheet whose top side an earlier joint moved onto its foot's line: the two
        // short sides have no length. Moving one of them is Collapsed on that side, and moving
        // the foot is Collapsed on the side before it.
        let k = kernel();
        let closed = [
            v(0.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(40.0, 0.0, 0.0),
            v(0.0, 0.0, 0.0),
        ];
        let end = Line3 {
            point: v(45.0, 0.0, 0.0),
            direction: v(0.0, 1.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &closed, 1, &end).unwrap(),
            EdgeMove::Collapsed { side: 1 }
        );
        let foot = Line3 {
            point: v(0.0, -2.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        assert_eq!(
            move_edge_onto_line(&k, &closed, 0, &foot).unwrap(),
            EdgeMove::Collapsed { side: 3 }
        );
    }

    #[test]
    fn a_side_at_an_angle_to_the_line_is_not_parallel_whichever_way() {
        let k = kernel();
        let sheet = plate();
        // 1 degree off the left side's direction, through a point away from it: not parallel.
        let tilt = Line3 {
            point: v(-3.0, 0.0, 0.0),
            direction: v(
                det::sin(1.0_f64.to_radians()),
                det::cos(1.0_f64.to_radians()),
                0.0,
            ),
        };
        assert_eq!(
            move_edge_onto_line(&k, &sheet, 3, &tilt).unwrap(),
            EdgeMove::NotParallel
        );
        // A quarter degree off (inside the half-degree tolerance) it moves, as main moved it.
        let slight = Line3 {
            point: v(-3.0, 10.0, 0.0),
            direction: v(
                det::sin(0.25_f64.to_radians()),
                det::cos(0.25_f64.to_radians()),
                0.0,
            ),
        };
        assert!(matches!(
            move_edge_onto_line(&k, &sheet, 3, &slight).unwrap(),
            EdgeMove::Moved(_)
        ));
    }

    /// The distance of `p` from the z axis.
    fn off_z(p: Point3) -> f64 {
        (p.x * p.x + p.y * p.y).sqrt()
    }

    #[test]
    fn a_plane_square_to_a_cylinder_meets_it_in_a_circle_of_its_radius() {
        // A tube's halfway cylinder (radius 9 about z) and a plate's halfway plane z = 2.
        let k = kernel();
        let plane = plane(v(5.0, 7.0, 2.0), v(0.0, 0.0, -1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &plane, v(0.0, 0.0, -30.0), v(0.0, 0.0, 3.0), 9.0).unwrap()
        else {
            panic!("no circle");
        };
        assert!(square && !tilted);
        assert!(
            (ellipse.centre - v(0.0, 0.0, 2.0)).length() < 1e-12,
            "{ellipse:?}"
        );
        assert!((ellipse.major.length() - 9.0).abs() < 1e-12);
        assert!((ellipse.minor.length() - 9.0).abs() < 1e-12);
        assert!(ellipse.major.dot(ellipse.minor).abs() < 1e-12);
        assert!(ellipse.major.z.abs() < 1e-12 && ellipse.minor.z.abs() < 1e-12);
    }

    #[test]
    fn a_tilted_plane_meets_a_cylinder_in_an_ellipse_of_radius_over_cosine() {
        // A bore of radius 3 along z through the plane tilted 30 degrees about y through
        // (0, 0, 1): semi-axes 3 and 3 / cos 30, area 9 pi / cos 30.
        let k = kernel();
        // sin 30° and cos 30°, closed form.
        let (s, c) = (0.5, 3f64.sqrt() / 2.0);
        let tilted = plane(v(0.0, 0.0, 1.0), v(s, 0.0, c));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &tilted, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.centre - v(0.0, 0.0, 1.0)).length() < 1e-12);
        assert!((ellipse.minor.length() - 3.0).abs() < 1e-12);
        assert!((ellipse.major.length() - 3.0 / c).abs() < 1e-12);
        // Every point of it lies on the cylinder and in the plane.
        for i in 0..16 {
            let t = f64::from(i) * TAU / 16.0;
            let (sin_t, cos_t) = det::sin_cos(t);
            let p = ellipse.centre + (ellipse.major * cos_t) + (ellipse.minor * sin_t);
            assert!((off_z(p) - 3.0).abs() < 1e-12, "{p:?}");
            assert!(
                p.distance_along(tilted.point, tilted.outward).abs() < 1e-12,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_plane_along_the_axis_meets_a_cylinder_in_two_lines_one_or_none() {
        // A rib's halfway plane x = 0 and a tube's halfway cylinder of radius 9 about z: the
        // lines along z through (0, 9) and (0, -9). x = 9 touches it; x = 10 misses it.
        let k = kernel();
        let rib = plane(v(0.0, 4.0, 0.0), v(1.0, 0.0, 0.0));
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 5.0), v(0.0, 0.0, -1.0), 9.0).unwrap()
        else {
            panic!("no lines");
        };
        assert_eq!(lines.len(), 2);
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert!(
            (ys[0] + 9.0).abs() < 1e-12 && (ys[1] - 9.0).abs() < 1e-12,
            "{lines:?}"
        );
        assert!(lines
            .iter()
            .all(|l| l.point.x.abs() < 1e-12 && l.direction.z.abs() > 1.0 - 1e-12));
        let touching = plane(v(9.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let one = plane_meets_cylinder(&k, &touching, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert!(matches!(one.unwrap(), Some(PlaneCylinder::Lines(l)) if l.len() == 1));
        let apart = plane(v(10.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let none = plane_meets_cylinder(&k, &apart, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert_eq!(none.unwrap(), None);
        // Nonsense is refused.
        let zero = plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.0);
        assert!(zero.is_err());
        let nan = plane_meets_cylinder(&k, &rib, v(f64::NAN, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert!(nan.is_err());
    }

    /// The rational quadratic arc's point at `t`.
    fn conic_at(q: &Conic2, t: f64) -> [f64; 2] {
        let (b0, b1, b2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * q.w, t * t);
        let d = b0 + b1 + b2;
        [
            (b0 * q.a[0] + b1 * q.apex[0] + b2 * q.b[0]) / d,
            (b0 * q.a[1] + b1 * q.apex[1] + b2 * q.b[1]) / d,
        ]
    }

    #[test]
    fn an_ellipse_reads_in_a_frame_as_four_exact_quarters_counter_clockwise() {
        // The tilted bore's ellipse above (semi-axes 3 / cos 30 along x', 3 along y) read in the
        // frame of the plane z = 1 (axes x and -y, so that the minor axis turns clockwise there):
        // dropped onto it, the ellipse x² / (3 / cos 30 · cos 30)² + y² / 9 = 1, a circle of 3.
        let k = kernel();
        // sin 30° and cos 30°, closed form.
        let (s, c) = (0.5, 3f64.sqrt() / 2.0);
        let tilted = plane(v(0.0, 0.0, 1.0), v(s, 0.0, c));
        let Some(PlaneCylinder::Ellipse { ellipse, .. }) =
            plane_meets_cylinder(&k, &tilted, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0).unwrap()
        else {
            panic!("no ellipse");
        };
        let frame = Frame {
            origin: v(1.0, 2.0, 1.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, -1.0, 0.0),
        };
        let quarters = ellipse_in_frame(&frame, &ellipse).unwrap();
        // Closed, each quarter ending where the next starts.
        for k in 0..4 {
            assert_eq!(quarters[k].b, quarters[(k + 1) % 4].a);
        }
        // Every point lies 3 from the centre, (-1, 2) in the frame.
        for q in &quarters {
            for i in 0..=8 {
                let [x, y] = conic_at(q, f64::from(i) / 8.0);
                let r = ((x + 1.0) * (x + 1.0) + (y - 2.0) * (y - 2.0)).sqrt();
                assert!((r - 3.0).abs() < 1e-12, "{q:?} {x} {y}");
            }
        }
        // Counter-clockwise: the shoelace sum of the quarters' ends and apexes is positive.
        let turn: f64 = quarters
            .iter()
            .map(|q| q.a[0] * q.b[1] - q.b[0] * q.a[1])
            .sum();
        assert!(turn > 0.0);
        // In the tilted plane's own frame, it is the ellipse itself: a point a quarter of the
        // way along the first quarter lies on x² / a² + y² / b² = 1.
        let own = Frame {
            origin: v(0.0, 0.0, 1.0),
            x: v(c, 0.0, -s),
            y: v(0.0, 1.0, 0.0),
        };
        let quarters = ellipse_in_frame(&own, &ellipse).unwrap();
        let (a, b) = (3.0 / c, 3.0);
        for q in &quarters {
            let [x, y] = conic_at(q, 0.25);
            assert!(
                (x * x / (a * a) + y * y / (b * b) - 1.0).abs() < 1e-12,
                "{x} {y}"
            );
        }
        // Edge-on to the frame's plane: refused.
        let side = Frame {
            origin: v(0.0, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        };
        let flat = Ellipse3 {
            centre: v(0.0, 0.0, 0.0),
            major: v(0.0, 2.0, 0.0),
            minor: v(0.0, 0.0, 0.0),
        };
        assert!(ellipse_in_frame(&side, &flat).is_err());
    }

    #[test]
    fn a_point_is_read_along_the_axis_to_a_plane_and_moved_onto_a_cylinder() {
        let k = kernel();
        // The tube's end at z = 4 and the plate's halfway plane z = 2: 2 back along +z.
        let half = plane(v(30.0, -30.0, 2.0), v(0.0, 0.0, 1.0));
        let d = along_axis_to_plane(&k, &half, v(10.0, 0.0, 4.0), v(0.0, 0.0, 5.0)).unwrap();
        assert!(d.is_some_and(|d| (d + 2.0).abs() < 1e-12), "{d:?}");
        // An axis along the plane never reaches it.
        let none = along_axis_to_plane(&k, &half, v(10.0, 0.0, 4.0), v(1.0, 0.0, 0.0)).unwrap();
        assert_eq!(none, None);
        // (6, 8, 4) is 10 from the z axis: on radius 9 it is (5.4, 7.2, 4).
        let p = onto_cylinder(v(0.0, 0.0, -7.0), v(0.0, 0.0, 2.0), 9.0, v(6.0, 8.0, 4.0)).unwrap();
        assert!((p - v(5.4, 7.2, 4.0)).length() < 1e-12, "{p:?}");
        assert!(onto_cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0, v(0.0, 0.0, 4.0)).is_err());
        assert!(onto_cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), -1.0, v(1.0, 0.0, 4.0)).is_err());
    }

    #[test]
    fn a_plane_tilted_within_the_angular_tolerance_still_meets_a_cylinder_in_its_exact_ellipse() {
        // Under a 5 degree angular tolerance. The plane through the origin with normal
        // (20, 0, 1) / √401 is tilted about 2.9 degrees off the z axis: not along it, so no lines
        // (a line along the plane at that tilt leaves the cylinder). The radius-1 cylinder about
        // z meets it in the ellipse of semi-axes 1 and 1 / cos = √401.
        let mut k = kernel();
        k.tolerances.ang_tol_deg = 5.0;
        let rib = plane(v(0.0, 0.0, 0.0), v(20.0, 0.0, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.minor.length() - 1.0).abs() < 1e-12, "{ellipse:?}");
        assert!(
            (ellipse.major.length() - 401f64.sqrt()).abs() < 401f64.sqrt() * 1e-12,
            "{ellipse:?}"
        );
        let n = rib.outward.unitize().unwrap();
        for p in [
            ellipse.centre + ellipse.major,
            ellipse.centre - ellipse.major,
            ellipse.centre + ellipse.minor,
            ellipse.centre - ellipse.minor,
        ] {
            assert!((off_z(p) - 1.0).abs() < 1e-12, "{p:?}");
            assert!(p.distance_along(rib.point, n).abs() < 1e-12, "{p:?}");
        }
        // A cut 1 in 20 off square to a radius-10 cylinder, within the angular tolerance too, is
        // the ellipse of semi-axes 10 and 10 √401 / 20, no circle of 10.
        let skew = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 20.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse, square, ..
        }) = plane_meets_cylinder(&k, &skew, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square);
        assert!((ellipse.minor.length() - 10.0).abs() < 1e-12, "{ellipse:?}");
        assert!(
            (ellipse.major.length() - 401f64.sqrt() / 2.0).abs() < 1e-12,
            "{ellipse:?}"
        );
        // 1 in 10^6 off square (tan θ = 10^-6): r·tan θ = 9e-6 for radius 9, within the zone
        // tolerance 1e-5: a circle, and tilted.
        let nearly = plane(v(0.0, 0.0, 2.0), v(0.0, 1e-6, 1.0));
        let met = plane_meets_cylinder(&k, &nearly, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0);
        assert!(
            matches!(
                met.unwrap(),
                Some(PlaneCylinder::Ellipse {
                    square: true,
                    tilted: true,
                    ..
                })
            ),
            "nearly square"
        );
    }

    #[test]
    fn a_slight_tilt_is_no_circle_when_the_rim_leaves_the_plane() {
        // A radius-9 halfway cylinder about z and a plane of slope 1 in 10^4 (normal (0, 10^-4,
        // 1)): the semi-axes 9 and 9 √(1 + 10^-8) differ by about 4.5e-8, within the zone
        // tolerance 1e-5, but the end of the round sheet (the circle of 9 square to z) leaves the
        // plane by up to 9 · 10^-4 along z: no circle.
        let k = kernel();
        let slope = plane(v(0.0, 0.0, 2.0), v(0.0, 1e-4, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &slope, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0).unwrap()
        else {
            panic!("no ellipse");
        };
        assert!(!square && tilted, "{ellipse:?}");
        assert!(ellipse.major.length() - 9.0 < 1e-7, "{ellipse:?}");
        // A radius-1 bore tilted 1 in 4096: its semi-axes 1 and √(1 + 2^-24) differ by about
        // 3e-8, but it is tilted (its two mouths through a 4 mm plate lie 4/4096 apart), and
        // r·tan θ = 1/4096 is past the zone tolerance.
        let bore = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 4096.0));
        let met = plane_meets_cylinder(&k, &bore, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert!(
            matches!(
                met.unwrap(),
                Some(PlaneCylinder::Ellipse {
                    square: false,
                    tilted: true,
                    ..
                })
            ),
            "slight bore"
        );
    }

    #[test]
    fn a_square_cut_of_a_huge_radius_is_square() {
        // r = 1e155 (r² overflows): the plane z = 2 square to the z axis meets it in the circle of
        // r, square and not tilted; its semi-axes are r long each.
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        let Some(PlaneCylinder::Ellipse {
            ellipse,
            square,
            tilted,
        }) = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155).unwrap()
        else {
            panic!("no circle");
        };
        assert!(square && !tilted, "{ellipse:?}");
        assert!(finite(ellipse.major) && finite(ellipse.minor));
        assert_eq!(ellipse.centre, v(0.0, 0.0, 2.0));
        // Slanted 1 in 20 at that radius: r·tan θ = 5e153, no circle.
        let skew = plane(v(0.0, 0.0, 2.0), v(0.0, 1.0, 20.0));
        let met = plane_meets_cylinder(&k, &skew, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155);
        assert!(matches!(
            met.unwrap(),
            Some(PlaneCylinder::Ellipse {
                square: false,
                tilted: true,
                ..
            })
        ));
    }

    #[test]
    fn an_ellipse_its_quarters_cannot_place_is_refused() {
        // A unit circle about (2^54, 0, 0), read in a frame at the origin: 2^54 ± 1 rounds to
        // 2^54 (the spacing there is 4), so every end of its quarters would have x = 2^54.
        // Refused. In a frame centred on it, it is the unit circle's quarters.
        let far = det::powi(2.0_f64, 54);
        let circle = Ellipse3 {
            centre: v(far, 0.0, 0.0),
            major: v(1.0, 0.0, 0.0),
            minor: v(0.0, 1.0, 0.0),
        };
        let frame = |x: f64| Frame {
            origin: v(x, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 1.0, 0.0),
        };
        assert!(ellipse_in_frame(&frame(0.0), &circle).is_err());
        let quarters = ellipse_in_frame(&frame(far), &circle).unwrap();
        assert_eq!(quarters[0].a, [1.0, 0.0]);
        assert_eq!(quarters[0].apex, [1.0, 1.0]);
        assert_eq!(quarters[0].b, [0.0, 1.0]);
        assert_eq!(quarters[2].a, [-1.0, 0.0]);
    }

    #[test]
    fn a_huge_radius_gives_finite_lines_along_the_axis() {
        // r = 1e155 (r² overflows): the plane x = 0 through the z axis cuts it in the lines
        // through (0, ±1e155, 0) along z.
        let k = kernel();
        let rib = plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1e155).unwrap()
        else {
            panic!("no lines");
        };
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys, vec![-1e155, 1e155], "{lines:?}");
        assert!(lines.iter().all(|l| finite(l.point) && l.point.x == 0.0));
        // Radius 9 still gives the lines through (0, ±9).
        let Some(PlaneCylinder::Lines(lines)) =
            plane_meets_cylinder(&k, &rib, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 9.0).unwrap()
        else {
            panic!("no lines");
        };
        let mut ys: Vec<f64> = lines.iter().map(|l| l.point.y).collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys, vec![-9.0, 9.0], "{lines:?}");
    }

    #[test]
    fn an_ellipse_far_from_the_origin_reads_as_the_same_quarters() {
        // A unit circle about a frame origin at (2^53, 0, 0) (where 2^53 + 1 rounds to 2^53)
        // reads as the same four quarters as the unit circle about the origin.
        let far = det::powi(2.0_f64, 53);
        let at = |x: f64| {
            let frame = Frame {
                origin: v(x, 0.0, 0.0),
                x: v(1.0, 0.0, 0.0),
                y: v(0.0, 1.0, 0.0),
            };
            let circle = Ellipse3 {
                centre: v(x, 0.0, 0.0),
                major: v(1.0, 0.0, 0.0),
                minor: v(0.0, 1.0, 0.0),
            };
            ellipse_in_frame(&frame, &circle).unwrap()
        };
        let (near_origin, far_off) = (at(0.0), at(far));
        assert_eq!(near_origin, far_off);
        assert_eq!(far_off[0].a, [1.0, 0.0]);
        assert_eq!(far_off[0].b, [0.0, 1.0]);
        assert_eq!(far_off[0].apex, [1.0, 1.0]);
    }

    #[test]
    fn a_distance_along_the_axis_too_large_to_represent_is_refused() {
        // From z = -1e308 to the plane z = 1e308 along z: 2e308, past the largest float.
        let k = kernel();
        let high = plane(v(0.0, 0.0, 1e308), v(0.0, 0.0, 1.0));
        let low = v(0.0, 0.0, -1e308);
        assert!(along_axis_to_plane(&k, &high, low, v(0.0, 0.0, 1.0)).is_err());
        // An axis along the plane is still None, and a finite crossing Some.
        assert_eq!(
            along_axis_to_plane(&k, &high, low, v(1.0, 0.0, 0.0)).unwrap(),
            None
        );
        assert_eq!(
            along_axis_to_plane(&k, &high, v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0)).unwrap(),
            Some(1e308)
        );
    }

    #[test]
    fn an_ellipse_whose_centre_would_miss_the_plane_is_refused() {
        // The plane z = 1 square to the z axis, the axis given through (0, 0, -1e16): the travel
        // 1e16 + 1 rounds to 1e16 and the centre would land at z = 0, 1 off the plane, with every
        // number finite. Refused. The same axis given through the origin, or 1e6 below it, puts
        // the centre at (0, 0, 1) exactly, square.
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 1.0), v(0.0, 0.0, 1.0));
        let far = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, -1e16), v(0.0, 0.0, 1.0), 9.0);
        assert!(
            matches!(far, Err(SolidError::InvalidInput { .. })),
            "{far:?}"
        );
        for z in [0.0, -1e6] {
            let Some(PlaneCylinder::Ellipse {
                ellipse,
                square,
                tilted,
            }) = plane_meets_cylinder(&k, &floor, v(0.0, 0.0, z), v(0.0, 0.0, 1.0), 9.0).unwrap()
            else {
                panic!("no ellipse from z = {z}");
            };
            assert_eq!(ellipse.centre, v(0.0, 0.0, 1.0));
            assert!(square && !tilted);
        }
    }

    #[test]
    fn a_tilted_circle_is_bounded_whole_not_at_points_on_it() {
        // The unit circle about the origin in the frame x = (2, 1, 2) / 3, y = (-2, 2, 1) / 3
        // (unit, at right angles; normal m = x × y = (-1, -2, 2) / 3), against the plane z = 0:
        // a point at angle t lies (2 cos t + sin t) / 3 from it, at most √(4 + 1) / 3 = √5 / 3
        // (= √(1 − (n · m)²) with n · m = 2 / 3), at t = atan(1 / 2), 26.6 degrees: between the
        // points at 0 and 45 degrees, which lie 2 / 3 and √2 / 2 from it. Eight points a quarter
        // of a right angle apart (nine along the edge, its ends one point) all lie within 0.72 of
        // the plane; the circle does not.
        let floor = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let (x, y) = (
            v(2.0, 1.0, 2.0) * (1.0 / 3.0),
            v(-2.0, 2.0, 1.0) * (1.0 / 3.0),
        );
        let off = circle_off_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0).unwrap();
        let expected = 5f64.sqrt() / 3.0;
        assert!((off - expected).abs() < 1e-15, "{off} against {expected}");
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let at = [
            (1.0, 0.0),
            (h, h),
            (0.0, 1.0),
            (-h, h),
            (-1.0, 0.0),
            (-h, -h),
            (0.0, -1.0),
            (h, -h),
        ];
        let sampled = at
            .iter()
            .map(|(c, s)| (x * *c + y * *s).z.abs())
            .fold(0.0, f64::max);
        assert!((sampled - h).abs() < 1e-15, "{sampled}");
        let tol = 0.72;
        assert!(sampled <= tol && off > tol, "{sampled} {off}");
        assert!(!circle_on_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0, tol).unwrap());
        assert!(circle_on_plane(&floor, v(0.0, 0.0, 0.0), x, y, 1.0, 0.75).unwrap());
        // The centre 0.01 off the plane adds 0.01; radius 9 scales the tilt's part.
        let off = circle_off_plane(&floor, v(5.0, -3.0, 0.01), x, y, 9.0).unwrap();
        let expected = 0.01 + 3.0 * 5f64.sqrt();
        assert!((off - expected).abs() < 1e-13, "{off} against {expected}");
    }

    #[test]
    fn a_circle_in_the_plane_is_zero_off_it_and_bad_input_is_refused() {
        // Radius 9 about (3, 4, 2) square to z, against z = 2 (either way out): 0 exactly.
        for out in [1.0, -1.0] {
            let half = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, out));
            let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
            assert_eq!(
                circle_off_plane(&half, v(3.0, 4.0, 2.0), x, y, 9.0).unwrap(),
                0.0
            );
            assert!(circle_on_plane(&half, v(3.0, 4.0, 2.0), x, y, 9.0, 0.0).unwrap());
        }
        let half = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        for r in [f64::NAN, f64::INFINITY, -1.0] {
            assert!(
                circle_off_plane(&half, v(0.0, 0.0, 2.0), x, y, r).is_err(),
                "{r}"
            );
        }
        assert!(circle_off_plane(&half, v(0.0, 0.0, 2.0), x, x, 1.0).is_err());
        assert!(circle_off_plane(
            &plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 0.0)),
            v(0.0, 0.0, 2.0),
            x,
            y,
            1.0
        )
        .is_err());
        assert!(circle_on_plane(&half, v(0.0, 0.0, 2.0), x, y, 1.0, f64::NAN).is_err());
        assert!(circle_on_plane(&half, v(0.0, 0.0, 2.0), x, y, 1.0, -1.0).is_err());
    }

    #[test]
    fn a_point_is_moved_onto_a_cylinder_whatever_point_of_the_axis_is_given() {
        // The z axis through (0, 0, 0) and through (0, 0, -1e16) (where 1e16 + 1 rounds to
        // 1e16): (6, 8, 1) is 10 from it, and on radius 9 is (5.4, 7.2, 1) either way.
        for z in [0.0, -1e16] {
            let p = onto_cylinder(v(0.0, 0.0, z), v(0.0, 0.0, 1.0), 9.0, v(6.0, 8.0, 1.0)).unwrap();
            assert!((p - v(5.4, 7.2, 1.0)).length() < 1e-12, "{z}: {p:?}");
            assert_eq!(p.z, 1.0, "{z}: {p:?}");
        }
    }

    /// A tube of radii 8 and 10 on a plate, joined on its halfway radius 9 about (3, -4).
    fn tube_circle() -> JointCircle {
        JointCircle {
            centre: Point2::new(3.0, -4.0),
            radius: 9.0,
            inner: 8.0,
            outer: 10.0,
        }
    }

    #[test]
    fn a_tubes_joint_bands_are_exact_circles_of_the_walls_radii() {
        use std::f64::consts::PI;
        let b = circle_joint_bands(&tube_circle()).unwrap();
        let area = |r: &Region2| regions_area(std::slice::from_ref(r)).unwrap();
        let close = |x: f64, y: f64| (x - y).abs() <= y * 1e-12;
        // Discs of 10, 9 and 8: 100 pi, 81 pi, 64 pi. The rim 8..9: 17 pi. Outside the wall,
        // 10..12: 44 pi. Inside the bore, 6..8: 28 pi.
        assert!(close(area(&b.outer_disc), 100.0 * PI), "{b:?}");
        assert!(close(area(&b.joint_disc), 81.0 * PI), "{b:?}");
        assert!(close(area(&b.inner_disc), 64.0 * PI), "{b:?}");
        assert!(close(area(&b.rim), 17.0 * PI), "{b:?}");
        // The wall's foot, 8..10: 36 pi.
        assert!(close(area(&b.foot), 36.0 * PI), "{b:?}");
        assert!(close(area(&b.outside), 44.0 * PI), "{b:?}");
        assert!(close(area(&b.inside), 28.0 * PI), "{b:?}");
        // Each a single full arc about the centre; holes clockwise.
        let Seg2::Arc { center, sweep, .. } = b.outside.holes[0].segs[0] else {
            panic!("{b:?}")
        };
        assert_eq!((center.x, center.y, sweep), (3.0, -4.0, -TAU));
        // A bore narrower than the wall is thick: its whole disc is the band inside it.
        let narrow = JointCircle {
            centre: Point2::new(0.0, 0.0),
            radius: 2.0,
            inner: 1.0,
            outer: 3.0,
        };
        let b = circle_joint_bands(&narrow).unwrap();
        assert!(
            b.inside.holes.is_empty() && close(area(&b.inside), PI),
            "{b:?}"
        );
    }

    #[test]
    fn nonsense_joint_circles_are_refused() {
        let c = tube_circle();
        for bad in [
            JointCircle {
                radius: f64::NAN,
                ..c
            },
            JointCircle {
                centre: Point2::new(f64::INFINITY, 0.0),
                ..c
            },
            JointCircle { inner: 0.0, ..c },
            JointCircle { radius: 11.0, ..c },
            JointCircle {
                inner: 10.0,
                radius: 10.0,
                ..c
            },
            JointCircle {
                outer: 1e308,
                radius: 1e308,
                ..c
            },
        ] {
            assert!(circle_joint_bands(&bad).is_err(), "{bad:?}");
        }
        let b = circle_joint_bands(&c).unwrap();
        assert!(band_coverage(&[], &b.outside, f64::NAN).is_err());
        assert!(area_left(&[], -1.0).is_err());
    }

    #[test]
    fn a_band_is_covered_whole_in_part_or_not_at_all() {
        let c = tube_circle();
        let b = circle_joint_bands(&c).unwrap();
        // All of the ring outside the wall; half its width (10..11); nothing; a sliver of area
        // 1e-14 against a tolerance of 1e-6 (1e-12 of area) is nothing.
        assert_eq!(
            band_coverage(std::slice::from_ref(&b.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        let half = circle_joint_bands(&JointCircle {
            inner: 9.0,
            radius: 9.5,
            ..c
        })
        .unwrap();
        // The ring 10..11 (the band outside a wall of radii 9 and 10).
        assert_eq!(
            band_coverage(std::slice::from_ref(&half.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Part
        );
        assert_eq!(
            band_coverage(&[], &b.outside, 1e-6).unwrap(),
            Coverage::Clear
        );
        let sliver = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: Point2::new(0.0, 0.0),
                        b: Point2::new(1e-7, 0.0),
                    },
                    Seg2::Line {
                        a: Point2::new(1e-7, 0.0),
                        b: Point2::new(1e-7, 1e-7),
                    },
                    Seg2::Line {
                        a: Point2::new(1e-7, 1e-7),
                        b: Point2::new(0.0, 0.0),
                    },
                ],
            },
            holes: Vec::new(),
        };
        assert_eq!(
            band_coverage(std::slice::from_ref(&sliver), &b.outside, 1e-6).unwrap(),
            Coverage::Clear
        );
        // What is left filled over: the disc of 10 counts, the sliver does not.
        let left = area_left(std::slice::from_ref(&b.outer_disc), 1e-6).unwrap();
        assert!(
            (left - 100.0 * std::f64::consts::PI).abs() < 1e-10,
            "{left}"
        );
        assert_eq!(area_left(std::slice::from_ref(&sliver), 1e-6).unwrap(), 0.0);
    }

    #[test]
    fn a_band_is_whole_only_within_tol_times_its_perimeter() {
        // The ring 10..12 outside the tube's wall, perimeter 2 pi (10 + 12) = 44 pi, at tol 1e-6:
        // the allowance is 44 pi 1e-6 (about 1.382e-4). Covered to 12 - d, the sheet misses
        // pi (144 - (12 - d)²) = pi d (24 - d). d = 1.7e-6 misses about 1.282e-4, under it:
        // whole. d = 2e-6 misses about 1.508e-4, 9 % over it: part. The old rule (a millionth of
        // the band's 44 pi) allowed the same 1.382e-4 whatever tol was; at tol 1e-7 the
        // allowance is a tenth of it and d = 2e-7 is part too.
        let c = tube_circle();
        let b = circle_joint_bands(&c).unwrap();
        let short = |d: f64| Region2 {
            outer: circle_loop(c.centre, 12.0 - d),
            holes: vec![circle_loop(c.centre, 10.0).reversed()],
        };
        assert_eq!(
            band_coverage(std::slice::from_ref(&b.outside), &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(1.7e-6)], &b.outside, 1e-6).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(2e-6)], &b.outside, 1e-6).unwrap(),
            Coverage::Part
        );
        assert_eq!(
            band_coverage(&[short(1.7e-7)], &b.outside, 1e-7).unwrap(),
            Coverage::Whole
        );
        assert_eq!(
            band_coverage(&[short(2e-7)], &b.outside, 1e-7).unwrap(),
            Coverage::Part
        );
    }

    /// A rectangle's four corners in order.
    fn quad(a: Point3, b: Point3, c: Point3, d: Point3) -> Vec<Point3> {
        vec![a, b, c, d]
    }

    /// The joint lines of `sheets` (each with its halfway plane) where each of `meetings` (two
    /// sheet indices each) meets, the line from the two sheets' planes.
    fn lines_of(sheets: &[(Vec<Point3>, OutwardPlane)], meetings: &[[usize; 2]]) -> Vec<JointLine> {
        let k = kernel();
        let on: Vec<SheetOnPlane> = sheets
            .iter()
            .map(|(c, p)| SheetOnPlane {
                corners: c,
                curves: &[],
                plane: *p,
            })
            .collect();
        let m: Vec<Meeting> = meetings
            .iter()
            .map(|[a, b]| Meeting {
                line: planes_meeting(&k, &sheets[*a].1, &sheets[*b].1)
                    .unwrap()
                    .unwrap(),
                sheets: vec![*a, *b],
            })
            .collect();
        joint_lines(&k, &on, &m).unwrap()
    }

    /// Whether the line's ends are `p` and `q`, either way round.
    fn ends_are(j: &JointLine, p: Point3, q: Point3) -> bool {
        let [a, b] = j.ends;
        let at = |x: Point3, y: Point3| (x - y).length() < 1e-9;
        (at(a, p) && at(b, q)) || (at(a, q) && at(b, p))
    }

    #[test]
    fn two_sheets_ending_on_one_line_are_a_corner_from_end_to_end() {
        // A floor sheet at z = 1 and a wall sheet at x = 1, each with an edge on x = 1, z = 1
        // from y = 1 to 40 (as an L's joint leaves them): one corner, those ends.
        let floor = (
            quad(
                v(1.0, 1.0, 1.0),
                v(40.0, 1.0, 1.0),
                v(40.0, 40.0, 1.0),
                v(1.0, 40.0, 1.0),
            ),
            plane(v(0.0, 0.0, 1.0), v(0.0, 0.0, -1.0)),
        );
        let wall = (
            quad(
                v(1.0, 1.0, 1.0),
                v(1.0, 40.0, 1.0),
                v(1.0, 40.0, 30.0),
                v(1.0, 1.0, 30.0),
            ),
            plane(v(1.0, 0.0, 0.0), v(-1.0, 0.0, 0.0)),
        );
        let got = lines_of(&[floor, wall], &[[0, 1]]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Corner, vec![0, 1])
        );
        assert!(
            ends_are(&got[0], v(1.0, 1.0, 1.0), v(1.0, 40.0, 1.0)),
            "{got:?}"
        );
    }

    #[test]
    fn crossing_ribs_on_a_split_floor_are_two_tees_and_a_cross() {
        // The sheets two ribs crossing on a floor leave: the floor's four quarters at z = 2 and
        // the ribs' halves, all reaching the lines x = 0, y = 0 and z = 2 (from x, y = -50 to 50;
        // the ribs up to z = 24). Each quarter meets the rib halves beside it, and each rib half
        // the two across.
        let floor = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, -1.0));
        let (along_x, along_y) = (
            plane(v(0.0, 0.0, 0.0), v(0.0, -1.0, 0.0)),
            plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)),
        );
        let sq = |x0: f64, y0: f64| {
            quad(
                v(x0, y0, 2.0),
                v(x0 + 50.0, y0, 2.0),
                v(x0 + 50.0, y0 + 50.0, 2.0),
                v(x0, y0 + 50.0, 2.0),
            )
        };
        let rib_x = |x0: f64| {
            quad(
                v(x0, 0.0, 2.0),
                v(x0 + 50.0, 0.0, 2.0),
                v(x0 + 50.0, 0.0, 24.0),
                v(x0, 0.0, 24.0),
            )
        };
        let rib_y = |y0: f64| {
            quad(
                v(0.0, y0, 2.0),
                v(0.0, y0 + 50.0, 2.0),
                v(0.0, y0 + 50.0, 24.0),
                v(0.0, y0, 24.0),
            )
        };
        let sheets = [
            (sq(-50.0, 0.0), floor),
            (sq(0.0, 0.0), floor),
            (sq(-50.0, -50.0), floor),
            (sq(0.0, -50.0), floor),
            (rib_x(-50.0), along_x),
            (rib_x(0.0), along_x),
            (rib_y(0.0), along_y),
            (rib_y(-50.0), along_y),
        ];
        let meetings = [
            [0, 4],
            [2, 4],
            [1, 5],
            [3, 5],
            [0, 6],
            [1, 6],
            [2, 7],
            [3, 7],
            [4, 6],
            [4, 7],
            [5, 6],
            [5, 7],
        ];
        let got = lines_of(&sheets, &meetings);
        assert_eq!(got.len(), 3, "{got:?}");
        let find = |p: Point3, q: Point3| {
            got.iter()
                .find(|j| ends_are(j, p, q))
                .unwrap_or_else(|| panic!("{got:?}"))
        };
        let tee_x = find(v(-50.0, 0.0, 2.0), v(50.0, 0.0, 2.0));
        assert_eq!(
            (tee_x.meet, tee_x.sheets.clone()),
            (WallsMeet::Tee, vec![0, 1, 2, 3, 4, 5])
        );
        let tee_y = find(v(0.0, -50.0, 2.0), v(0.0, 50.0, 2.0));
        assert_eq!(
            (tee_y.meet, tee_y.sheets.clone()),
            (WallsMeet::Tee, vec![0, 1, 2, 3, 6, 7])
        );
        let cross = find(v(0.0, 0.0, 2.0), v(0.0, 0.0, 24.0));
        assert_eq!(
            (cross.meet, cross.sheets.clone()),
            (WallsMeet::Cross, vec![4, 5, 6, 7])
        );
    }

    #[test]
    fn a_line_across_a_sheet_runs_on_past_both_sides_and_a_sheet_out_of_reach_is_no_joint() {
        // A whole floor at z = 2 and a rib from x = -20 to 20 carried down onto it: the line
        // y = 0, z = 2 runs across the floor's interior, so the floor runs on past it on both
        // sides: a T, from the rib's one end to its other.
        let floor = (
            quad(
                v(-50.0, -50.0, 2.0),
                v(50.0, -50.0, 2.0),
                v(50.0, 50.0, 2.0),
                v(-50.0, 50.0, 2.0),
            ),
            plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0)),
        );
        let rib = (
            quad(
                v(-20.0, 0.0, 2.0),
                v(20.0, 0.0, 2.0),
                v(20.0, 0.0, 24.0),
                v(-20.0, 0.0, 24.0),
            ),
            plane(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
        );
        let got = lines_of(&[floor.clone(), rib], &[[0, 1]]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Tee, vec![0, 1])
        );
        assert!(
            ends_are(&got[0], v(-20.0, 0.0, 2.0), v(20.0, 0.0, 2.0)),
            "{got:?}"
        );
        // The rib's sheet stopping at z = 4, short of the floor's plane, and the floor with no
        // edge on the line: no sheet's edge lies on it, so there is no joint.
        let short = (
            quad(
                v(-20.0, 0.0, 4.0),
                v(20.0, 0.0, 4.0),
                v(20.0, 0.0, 24.0),
                v(-20.0, 0.0, 24.0),
            ),
            plane(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
        );
        assert!(lines_of(&[floor.clone(), short.clone()], &[[0, 1]]).is_empty());
        // The floor's two halves moved onto the line from either side, the rib short of it:
        // one wall on the line, no joint.
        let half = |y0: f64, y1: f64| {
            (
                quad(
                    v(-50.0, y0, 2.0),
                    v(50.0, y0, 2.0),
                    v(50.0, y1, 2.0),
                    v(-50.0, y1, 2.0),
                ),
                floor.1,
            )
        };
        assert!(lines_of(
            &[half(-50.0, 0.0), half(0.0, 50.0), short],
            &[[0, 2], [1, 2]]
        )
        .is_empty());
    }

    /// A floor half at z = 2 from y = `y0` to `y1`, x -50 to 50.
    fn floor_half(y0: f64, y1: f64) -> (Vec<Point3>, OutwardPlane) {
        (
            quad(
                v(-50.0, y0, 2.0),
                v(50.0, y0, 2.0),
                v(50.0, y1, 2.0),
                v(-50.0, y1, 2.0),
            ),
            plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0)),
        )
    }

    /// A rib sheet in the plane y = 0 from x = `x0` to `x1` and z = `z0` to `z1`.
    fn rib_on_y0(x0: f64, x1: f64, z0: f64, z1: f64) -> (Vec<Point3>, OutwardPlane) {
        (
            quad(
                v(x0, 0.0, z0),
                v(x1, 0.0, z0),
                v(x1, 0.0, z1),
                v(x0, 0.0, z1),
            ),
            plane(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
        )
    }

    #[test]
    fn a_joint_line_is_only_as_long_as_two_walls_share_it() {
        // A floor split on y = 0 (its halves' edges on y = 0, z = 2 from x = -50 to 50) and a rib
        // from x = -20 to 20 standing on that line: the floor alone lies on it past the rib's
        // ends, so the T is the rib's 40, (-20, 0, 2) to (20, 0, 2), as for the floor unsplit.
        let got = lines_of(
            &[
                floor_half(-50.0, 0.0),
                floor_half(0.0, 50.0),
                rib_on_y0(-20.0, 20.0, 2.0, 24.0),
            ],
            &[[0, 2], [1, 2]],
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Tee, vec![0, 1, 2])
        );
        assert!(
            ends_are(&got[0], v(-20.0, 0.0, 2.0), v(20.0, 0.0, 2.0)),
            "{got:?}"
        );
        // A rib under the whole split floor (z = -20 to 2, x = -50 to 50) and a short one above
        // it (x = -20 to 20, z = 2 to 24), both in the plane y = 0: one wall, running on past the
        // line on both sides only from x = -20 to 20. An X there, a T either side of it.
        let got = lines_of(
            &[
                floor_half(-50.0, 0.0),
                floor_half(0.0, 50.0),
                rib_on_y0(-50.0, 50.0, -20.0, 2.0),
                rib_on_y0(-20.0, 20.0, 2.0, 24.0),
            ],
            &[[0, 2], [1, 2], [0, 3], [1, 3]],
        );
        assert_eq!(got.len(), 3, "{got:?}");
        let find = |p: Point3, q: Point3| {
            got.iter()
                .find(|j| ends_are(j, p, q))
                .map_or_else(|| panic!("{got:?}"), |j| (j.meet, j.sheets.clone()))
        };
        assert_eq!(
            find(v(-50.0, 0.0, 2.0), v(-20.0, 0.0, 2.0)),
            (WallsMeet::Tee, vec![0, 1, 2])
        );
        assert_eq!(
            find(v(-20.0, 0.0, 2.0), v(20.0, 0.0, 2.0)),
            (WallsMeet::Cross, vec![0, 1, 2, 3])
        );
        assert_eq!(
            find(v(20.0, 0.0, 2.0), v(50.0, 0.0, 2.0)),
            (WallsMeet::Tee, vec![0, 1, 2])
        );
        // Two walls whose edges on one line only touch end to end (x = 0 to 10 and 10 to 20)
        // share no length of it: no joint.
        let floor = (
            quad(
                v(0.0, 0.0, 2.0),
                v(10.0, 0.0, 2.0),
                v(10.0, 30.0, 2.0),
                v(0.0, 30.0, 2.0),
            ),
            plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0)),
        );
        assert!(lines_of(&[floor, rib_on_y0(10.0, 20.0, 2.0, 24.0)], &[[0, 1]]).is_empty());
    }

    #[test]
    fn a_corner_a_rounding_error_off_the_line_does_not_lose_the_sheets_inside() {
        // An L-shaped floor at z = 0: (0, e), (10, -e), (10, -10), (20, -10), (20, 10), (0, 10),
        // e = 1e-12, within the zone tolerance of y = 0. Its edge from (0, e) to (10, -e) lies on
        // the line y = 0, and the line runs across its interior from x = 10 to 20. A rib in the
        // plane y = 0 from x = 10 to 20 stands there: a T from (10, 0, 0) to (20, 0, 0), the floor
        // running on past it on both sides. The same with e the other way round.
        for e in [1e-12, -1e-12] {
            let floor = (
                vec![
                    v(0.0, e, 0.0),
                    v(10.0, -e, 0.0),
                    v(10.0, -10.0, 0.0),
                    v(20.0, -10.0, 0.0),
                    v(20.0, 10.0, 0.0),
                    v(0.0, 10.0, 0.0),
                ],
                plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0)),
            );
            let got = lines_of(&[floor, rib_on_y0(10.0, 20.0, 0.0, 20.0)], &[[0, 1]]);
            assert_eq!(got.len(), 1, "{e}: {got:?}");
            assert_eq!(
                (got[0].meet, got[0].sheets.clone()),
                (WallsMeet::Tee, vec![0, 1]),
                "{e}"
            );
            assert!(
                ends_are(&got[0], v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0)),
                "{e}: {got:?}"
            );
        }
    }

    #[test]
    fn nonsense_for_joint_lines_is_refused() {
        let k = kernel();
        let corners = quad(
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
        );
        let p = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let sheet = SheetOnPlane {
            corners: &corners,
            curves: &[],
            plane: p,
        };
        let line = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let meet = |sheets: Vec<usize>| Meeting { line, sheets };
        // A meeting naming a sheet past those given, or more sheets than are given.
        assert!(joint_lines(&k, &[sheet], &[meet(vec![0, 1])]).is_err());
        assert!(joint_lines(&k, &[sheet], &[meet(vec![0, 0])]).is_err());
        // More sheets or meetings than MAX_SHEETS.
        let many = vec![sheet; MAX_SHEETS + 1];
        assert!(joint_lines(&k, &many, &[meet(vec![0])]).is_err());
        let meetings = vec![meet(vec![0]); MAX_SHEETS + 1];
        assert!(joint_lines(&k, &[sheet], &meetings).is_err());
        assert!(joint_lines(&k, &many[..MAX_SHEETS], &[meet(vec![0])]).is_ok());
        // Two corners are no sheet.
        let two = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)];
        let thin = SheetOnPlane {
            corners: &two,
            curves: &[],
            plane: p,
        };
        assert!(joint_lines(&k, &[thin], &[meet(vec![0])]).is_err());
        // A corner or a line that is not finite.
        let bad = quad(
            v(f64::NAN, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
        );
        let nan = SheetOnPlane {
            corners: &bad,
            curves: &[],
            plane: p,
        };
        assert!(joint_lines(&k, &[nan], &[meet(vec![0])]).is_err());
        let far = Meeting {
            line: Line3 {
                point: v(f64::INFINITY, 0.0, 0.0),
                direction: v(1.0, 0.0, 0.0),
            },
            sheets: vec![0],
        };
        assert!(joint_lines(&k, &[sheet], &[far]).is_err());
        // A direction of zero length.
        let still = Meeting {
            line: Line3 {
                point: v(0.0, 0.0, 0.0),
                direction: v(0.0, 0.0, 0.0),
            },
            sheets: vec![0],
        };
        assert!(joint_lines(&k, &[sheet], &[still]).is_err());
        // Nothing given, nothing found.
        assert!(joint_lines(&k, &[], &[]).unwrap().is_empty());
        // A sheet whose plane has a normal of zero length is refused even when no meeting names
        // it; with a good normal and no meeting, nothing is found.
        let flat = SheetOnPlane {
            corners: &corners,
            curves: &[],
            plane: plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0)),
        };
        assert!(matches!(
            joint_lines(&k, &[flat], &[]),
            Err(SolidError::InvalidInput {
                reason: "a sheet's plane has a normal of zero length",
                ..
            })
        ));
        assert!(joint_lines(&k, &[sheet], &[]).unwrap().is_empty());
        // The counts alone, as a caller checks them before copying: one sheet of 4 corners and a
        // meeting naming it fit; MAX_CORNERS + 1 corners, two corners, or a meeting naming two
        // sheets of one do not.
        assert!(joint_lines_counts([4].into_iter(), [1].into_iter()).is_ok());
        assert!(joint_lines_counts([MAX_CORNERS].into_iter(), [1].into_iter()).is_ok());
        assert!(joint_lines_counts([MAX_CORNERS + 1].into_iter(), [1].into_iter()).is_err());
        assert!(joint_lines_counts([2].into_iter(), [1].into_iter()).is_err());
        assert!(joint_lines_counts([4].into_iter(), [2].into_iter()).is_err());
        assert!(
            joint_lines_counts(core::iter::repeat_n(4, MAX_SHEETS + 1), core::iter::empty())
                .is_err()
        );
        assert!(
            joint_lines_counts([4].into_iter(), core::iter::repeat_n(1, MAX_SHEETS + 1)).is_err()
        );
    }

    /// A floor at z = 2 (x, y -50 to 50) and a rib in the plane y = 0 from x = 0 to 40 standing on
    /// it (z 2 to 24), the line y = 0, z = 2 their meeting.
    fn floor_and_rib() -> [(Vec<Point3>, OutwardPlane); 2] {
        [
            (
                quad(
                    v(-50.0, -50.0, 2.0),
                    v(50.0, -50.0, 2.0),
                    v(50.0, 50.0, 2.0),
                    v(-50.0, 50.0, 2.0),
                ),
                plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0)),
            ),
            rib_on_y0(0.0, 40.0, 2.0, 24.0),
        ]
    }

    #[test]
    fn two_ribs_a_fraction_of_a_degree_apart_through_one_point_are_two_joints() {
        // The floor and rib of `floor_and_rib`, and a second rib from the origin the other way,
        // along (-200, -1, 0): atan(1 / 200) = 0.29 degrees off the first rib's line, inside the
        // 0.5 degree angular tolerance. Its edge on the floor runs from (0, 0, 2) to
        // (-40, -0.2, 2), 0.2 off the first rib's line at its far end, far outside the zone
        // tolerance, so the two meetings are two lines: a T of the floor and each rib, each from
        // the origin to the rib's far end.
        let [floor, rib] = floor_and_rib();
        let other = (
            quad(
                v(0.0, 0.0, 2.0),
                v(-40.0, -0.2, 2.0),
                v(-40.0, -0.2, 24.0),
                v(0.0, 0.0, 24.0),
            ),
            plane(v(0.0, 0.0, 0.0), v(1.0, -200.0, 0.0)),
        );
        let got = lines_of(&[floor, rib, other], &[[0, 1], [0, 2]]);
        assert_eq!(got.len(), 2, "{got:?}");
        let find = |p: Point3, q: Point3| {
            got.iter()
                .find(|j| ends_are(j, p, q))
                .map_or_else(|| panic!("{got:?}"), |j| (j.meet, j.sheets.clone()))
        };
        assert_eq!(
            find(v(0.0, 0.0, 2.0), v(40.0, 0.0, 2.0)),
            (WallsMeet::Tee, vec![0, 1])
        );
        assert_eq!(
            find(v(0.0, 0.0, 2.0), v(-40.0, -0.2, 2.0)),
            (WallsMeet::Tee, vec![0, 2])
        );
    }

    #[test]
    fn joint_lines_stops_when_cancelled_and_reads_the_same_when_not() {
        // The floor and rib of `floor_and_rib`: one meeting, one line, cuts at x = -50, 0, 40 and
        // 50. A token cancelled before the call stops it; one cancelled from its seventh poll (the
        // call, its two sheets and its meeting checked, the meeting, the line, then the first
        // stretch of it) stops it in the loop over the line's stretches; one that only counts
        // gives the T from (0, 0, 2) to (40, 0, 2).
        let sheets = floor_and_rib();
        let on: Vec<SheetOnPlane> = sheets
            .iter()
            .map(|(c, p)| SheetOnPlane {
                corners: c,
                curves: &[],
                plane: *p,
            })
            .collect();
        let read = |token: CancelToken| {
            let mut k = kernel();
            let line = planes_meeting(&k, &sheets[0].1, &sheets[1].1)
                .unwrap()
                .unwrap();
            k.set_cancel_token(token);
            joint_lines(
                &k,
                &on,
                &[Meeting {
                    line,
                    sheets: vec![0, 1],
                }],
            )
        };
        let now = CancelToken::new();
        now.cancel();
        assert!(matches!(read(now), Err(SolidError::Cancelled { .. })));
        assert!(matches!(
            read(CancelToken::after_polls(7)),
            Err(SolidError::Cancelled { .. })
        ));
        let got = read(CancelToken::after_polls(u64::MAX)).unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Tee, vec![0, 1])
        );
        assert!(
            ends_are(&got[0], v(0.0, 0.0, 2.0), v(40.0, 0.0, 2.0)),
            "{got:?}"
        );
    }

    /// `sheets` (each with its halfway plane) read by `kernel` with `meetings`, each a line and
    /// the sheets on it.
    fn read_with(
        k: &Kernel,
        sheets: &[(Vec<Point3>, OutwardPlane)],
        meetings: &[(Line3, Vec<usize>)],
    ) -> Result<Vec<JointLine>> {
        let on: Vec<SheetOnPlane> = sheets
            .iter()
            .map(|(c, p)| SheetOnPlane {
                corners: c,
                curves: &[],
                plane: *p,
            })
            .collect();
        let m: Vec<Meeting> = meetings
            .iter()
            .map(|(line, sheets)| Meeting {
                line: *line,
                sheets: sheets.clone(),
            })
            .collect();
        joint_lines(k, &on, &m)
    }

    #[test]
    fn a_normal_or_direction_too_long_to_square_keeps_its_direction() {
        // (0, 0, 1e200) is finite, but its square overflows: made unit through its squared
        // length it is (0, 0, 0). Scaled by its largest coordinate first it is (0, 0, 1): square
        // to a wall at x = 0, and the floor of `floor_and_rib` with that normal, read along the
        // line with a direction of (1e200, 0, 0), is the same T from (0, 0, 2) to (40, 0, 2).
        let k = kernel();
        let up = v(0.0, 0.0, 1e200);
        let wall = plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let got = planes_angle(&k, &plane(v(0.0, 0.0, 2.0), up), &wall).unwrap();
        assert!(
            got.square && (got.angle - crate::math::PI * 0.5).abs() < 1e-12,
            "{got:?}"
        );
        let [floor, rib] = floor_and_rib();
        let line = planes_meeting(&k, &floor.1, &rib.1).unwrap().unwrap();
        let huge = (floor.0.clone(), plane(floor.1.point, up));
        let long = Line3 {
            point: line.point,
            direction: line.direction * 1e200,
        };
        for (sheets, line) in [
            ([floor.clone(), rib.clone()], line),
            ([huge, rib.clone()], long),
        ] {
            let got = read_with(&k, &sheets, &[(line, vec![0, 1])]).unwrap();
            assert_eq!(got.len(), 1, "{got:?}");
            assert_eq!(
                (got[0].meet, got[0].sheets.clone()),
                (WallsMeet::Tee, vec![0, 1])
            );
            assert!(
                ends_are(&got[0], v(0.0, 0.0, 2.0), v(40.0, 0.0, 2.0)),
                "{got:?}"
            );
        }
    }

    #[test]
    fn a_floor_far_from_the_origin_reads_as_at_the_origin() {
        // A floor 1 x 1 at z = 0 and a wall at y = 0 standing on its edge there, from x = 0 to 1:
        // an L from (0, 0, 0) to (1, 0, 0). Moved by (2^30, 2^30, 0), the floor's corners' cross
        // products about the origin are about 2^60 and their sum, twice its area, rounds to 0;
        // about its first corner the floor keeps its area, and the L is the same one moved.
        let k = kernel();
        let at = |o: Point3| {
            let floor = (
                quad(
                    o,
                    o + v(1.0, 0.0, 0.0),
                    o + v(1.0, 1.0, 0.0),
                    o + v(0.0, 1.0, 0.0),
                ),
                plane(o, v(0.0, 0.0, 1.0)),
            );
            let wall = (
                quad(
                    o,
                    o + v(1.0, 0.0, 0.0),
                    o + v(1.0, 0.0, 1.0),
                    o + v(0.0, 0.0, 1.0),
                ),
                plane(o, v(0.0, -1.0, 0.0)),
            );
            let line = planes_meeting(&k, &floor.1, &wall.1).unwrap().unwrap();
            read_with(&k, &[floor, wall], &[(line, vec![0, 1])]).unwrap()
        };
        let far = v(1_073_741_824.0, 1_073_741_824.0, 0.0);
        for o in [v(0.0, 0.0, 0.0), far] {
            let got = at(o);
            assert_eq!(got.len(), 1, "{o:?}: {got:?}");
            assert_eq!(
                (got[0].meet, got[0].sheets.clone()),
                (WallsMeet::Corner, vec![0, 1])
            );
            assert!(ends_are(&got[0], o, o + v(1.0, 0.0, 0.0)), "{o:?}: {got:?}");
        }
    }

    #[test]
    fn two_corners_on_one_line_are_one_only_when_their_walls_match_one_to_one() {
        // Two L stretches side by side on the x axis, each two walls through the axis turned
        // about it: from x = 0 to 10 at 0 and 0.8 degrees (each wall ending on the axis, the one
        // at 0.8 the other way), from x = 10 to 20 at 0.4 and 90 degrees. Within the 0.5 degree
        // angular tolerance the 0.4 degree wall holds both the 0 and the 0.8 degree ones, but
        // nothing holds the 90 degree wall: two corners, not one. The two walls of each stretch
        // turned together instead (0 and 90, 0.4 and 90.4 degrees: each matches one) are one.
        // cos and sin of 0.4 degrees 0.9999756307053947, 0.0069812602979615525; of 0.8 degrees
        // 0.9999025240093042, 0.013962180339145272.
        let (c4, s4) = (0.999_975_630_705_394_7, 0.006_981_260_297_961_552_5);
        let (c8, s8) = (0.999_902_524_009_304_2, 0.013_962_180_339_145_272);
        // A wall from x = `x0` to `x1` reaching 10 from the axis along (0, `y`, `z`).
        let wall = |x0: f64, x1: f64, y: f64, z: f64| {
            (
                quad(
                    v(x0, 0.0, 0.0),
                    v(x1, 0.0, 0.0),
                    v(x1, 10.0 * y, 10.0 * z),
                    v(x0, 10.0 * y, 10.0 * z),
                ),
                plane(v(0.0, 0.0, 0.0), v(0.0, -z, y)),
            )
        };
        let axis = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let k = kernel();
        let apart = [
            wall(0.0, 10.0, 1.0, 0.0),
            wall(0.0, 10.0, -c8, -s8),
            wall(10.0, 20.0, c4, s4),
            wall(10.0, 20.0, 0.0, 1.0),
        ];
        let got = read_with(&k, &apart, &[(axis, vec![0, 1]), (axis, vec![2, 3])]).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().all(|j| j.meet == WallsMeet::Corner), "{got:?}");
        assert_eq!(
            (got[0].sheets.clone(), got[1].sheets.clone()),
            (vec![0, 1], vec![2, 3])
        );
        assert!(
            ends_are(&got[0], v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)),
            "{got:?}"
        );
        assert!(
            ends_are(&got[1], v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0)),
            "{got:?}"
        );
        let together = [
            wall(0.0, 10.0, 1.0, 0.0),
            wall(0.0, 10.0, 0.0, 1.0),
            wall(10.0, 20.0, c4, s4),
            wall(10.0, 20.0, -s4, c4),
        ];
        let got = read_with(&k, &together, &[(axis, vec![0, 1]), (axis, vec![2, 3])]).unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Corner, vec![0, 1, 2, 3])
        );
        assert!(
            ends_are(&got[0], v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0)),
            "{got:?}"
        );
    }

    #[test]
    fn an_edge_longer_than_the_tolerance_is_not_lost_where_cuts_are_merged() {
        // A zone tolerance of 1. On the x axis: a floor at z = 0 with its edge from x = 0 to 10
        // (on the side y > 0), a second floor in that plane with its edge from 2 to 10 (y < 0),
        // and a rib at y = 0 standing on the axis from x = 1 to 2.5. The cuts 0, 1, 2, 2.5 and 10
        // merge into 0, 2 and 10. The rib's 1.5 is more than the tolerance: with its ends moved to
        // the cuts they were merged into (0 and 2) it is on [0, 2], with the first floor alone
        // there, an L from (0, 0, 0) to (2, 0, 0). Read with its own ends it covered the middle of
        // neither stretch and the joint was lost.
        let mut k = kernel();
        k.tolerances.zone_tol_3d = 1.0;
        let floor = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let sheets = [
            (
                quad(
                    v(0.0, 0.0, 0.0),
                    v(10.0, 0.0, 0.0),
                    v(10.0, 10.0, 0.0),
                    v(0.0, 10.0, 0.0),
                ),
                floor,
            ),
            (
                quad(
                    v(2.0, 0.0, 0.0),
                    v(2.0, -10.0, 0.0),
                    v(10.0, -10.0, 0.0),
                    v(10.0, 0.0, 0.0),
                ),
                floor,
            ),
            rib_on_y0(1.0, 2.5, 0.0, 10.0),
        ];
        let axis = Line3 {
            point: v(0.0, 0.0, 0.0),
            direction: v(1.0, 0.0, 0.0),
        };
        let got = read_with(&k, &sheets, &[(axis, vec![0, 2]), (axis, vec![1, 2])]).unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].meet, got[0].sheets.clone()),
            (WallsMeet::Corner, vec![0, 2])
        );
        assert!(
            ends_are(&got[0], v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0)),
            "{got:?}"
        );
    }

    #[test]
    fn a_cancelled_read_stops_before_it_checks_the_sheets() {
        // One good sheet and no meeting: nothing to find, but a token cancelled before the call
        // stops it before the sheets are checked; uncancelled, nothing is found.
        let corners = quad(
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
        );
        let sheets = [(corners, plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0)))];
        let mut k = kernel();
        let now = CancelToken::new();
        now.cancel();
        k.set_cancel_token(now);
        assert!(matches!(
            read_with(&k, &sheets, &[]),
            Err(SolidError::Cancelled { .. })
        ));
        assert!(read_with(&kernel(), &sheets, &[]).unwrap().is_empty());
    }

    #[test]
    fn the_angle_between_planes_is_read_up_to_a_right_angle_and_square_within_tolerance() {
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        // Square: a wall's plane x = 0, whichever way it faces.
        for n in [v(1.0, 0.0, 0.0), v(-3.0, 0.0, 0.0)] {
            let got = planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), n)).unwrap();
            assert!(
                got.square && (got.angle - crate::math::PI * 0.5).abs() < 1e-12,
                "{got:?}"
            );
        }
        // The normal (0, 3, 4) / 5 is cos = 0.8 from the floor's: acos 0.8 = 0.6435011087932844,
        // whichever way either faces; not square.
        for n in [v(0.0, 3.0, 4.0), v(0.0, -3.0, -4.0)] {
            let got = planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), n)).unwrap();
            assert!(
                !got.square && (got.angle - 0.643_501_108_793_284_4).abs() < 1e-12,
                "{got:?}"
            );
        }
        // Parallel: 0. Within the angular tolerance (0.5 degrees) of square: square.
        let got = planes_angle(&k, &floor, &plane(v(0.0, 0.0, 9.0), v(0.0, 0.0, -1.0))).unwrap();
        assert!(!got.square && got.angle.abs() < 1e-12, "{got:?}");
        // (1, 0, 0.005) is atan(1 / 0.005) = pi / 2 - atan(0.005) = 1.5657963684609383 from the
        // floor's normal: 0.29 degrees off square, square.
        let nearly =
            planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.005))).unwrap();
        assert!(
            nearly.square && (nearly.angle - 1.565_796_368_460_938_3).abs() < 1e-12,
            "{nearly:?}"
        );
        // Square means |cos| <= sin 0.5 degrees = 0.0087265: (1, 0, 0.0085) has cos 0.0084997
        // (just inside), (1, 0, 0.0090) cos 0.0089996 (just outside).
        let inside =
            planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0085))).unwrap();
        assert!(inside.square, "{inside:?}");
        let outside =
            planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0090))).unwrap();
        assert!(!outside.square, "{outside:?}");
        // Parallel to precision: the floor and a plane facing the other way (angle 0), and one
        // whose normal is off by rounding. A slight kink, 0.3 degrees (inside the angular
        // tolerance, so the planes meet in no joint line), is not parallel.
        assert!(
            got.parallel && !inside.parallel && !nearly.parallel,
            "{got:?}"
        );
        let rounding =
            planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(1e-15, -1e-15, 1.0))).unwrap();
        assert!(rounding.parallel, "{rounding:?}");
        let kink =
            planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(0.005_236, 0.0, 1.0))).unwrap();
        assert!(!kink.parallel && !kink.square, "{kink:?}");
        // Nonsense is refused.
        assert!(planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0))).is_err());
        assert!(planes_angle(&k, &floor, &plane(v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 1.0))).is_err());
    }

    #[test]
    fn root_fillet_reconstructs_sharp_root_edge_strips_and_wedge() {
        let k = kernel();
        // R2 concave root fillet between floor top z = 4 (+Z) and rib left x = 28.5 (-X),
        // running y = 0..100: axis at (26.5, 0, 6) along +Y, tangent edges at (26.5, y, 4) and
        // (28.5, y, 6).
        let floor = plane(v(0.0, 0.0, 4.0), v(0.0, 0.0, 1.0));
        let rib = plane(v(28.5, 0.0, 10.0), v(-1.0, 0.0, 0.0));
        let cyl = CylinderFace {
            axis_point: v(26.5, 0.0, 6.0),
            axis: v(0.0, 1.0, 0.0),
            radius: 2.0,
            material_toward_axis: false,
        };
        let edge_a = [v(26.5, 0.0, 4.0), v(26.5, 100.0, 4.0)];
        let edge_b = [v(28.5, 0.0, 6.0), v(28.5, 100.0, 6.0)];
        let rf = root_fillet(&k, &cyl, &floor, edge_a, &rib, edge_b, [None, None], 1e-4)
            .unwrap()
            .expect("valid concave root fillet");
        assert!((rf.setback - 2.0).abs() < 1e-12, "{rf:?}");
        let near = |a: Point3, b: Point3| (a - b).length() < 1e-12;
        assert!(
            near(rf.sharp_edge[0], v(28.5, 0.0, 4.0)),
            "{:?}",
            rf.sharp_edge
        );
        assert!(
            near(rf.sharp_edge[1], v(28.5, 100.0, 4.0)),
            "{:?}",
            rf.sharp_edge
        );
        assert!(near(rf.probe_a, v(27.5, 50.0, 4.0)), "{:?}", rf.probe_a);
        assert!(near(rf.probe_b, v(28.5, 50.0, 5.0)), "{:?}", rf.probe_b);
        assert!(
            near(rf.probe_corner, v(28.5, 50.0, 4.0)),
            "{:?}",
            rf.probe_corner
        );
        // A point on the quarter-circle arc at 45° and the sharp corner lie in the wedge.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let arc_mid = v(26.5 + 2.0 * s, 0.0, 6.0 - 2.0 * s);
        assert!(fillet_wedge_holds(&rf.wedge, &[arc_mid, v(28.5, 0.0, 4.0)], 1e-6).unwrap());
        // Air on the axis side and a point far away on the end face lie outside the wedge.
        assert!(!fillet_wedge_holds(&rf.wedge, &[v(27.0, 0.0, 5.5)], 1e-6).unwrap());
        assert!(!fillet_wedge_holds(&rf.wedge, &[v(10.0, 0.0, 2.0)], 1e-6).unwrap());
        assert!(!fillet_wedge_holds(&rf.wedge, &[v(28.5, -1.0, 4.0)], 1e-6).unwrap());

        // Convex cylinder is not a root fillet.
        let convex = CylinderFace {
            material_toward_axis: true,
            ..cyl
        };
        assert!(root_fillet(
            &k,
            &convex,
            &floor,
            edge_a,
            &rib,
            edge_b,
            [None, None],
            1e-4
        )
        .unwrap()
        .is_none());

        // Non-tangent cylinder (offset by 0.5) is not a root fillet.
        let shifted = CylinderFace {
            axis_point: v(26.0, 0.0, 6.0),
            ..cyl
        };
        assert!(root_fillet(
            &k,
            &shifted,
            &floor,
            edge_a,
            &rib,
            edge_b,
            [None, None],
            1e-4
        )
        .unwrap()
        .is_none());

        // Slightly tilted cylinder axis (within ang_tol) that drifts off tangency along the span
        // is rejected across the full edge span.
        let tilted = CylinderFace {
            axis: v(0.001, 1.0, 0.0),
            ..cyl
        };
        assert!(root_fillet(
            &k,
            &tilted,
            &floor,
            edge_a,
            &rib,
            edge_b,
            [None, None],
            1e-4
        )
        .unwrap()
        .is_none());

        // Remote cylinder axis origin along the axis (same cylinder) still reconstructs exact
        // spans without floating-point rounding loss.
        let remote_cyl = CylinderFace {
            axis_point: v(26.5, 1e16, 6.0),
            ..cyl
        };
        let short_a = [v(26.5, 0.0, 4.0), v(26.5, 5.0, 4.0)];
        let short_b = [v(28.5, 0.0, 6.0), v(28.5, 5.0, 6.0)];
        let remote_rf = root_fillet(
            &k,
            &remote_cyl,
            &floor,
            short_a,
            &rib,
            short_b,
            [None, None],
            1e-4,
        )
        .unwrap()
        .expect("remote axis origin describes the same cylinder");
        assert!(
            near(remote_rf.sharp_edge[0], v(28.5, 0.0, 4.0)),
            "{remote_rf:?}"
        );
        assert!(
            near(remote_rf.sharp_edge[1], v(28.5, 5.0, 4.0)),
            "{remote_rf:?}"
        );
        assert!(fillet_wedge_holds(&remote_rf.wedge, &[v(28.5, 5.0, 4.0)], 1e-6).unwrap());

        // Oblique planar end cut `y = x - z` (keeping `y >= x - z`): tangent edges start at
        // y = 2 and y = -2, while the cut meets the sharp root line at y = 0. Without the end
        // trim plane it is rejected rather than overrunning into air; with the end trim plane the
        // sharp edge starts at y = 0 and both strips clip cleanly to the cut plane.
        let p_z0 = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let p_x0 = plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0));
        let cyl_ob = CylinderFace {
            axis_point: v(2.0, 0.0, 2.0),
            axis: v(0.0, 1.0, 0.0),
            radius: 2.0,
            material_toward_axis: false,
        };
        let ob_a = [v(2.0, 2.0, 0.0), v(2.0, 100.0, 0.0)];
        let ob_b = [v(0.0, -2.0, 2.0), v(0.0, 100.0, 2.0)];
        assert!(
            root_fillet(&k, &cyl_ob, &p_z0, ob_a, &p_x0, ob_b, [None, None], 1e-4)
                .unwrap()
                .is_none()
        );
        let cut_lo = plane(v(0.0, 0.0, 0.0), v(1.0, -1.0, -1.0));
        let cut_hi = plane(v(0.0, 100.0, 0.0), v(0.0, 1.0, 0.0));
        let ob_rf = root_fillet(
            &k,
            &cyl_ob,
            &p_z0,
            ob_a,
            &p_x0,
            ob_b,
            [Some(&cut_lo), Some(&cut_hi)],
            1e-4,
        )
        .unwrap()
        .expect("oblique planar end trim establishes sharp endpoint");
        assert!(near(ob_rf.sharp_edge[0], v(0.0, 0.0, 0.0)), "{ob_rf:?}");
        assert!(near(ob_rf.sharp_edge[1], v(0.0, 100.0, 0.0)), "{ob_rf:?}");
        assert!(near(ob_rf.strip_a[0], v(2.0, 2.0, 0.0)), "{ob_rf:?}");
        assert!(near(ob_rf.strip_a[3], v(0.0, 0.0, 0.0)), "{ob_rf:?}");
        assert!(near(ob_rf.strip_b[0], v(0.0, -2.0, 2.0)), "{ob_rf:?}");
        assert!(near(ob_rf.strip_b[3], v(0.0, 0.0, 0.0)), "{ob_rf:?}");
        // The wedge respects the oblique end trim: (0, -1, 0) is outside `y >= x - z`, while
        // (0, 0, 0) is on it.
        assert!(fillet_wedge_holds(&ob_rf.wedge, &[v(0.0, 0.0, 0.0)], 1e-6).unwrap());
        assert!(!fillet_wedge_holds(&ob_rf.wedge, &[v(0.0, -1.0, 0.0)], 1e-6).unwrap());

        // Shallow angle (normals 5° apart, well past 0.5° ang_tol): accepted via planes_meeting.
        let five = 5.0_f64.to_radians();
        let p_flat = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let n_tilt = v(-det::sin(five), 0.0, det::cos(five));
        let p_tilt = plane(v(0.0, 0.0, 0.0), n_tilt);
        let c5 = n_tilt.z;
        let axis_5 = (v(0.0, 0.0, 1.0) + n_tilt) * (2.0 / (1.0 + c5));
        let cyl_5 = CylinderFace {
            axis_point: axis_5,
            axis: v(0.0, 1.0, 0.0),
            radius: 2.0,
            material_toward_axis: false,
        };
        let qa_5 = axis_5 - v(0.0, 0.0, 2.0);
        let qb_5 = axis_5 - n_tilt * 2.0;
        let got_5 = root_fillet(
            &k,
            &cyl_5,
            &p_flat,
            [qa_5, qa_5 + v(0.0, 20.0, 0.0)],
            &p_tilt,
            [qb_5, qb_5 + v(0.0, 20.0, 0.0)],
            [None, None],
            1e-4,
        )
        .unwrap()
        .expect("5-degree tangent planes pass angular tolerance");
        let expected_5 = 2.0 * ((1.0 - c5) / (1.0 + c5)).sqrt();
        assert!((got_5.setback - expected_5).abs() < 1e-9, "{got_5:?}");

        // Drafted rib (3 degrees): setback = r * tan(43.5°).
        let a = 3.0_f64.to_radians();
        let rib_n = v(-det::cos(a), 0.0, det::sin(a));
        let drafted_rib = plane(v(28.5, 0.0, 4.0), rib_n);
        let c = rib_n.z;
        let expected_setback = 2.0 * ((1.0 - c) / (1.0 + c)).sqrt();
        let axis_d = v(28.5, 0.0, 4.0) + (v(0.0, 0.0, 1.0) + rib_n) * (2.0 / (1.0 + c));
        let cyl_d = CylinderFace {
            axis_point: axis_d,
            axis: v(0.0, 1.0, 0.0),
            radius: 2.0,
            material_toward_axis: false,
        };
        let qa_d = axis_d - v(0.0, 0.0, 2.0);
        let qb_d = axis_d - rib_n * 2.0;
        let got_d = root_fillet(
            &k,
            &cyl_d,
            &floor,
            [qa_d, qa_d + v(0.0, 100.0, 0.0)],
            &drafted_rib,
            [qb_d, qb_d + v(0.0, 100.0, 0.0)],
            [None, None],
            1e-4,
        )
        .unwrap()
        .expect("drafted root fillet");
        assert!((got_d.setback - expected_setback).abs() < 1e-9, "{got_d:?}");
        assert!(near(got_d.sharp_edge[0], v(28.5, 0.0, 4.0)), "{got_d:?}");

        // Large-radius wedge radial test must not overflow `length_squared`.
        for r in [2.0_f64, 1e155] {
            let big_wedge = FilletWedge {
                axis_point: v(r, r, 0.0),
                axis: v(0.0, 0.0, 1.0),
                radius: r,
                q_a: v(r, 0.0, 0.0),
                n_a: v(0.0, 1.0, 0.0),
                v_a: v(-1.0, 0.0, 0.0),
                q_b: v(0.0, r, 0.0),
                n_b: v(1.0, 0.0, 0.0),
                v_b: v(0.0, -1.0, 0.0),
                t_min: 0.0,
                t_max: 10.0,
                end_lo: None,
                end_hi: None,
            };
            // `(r/2, r/2, 5)` is only `r / √2 < r` from the axis, so it lies in air.
            assert!(
                !fillet_wedge_holds(&big_wedge, &[v(0.5 * r, 0.5 * r, 5.0)], 0.0).unwrap(),
                "radius {r}: point inside cylinder must fail radial test"
            );
            // The sharp corner `(0, 0, 5)` is `r * √2 >= r` from the axis, so it lies in the wedge.
            assert!(
                fillet_wedge_holds(&big_wedge, &[v(0.0, 0.0, 5.0)], 0.0).unwrap(),
                "radius {r}: corner point must pass radial test"
            );
        }

        // Hostile inputs are refused.
        assert!(root_fillet(&k, &cyl, &floor, edge_a, &rib, edge_b, [None, None], -1.0).is_err());
        assert!(fillet_wedge_holds(&rf.wedge, &[v(f64::NAN, 0.0, 0.0)], 0.0).is_err());

        // Span rays match the sharp edge and both strip midlines.
        let [(ray_sharp, len_s), (ray_a, len_a), (ray_b, len_b)] = rf.span_rays;
        assert!(
            (len_s - 100.0).abs() < 1e-12
                && (len_a - 100.0).abs() < 1e-12
                && (len_b - 100.0).abs() < 1e-12
        );
        assert!(
            near(ray_sharp.point, v(28.5, 0.0, 4.0)) && near(ray_sharp.direction, v(0.0, 1.0, 0.0))
        );
        assert!(near(ray_a.point, v(27.5, 0.0, 4.0)) && near(ray_a.direction, v(0.0, 1.0, 0.0)));
        assert!(near(ray_b.point, v(28.5, 0.0, 5.0)) && near(ray_b.direction, v(0.0, 1.0, 0.0)));
    }

    #[test]
    fn fillet_end_planes_deduplicates_two_planes_and_rejects_bad_or_extra_ends() {
        let k = kernel();
        let lo = plane(v(0.0, 0.0, 0.0), v(0.0, -2.0, 0.0));
        let lo_dup = plane(v(10.0, 0.0, 5.0), v(0.0, -1.0, 0.0));
        let hi = plane(v(0.0, 100.0, 0.0), v(0.0, 1.0, 0.0));
        let third = plane(v(0.0, 50.0, 0.0), v(1.0, 0.0, 0.0));
        let pts_lo = [v(26.5, 0.0, 4.0), v(28.5, 0.0, 6.0)];
        let pts_hi = [v(26.5, 100.0, 4.0), v(28.5, 100.0, 6.0)];
        // Two co-oriented copies of the low plane + one high plane deduplicate to exactly two.
        let got = fillet_end_planes(&k, &[(lo, &pts_lo), (lo_dup, &pts_lo), (hi, &pts_hi)], 1e-4)
            .unwrap()
            .expect("two distinct end planes");
        assert!((got[0].outward - v(0.0, -1.0, 0.0)).length() < 1e-12);
        assert!((got[1].outward - v(0.0, 1.0, 0.0)).length() < 1e-12);
        // Only one distinct plane -> None.
        assert_eq!(fillet_end_planes(&k, &[(lo, &pts_lo)], 1e-4).unwrap(), None);
        // Three distinct planes -> None.
        let pts_mid = [v(0.0, 50.0, 0.0)];
        assert_eq!(
            fillet_end_planes(&k, &[(lo, &pts_lo), (hi, &pts_hi), (third, &pts_mid)], 1e-4)
                .unwrap(),
            None
        );
        // Point off its plane -> None.
        let off = [v(26.5, 1.0, 4.0)];
        assert_eq!(
            fillet_end_planes(&k, &[(lo, &off), (hi, &pts_hi)], 1e-4).unwrap(),
            None
        );
        // Opposite-oriented normals at the same offset are two distinct outward planes, not merged.
        let lo_opp = plane(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        assert!(
            fillet_end_planes(&k, &[(lo, &pts_lo), (lo_opp, &pts_lo)], 1e-4)
                .unwrap()
                .is_some()
        );
        // Hostile inputs are refused.
        assert!(fillet_end_planes(&k, &[(lo, &pts_lo), (hi, &pts_hi)], -1.0).is_err());
        let zero_n = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
        assert!(fillet_end_planes(&k, &[(zero_n, &pts_lo)], 1e-4).is_err());
        let nan_pts = [v(f64::NAN, 0.0, 0.0)];
        assert!(fillet_end_planes(&k, &[(lo, &nan_pts)], 1e-4).is_err());
        // Cancelled token stops immediately.
        let mut kc = kernel();
        let token = CancelToken::new();
        token.cancel();
        kc.cancel = Some(token);
        assert!(matches!(
            fillet_end_planes(&kc, &[(lo, &pts_lo), (hi, &pts_hi)], 1e-4),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn fillet_wedge_interior_distinguishes_open_interior_from_boundary_and_outside() {
        let k = kernel();
        let floor = plane(v(0.0, 0.0, 4.0), v(0.0, 0.0, 1.0));
        let rib = plane(v(28.5, 0.0, 10.0), v(-1.0, 0.0, 0.0));
        let cyl = CylinderFace {
            axis_point: v(26.5, 0.0, 6.0),
            axis: v(0.0, 1.0, 0.0),
            radius: 2.0,
            material_toward_axis: false,
        };
        let rf = root_fillet(
            &k,
            &cyl,
            &floor,
            [v(26.5, 0.0, 4.0), v(26.5, 100.0, 4.0)],
            &rib,
            [v(28.5, 0.0, 6.0), v(28.5, 100.0, 6.0)],
            [None, None],
            1e-4,
        )
        .unwrap()
        .unwrap();
        // Empty -> false.
        assert!(!fillet_wedge_interior(&k, &rf.wedge, &[], 1e-4).unwrap());
        // Points on the sharp corner / wall planes / end faces are on the boundary, not interior.
        assert!(!fillet_wedge_interior(
            &k,
            &rf.wedge,
            &[
                v(28.5, 50.0, 4.0),
                v(27.5, 50.0, 4.0),
                v(28.5, 50.0, 5.0),
                v(28.2, 0.0, 4.3),
                v(28.2, 100.0, 4.3),
            ],
            1e-4,
        )
        .unwrap());
        // Point in air on the axis side of the cylinder -> false.
        assert!(!fillet_wedge_interior(&k, &rf.wedge, &[v(27.0, 50.0, 5.5)], 1e-4).unwrap());
        // Point strictly inside the open fillet wedge (behind the R2 arc at (28.3, 50, 4.2):
        // radial distance from (26.5, 50, 6) is sqrt(1.8^2 + 1.8^2) = 2.545 > 2.0) -> true.
        assert!(fillet_wedge_interior(&k, &rf.wedge, &[v(28.3, 50.0, 4.2)], 1e-4).unwrap());
        // Hostile inputs and cancellation are refused.
        assert!(fillet_wedge_interior(&k, &rf.wedge, &[v(28.3, 50.0, 4.2)], -1.0).is_err());
        assert!(fillet_wedge_interior(
            &k,
            &rf.wedge,
            &[v(28.3, 50.0, 4.2), v(f64::NAN, 0.0, 0.0)],
            1e-4,
        )
        .is_err());
        let mut kc = kernel();
        let token = CancelToken::new();
        token.cancel();
        kc.cancel = Some(token);
        assert!(matches!(
            fillet_wedge_interior(&kc, &rf.wedge, &[v(28.3, 50.0, 4.2)], 1e-4),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn sharp_edge_meets_joint_checks_parallelism_and_axial_overlap() {
        let k = kernel();
        let joint = [v(28.5, 0.0, 2.0), v(28.5, 100.0, 2.0)];
        // Parallel and overlapping (even offset across the wall thickness in z).
        assert!(
            sharp_edge_meets_joint(&k, [v(28.5, 10.0, 4.0), v(28.5, 90.0, 4.0)], joint, 1e-4)
                .unwrap()
        );
        // Reversed direction still overlaps.
        assert!(
            sharp_edge_meets_joint(&k, [v(28.5, 90.0, 4.0), v(28.5, 10.0, 4.0)], joint, 1e-4)
                .unwrap()
        );
        // Disjoint along the axis -> false.
        assert!(!sharp_edge_meets_joint(
            &k,
            [v(28.5, 110.0, 4.0), v(28.5, 150.0, 4.0)],
            joint,
            1e-4
        )
        .unwrap());
        // Perpendicular -> false.
        assert!(
            !sharp_edge_meets_joint(&k, [v(0.0, 50.0, 4.0), v(100.0, 50.0, 4.0)], joint, 1e-4)
                .unwrap()
        );
        // Degenerate zero-length segment -> false.
        assert!(
            !sharp_edge_meets_joint(&k, [v(28.5, 50.0, 4.0), v(28.5, 50.0, 4.0)], joint, 1e-4)
                .unwrap()
        );
        // Hostile inputs -> error.
        assert!(sharp_edge_meets_joint(&k, joint, joint, -1.0).is_err());
        assert!(
            sharp_edge_meets_joint(&k, [v(f64::NAN, 0.0, 0.0), joint[1]], joint, 1e-4).is_err()
        );
    }
}
