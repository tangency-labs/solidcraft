//! What makes a moved edge's distance too far where its construction does not fail: whether it
//! folds ([`folds_from`]), crosses itself or another edge of the face ([`crosses_nothing`]), and
//! what makes it no edge at all: a corner within it ([`no_corner`]). Decided from the geometry,
//! before a face is built: the face's own check (its edges' and its loops' order) says nothing of
//! a loop that crosses itself.
//!
//! An offset crosses itself without folding where the edge runs up one side of a narrow place and
//! down the other: the two sides, moved toward one another by half the width between them, meet,
//! however gently the edge bends. Each edge of the moved loop is therefore read against itself, the
//! loop's other edges and the edges of the face's other loops.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::ANG_TOL_DEG;
use crate::intersect::api_intersectors::curve_crossings;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::certificate::{turns, Turns, MAX_TURN_PIECES};
use crate::surface::extend::ExtendRefusal;
use crate::topology::EdgeId;

use super::{meetings, too_far, unsupported, NewCurve, Use, OP};

/// The pieces each knot span of an edge is looked at in: for how it bends, for whether it
/// turns back, and, moved, for a crossing with itself.
const PIECES_PER_SPAN: usize = 4;

/// The parameters a curve is looked at between over `ivl`: its ends and knots there, and
/// [`PIECES_PER_SPAN`] pieces to each span between them.
pub(super) fn pieces_of(k: &Kernel, c: &Curve, ivl: &Extent1d) -> Result<Vec<f64>> {
    let (knots, _) = c.knots(k, Some(ivl))?;
    let mut ends = vec![ivl.min()];
    ends.extend(
        knots
            .into_iter()
            .filter(|t| *t > ivl.min() && *t < ivl.max()),
    );
    ends.push(ivl.max());
    let mut out = Vec::new();
    for w in ends.windows(2) {
        let [a, z] = w else { continue };
        for i in 0..PIECES_PER_SPAN {
            #[allow(clippy::cast_precision_loss)] // a handful
            let s = i as f64 / PIECES_PER_SPAN as f64;
            out.push(a + (z - a) * s);
        }
    }
    out.push(ivl.max());
    Ok(out)
}

/// Refuses an edge `c` over `ivl` with a corner its moved ends part at (or cross), whatever the
/// distance: within it, at a knot where its tangents either side turn by more than the kernel's
/// angle tolerance ([`ANG_TOL_DEG`], the offset constructors' own); and, for an edge that `closes`
/// on itself alone (a loop of one edge), at the point it closes at, where the ends moved
/// `distance` part by more than `tol`. Told before the edge is moved: past the corner's turn the
/// offset may fold too, but no shorter distance would build.
///
/// # Errors
///
/// `Unsupported` for a corner; those of the curve's evaluators.
pub(super) fn no_corner(
    k: &Kernel,
    c: &Curve,
    ivl: &Extent1d,
    closes: bool,
    distance: f64,
    tol: f64,
) -> Result<()> {
    // the unit tangent just before `t`, or just after it
    let tangent = |t: f64, before: bool| -> Result<Vec3> {
        let d = c.evaluate(k, t, 1, before, true)?;
        d.get(1)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a tangent"))?
            .unitize()
            .map_err(|_| unsupported("an edge with no tangent at a knot"))
    };
    let (knots, _) = c.knots(k, Some(ivl))?;
    for t in knots {
        if t > ivl.min()
            && t < ivl.max()
            && (tangent(t, false)? - tangent(t, true)?).length() > ANG_TOL_DEG.to_radians()
        {
            return Err(unsupported(
                "the picked edge turns at a corner within it: its offsets either side do not meet",
            ));
        }
    }
    if closes {
        let turn = (tangent(ivl.min(), false)? - tangent(ivl.max(), true)?).length();
        if turn * distance > tol {
            return Err(unsupported(
                "it is one closed edge with a corner where it closes, and its moved ends do not meet there",
            ));
        }
    }
    Ok(())
}

/// How near its limit [`folds_from`] tells a fold, as a fraction of the distance: well inside the
/// step the search for the longest pull-back stops at ([`super::SEARCH_STEP`]).
const FOLD_STEP: f64 = 1.0e-7;

/// The most times [`folds_from`] halves its bracket: 2^-64 of it is past [`FOLD_STEP`].
const FOLD_HALVINGS: usize = 64;

/// Where the plane curve `c` over `ivl`, moved `distance` to one side (its `left` about the
/// plane's `normal`, or its right), folds: from the distance given on, at most `distance` and
/// within [`FOLD_STEP`] of the radius of its tightest bend to that side, it turns somewhere on a
/// radius within the distance ([`turns`]), where its offset runs against it. `None` where it is
/// proved to turn on none within `distance`, but for stretches whose offset runs back by no more than
/// `tol` ([`turns`]).
///
/// # Errors
///
/// `Unsupported` for a curve that is no line, conic or spline; `NotConverged` where [`turns`]
/// doesn't tell; its errors.
pub(super) fn folds_from(
    k: &Kernel,
    c: &Curve,
    ivl: &Extent1d,
    normal: Vec3,
    left: bool,
    distance: f64,
    tol: f64,
) -> Result<Option<f64>> {
    let spline = c
        .bspline_part(k)?
        .ok_or_else(|| unsupported("an edge that is no line, conic or spline"))?;
    let nurb = spline.nurb_ref()?;
    let axis = if left { normal } else { -normal };
    let over = [ivl.min(), ivl.max()];
    let folds = |d: f64| match turns(k, nurb, over, axis, d, tol)? {
        Turns::Within => Ok(true),
        Turns::Never => Ok(false),
        Turns::Untold => Err(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_TURN_PIECES).unwrap_or(u32::MAX),
        }),
    };
    if !folds(distance)? {
        return Ok(None);
    }
    // a curve that turns on a radius within a distance does so within any longer one
    let (mut clear, mut from) = (0.0, distance);
    for _ in 0..FOLD_HALVINGS {
        if from - clear <= FOLD_STEP * from {
            break;
        }
        let mid = 0.5 * (clear + from);
        if folds(mid)? {
            from = mid;
        } else {
            clear = mid;
        }
    }
    Ok(Some(from))
}

/// Whether the boxes proved to hold `a` and `b` lie apart by more than `tol`; no where one has
/// none.
fn apart(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<bool> {
    let (Some(p), Some(q)) = (
        a.certified_bounding_box(k, &a.natural_interval())?,
        b.certified_bounding_box(k, &b.natural_interval())?,
    ) else {
        return Ok(false);
    };
    Ok(p.are_disjoint(&q, tol))
}

/// Whether `a` and `b` meet anywhere but at the `corners` they share: a meeting at a corner, or
/// one the two run together to from it (tangent there, within the tolerance of each other all the
/// way: read midway), is the corner's.
pub(super) fn crosses(
    k: &Kernel,
    a: &Curve,
    b: &Curve,
    corners: &[Point3],
    tol: f64,
) -> Result<bool> {
    if apart(k, a, b, tol)? {
        return Ok(false);
    }
    let ivl = a.natural_interval();
    let (lo, hi) = (
        a.evaluate_point(k, ivl.min())?,
        a.evaluate_point(k, ivl.max())?,
    );
    for (p, t, _) in meetings(k, a, b, tol)? {
        let mut at_corner = false;
        for &c in corners {
            // the face constructor joins edges within ten of the tolerance
            if (p - c).length() <= 10.0 * tol {
                at_corner = true;
                break;
            }
            let from = if (lo - c).length() <= (hi - c).length() {
                ivl.min()
            } else {
                ivl.max()
            };
            let midway = a.evaluate_point(k, 0.5 * (from + t))?;
            let on = b.drop_point(
                k,
                &b.natural_interval(),
                midway,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            if on.success && on.distance <= tol {
                at_corner = true;
                break;
            }
        }
        if !at_corner {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The most times a piece of a curve is halved for its turn ([`pieces_by_turn`]).
const TURN_HALVINGS: u32 = 24;

/// The pieces of `c` ([`pieces_of`]) halved until every tangent of each lies within an eighth of a
/// turn of one direction, enclosed by its control hull ([`Curve::tangent_cone`]), not sampled.
/// Every tangent of two that follow one another is then within a quarter turn of the one where
/// they join, so the two run forward along it and do not cross, nor either itself. A piece whose
/// hull lies within a ball of the tolerance is a point, whatever its tangents.
///
/// # Errors
///
/// `NotConverged` where a piece still has no such cone after [`TURN_HALVINGS`] (a cusp longer than
/// the tolerance, a curve without a hull): whether it crosses itself is not known.
fn pieces_by_turn(k: &Kernel, c: &Curve, ivl: &Extent1d, tol: f64) -> Result<Vec<f64>> {
    let settled = |a: f64, z: f64| -> Result<bool> {
        let cone = c.tangent_cone(a, z)?;
        if cone.is_some_and(|c| c.half_angle < std::f64::consts::FRAC_PI_4) {
            return Ok(true);
        }
        Ok(c.piece_ball(a, z)?.is_some_and(|(_, r)| r <= tol))
    };
    let mut out = pieces_of(k, c, ivl)?;
    for _ in 0..TURN_HALVINGS {
        let mut next = Vec::new();
        for w in out.windows(2) {
            let [a, z] = w else { continue };
            next.push(*a);
            if z > a && !settled(*a, *z)? {
                next.push(0.5 * (a + z));
            }
        }
        next.push(ivl.max());
        if next.len() == out.len() {
            return Ok(out);
        }
        out = next;
    }
    Err(SolidError::NotConverged {
        operation: OP,
        iterations: TURN_HALVINGS,
    })
}

/// Whether the moved edge `c` crosses or touches itself: some two of its pieces
/// ([`pieces_by_turn`]) that do not follow one another meet. The offset of a spline round a waist
/// no wider than twice the distance crosses itself there, and does not fail. (One that folds, past
/// a radius of curvature, is told before by [`folds_from`].) A line and a circle's arc do not.
pub(super) fn crosses_itself(k: &Kernel, c: &Curve, tol: f64) -> Result<bool> {
    match c.kind() {
        CurveKind::Line(_) => return Ok(false),
        CurveKind::Ellipse(e) if e.is_circle() => return Ok(false),
        _ => {}
    }
    let ivl = c.natural_interval();
    let mut breaks: Vec<(f64, Point3)> = Vec::new();
    for t in pieces_by_turn(k, c, &ivl, tol)? {
        let p = c.evaluate_point(k, t)?;
        // a piece no longer than the tolerance's joining distance is part of the one before (its
        // tangents within its cone, it is no longer than its chord by more than a root of two)
        if t < ivl.max()
            && breaks
                .last()
                .is_none_or(|(_, q)| (p - *q).length() > 10.0 * tol)
        {
            breaks.push((t, p));
        }
    }
    let first = c.evaluate_point(k, ivl.min())?;
    let last = c.evaluate_point(k, ivl.max())?;
    let closed = (last - first).length() <= 10.0 * tol;
    let mut params: Vec<f64> = breaks.iter().map(|(t, _)| *t).collect();
    params.push(ivl.max());
    let mut pieces = Vec::new();
    for w in params.windows(2) {
        let [a, z] = w else { continue };
        if z > a {
            let span = Extent1d::from_raw(*a, *z);
            pieces.push((span, c.certified_bounding_box(k, &span)?));
        }
    }
    let n = pieces.len();
    for (i, (a, box_a)) in pieces.iter().enumerate() {
        for (j, (b, box_b)) in pieces.iter().enumerate().skip(i.saturating_add(2)) {
            if closed && i == 0 && j.saturating_add(1) == n {
                continue;
            }
            if let (Some(p), Some(q)) = (box_a, box_b) {
                if p.are_disjoint(q, tol) {
                    continue;
                }
            }
            if !curve_crossings(k, c, a, c, b, None, tol)?.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The point `c` starts at as the loop runs along it.
pub(super) fn starts_at(k: &Kernel, c: &NewCurve) -> Result<Point3> {
    let ivl = c.curve.natural_interval();
    c.curve.evaluate_point(
        k,
        if c.orientation == OrientType::Same {
            ivl.min()
        } else {
            ivl.max()
        },
    )
}

/// A loop with its picked edges moved, not yet a face's.
pub(super) struct MovedLoop {
    /// Its new curves in its order, each with whether it lies where no edge of the loop did.
    pub(super) curves: Vec<(NewCurve, bool)>,
    /// Which of them carry a moved edge on past its ends, each after the picked edge.
    pub(super) run_on: Vec<(EdgeId, usize)>,
    /// The corner on a seam the loop comes to twice, where the moved run closes on itself.
    pub(super) pinch: Option<Point3>,
}

/// Refuses a `moved` loop that crosses itself or an edge of the face's `others` loops: as
/// [`ExtendRefusal::CrossesItself`] where one moved edge crosses itself, as
/// [`ExtendRefusal::ReachesSeam`] where it crosses an edge another loop runs along twice (the seam
/// of a face that closes on itself: the face goes on past it, but a loop across it is two), else as
/// past the far side (the loop's own, or another loop's edge).
pub(super) fn crosses_nothing(
    k: &Kernel,
    moved: &MovedLoop,
    others: &[&Use],
    tol: f64,
) -> Result<()> {
    let past = || too_far(ExtendRefusal::PastFarSide);
    let MovedLoop { curves, pinch, .. } = moved;
    let n = curves.len();
    for (i, (a, new_a)) in curves.iter().enumerate() {
        if *new_a {
            if a.from.is_some() && crosses_itself(k, &a.curve, tol)? {
                return Err(too_far(ExtendRefusal::CrossesItself));
            }
            for u in others {
                if crosses(k, &a.curve, &u.curve, &[], tol)? {
                    let seam = others.iter().filter(|w| w.edge == u.edge).count() > 1;
                    return Err(if seam {
                        too_far(ExtendRefusal::ReachesSeam)
                    } else {
                        past()
                    });
                }
            }
        }
        for (j, (b, new_b)) in curves.iter().enumerate().skip(i.saturating_add(1)) {
            if !(*new_a || *new_b) {
                continue;
            }
            // the corners the two share: where the later starts, and round the loop's end, and the
            // corner on a seam the loop comes to twice
            let mut corners: Vec<Point3> = pinch.iter().copied().collect();
            if j == i.saturating_add(1) {
                corners.push(starts_at(k, b)?);
            }
            if i == 0 && j.saturating_add(1) == n {
                corners.push(starts_at(k, a)?);
            }
            if crosses(k, &a.curve, &b.curve, &corners, tol)? {
                return Err(past());
            }
        }
    }
    Ok(())
}
