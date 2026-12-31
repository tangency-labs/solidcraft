//! Splits traced crossing curves where they pass through a singular point of the
//! intersection (WR-77).
//!
//! Upstream: the SolidCraft fork's `source/SMLib/src/SmSurfaceIntersector.cpp`
//! (tangency-labs/smlib@3c9d1d3, replayed on 1.0.1 as 1ff9264; unchanged at 7ac037e);
//! not in the pinned SMLib.
//!
//! | Rust                               | Upstream (fork)                    |
//! |------------------------------------|------------------------------------|
//! | [`split_curves_at_singular_points`] | `sm_SplitCurvesAtSingularPoints`  |
//! | [`end_curves_at_singular_points`] | (solidcore's, #25935: a curve stopped short ends at the singular point) |
//! | [`drop_repeated_curves`] | (solidcore's, solidcraft#36413: a piece found twice is reported once) |
//! | `singular_sine` (private)          | `sm_SingularSine`                  |
//! | `piece_deviation` (private)        | (solidcore's: certified piece deviation) |
//! | `singular_point` (private)         | (solidcore's: the split at the singular point) |
//! | `move_end` (private)               | (solidcore's: the pieces end there) |
//! | `uv_curve_in_domain` (private)     | (solidcore's: the moved UV curves proved in their domains) |
//! | `runs_along_a_side` (private)      | (solidcore's: a piece along a side of its domain) |
//! | `null_lines` (private), `branch_lines` (private) | (solidcore's: the branches at the singular point) |
//! | `piece_branch`, `end_leg`, `end_span`, `put_control_point`, `turn_end`, `curve_move`, `shift_end_leg`, `uv_leg_move`, `leave_along_branch` (private) | (solidcore's: each piece leaves it along its branch) |
//! | `super::node_ends::straighten_hook` | (solidcore's, solidcraft#36413: a hook past the tolerance follows the trace's stations) |
//!
//! Deviations: the curve arrays are `Vec`s whose UV curves are never `NULL` (the fork's
//! `NULL` skip is the arrays' length check). A failed evaluation in `sm_SingularSine`
//! (`-1`) still propagates [`SolidError::Unported`]; so does a 3D `CreateBySplitCurve`,
//! whose other failures skip that split as the fork's do. The tails of one curve are
//! collected and appended after its splits, in the fork's order (nothing reads the
//! arrays in between). No recursion; the golden-section loop is bounded at 80 steps as
//! the fork's is. Each piece's deviation is certified against its parent
//! (`piece_deviation`) instead of copied: it grows by the bound on the move of `Trim`'s
//! end-span cleanup, and stays the parent's when that move is at most
//! `EFF_ZERO (1 + scale)` (rounding, or a cleanup below that size); a curve whose
//! reshaped piece cannot be bounded is left unsplit. Not the fork's (#19957): the split
//! is at the singular point that the sine's minimum seeds (solved by the tangent tracer),
//! both pieces are moved to end there, by the move's blend along each piece (linear on a
//! non-rational piece, a convex blend of the same shares on a rational one), and
//! a minimum where no singular point solves within the tracer's node reach is not split;
//! the fork split at the minimum and left the pieces where the curve passes. Not the
//! fork's (#25966): where the trace turned there from one branch onto the other (the two
//! pieces' branches differ, `piece_branch`), each piece then leaves the singular point
//! along its own branch, the null line of the two surfaces' second fundamental forms'
//! difference nearest its chord (`branch_lines`), its 3D end tangent turned onto it and each UV curve's end leg moved by
//! the drop of that turn into its parameters (`leave_along_branch`), after every piece is
//! moved onto its singular points (a later move would turn an end off its branch again), and
//! in all three curves or in none; a trace that turned from one branch onto the other there
//! kept one tangent for both, and the pieces hooked onto the branches' bisector; a trace
//! that passes through along one branch already leaves the point along it. The move of a
//! UV curve takes none of its control points out of its domain, or further out than it
//! was, and a curve is kept split only when each moved UV curve is proved inside its domain
//! as the trace takes it, enlarged by the trace's `uv_tol` (`uv_curve_in_domain`);
//! otherwise it is put back. A curve that turned from one branch onto the other, with a
//! piece along a side of a domain (`runs_along_a_side`), whose UV curves were not proved
//! there before the split is kept split all the same: it runs out by the trace's own error
//! along that side, and putting it back would not bring it in. A moved piece's deviation is
//! its 3D curve's: it does not cover how far each surface's image of its UV curve is from
//! it (open: `docs/ssi.md` section 8, item 4).

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::{HookTurns, Kernel, NodeEnds};
use crate::math::{min2, EFF_ZERO};
use crate::nurbs::b_spline_curve_n_lib::piece_moves_at_most;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOW;
use crate::nurbs::nurbs_crv::{is_clamped, nonempty_spans};
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

use super::super::surface_drop_lib::boundary_moves::MoveBound;
use super::node_ends::near_node;
use super::p2::TsectCurves;
use super::tangent_curves::{node_reach, remove_curve};
use super::tangent_tracer::{SolveMode, TangentTracer, TcPt};

const OP: &str = "intersect::surface_intersector::split_curves_at_singular_points";

/// `sm_SingularSine`: `|n1 x n2|` (the sine of the angle between the unit surface
/// normals) at the parameter `t` the 3D and UV curves share; `-1` when an evaluation
/// fails or a normal is shorter than `SM_EFF_ZERO`.
fn singular_sine(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    uv1: &Curve,
    uv2: &Curve,
    t: f64,
) -> Result<f64> {
    let Some(p1) = ignored(uv1.evaluate_point(k, t))? else {
        return Ok(-1.0);
    };
    let Some(p2) = ignored(uv2.evaluate_point(k, t))? else {
        return Ok(-1.0);
    };
    let Some(n1) =
        ignored(srf1.evaluate_normal(k, Point2::new(p1.x, p1.y), Side::Left, Side::Left))?
    else {
        return Ok(-1.0);
    };
    let Some(n2) =
        ignored(srf2.evaluate_normal(k, Point2::new(p2.x, p2.y), Side::Left, Side::Left))?
    else {
        return Ok(-1.0);
    };
    let (l1, l2) = (n1.length(), n2.length());
    if l1 < EFF_ZERO || l2 < EFF_ZERO {
        return Ok(-1.0);
    }
    Ok(n1.cross(n2).length() / (l1 * l2))
}

/// Not in the fork: the deviation of `piece`, a piece split from the 3D curve `parent`
/// of deviation `deviation`. The split ([`Curve::create_by_split_curve`], `Trim`) may drop
/// an end span shorter than the zone tolerance (`N_CrvRemoveDegenSegs`), which reshapes
/// the piece; [`piece_moves_at_most`] bounds, at every parameter, how far the piece lies
/// from the parent, and the deviation grows by that bound, rounded up. A move up to
/// `EFF_ZERO (1 + max |coordinate|)` is not recorded, and the deviation stays the parent's
/// (bit for bit, as the fork copies it): that is the split's rounding, but it can also be
/// a real cleanup of an end span shorter than that (a cut within about `1e-13` of a knot),
/// so the recorded deviation may understate the move by up to that amount. `None` when
/// the piece cannot be bounded (it is rational or not a B-spline) and it lacks a knot of
/// the parent inside its interval: it may be reshaped by an unknown amount. A piece that
/// keeps every parent knot inside its interval keeps the parent's deviation without a
/// certificate. That is argued from `N_CrvRemoveDegenSegs`, not checked: the cleanup
/// rescales or drops the interior knot bounding the span it drops, so a reshaped piece
/// loses a parent knot value, and the knot-end trim is a pure restriction.
///
/// Not the fork's (#19957): `moved` bounds how far the piece was moved after the cut, its
/// ends onto singular points ([`move_end`]). Where the piece is bounded against the parent
/// that move is in the bound already; a piece that keeps the parent's deviation without a
/// certificate gets `moved` added to it, rounded up.
///
/// The deviation is the 3D curve's only: the UV curves' move under the same cleanup is
/// not recorded (as for the joins of `join_through_tangent_points`, #17210), nor is a piece's
/// UV curves' move onto a singular point: on a surface that is not affine their image does
/// not follow the 3D curve's move, and the deviation does not cover the gap between them.
fn piece_deviation(parent: &Curve, piece: &Curve, deviation: f64, moved: f64) -> Option<f64> {
    let (CurveKind::BSpline(whole), CurveKind::BSpline(part)) = (parent.kind(), piece.kind())
    else {
        return None;
    };
    let whole_nurb = whole.nurb.as_ref()?;
    let scale = whole_nurb.cpts().iter().fold(0.0_f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    match piece_moves_at_most(whole, part) {
        Some(moved) if moved <= EFF_ZERO * (1.0 + scale) => Some(deviation),
        Some(moved) => {
            let grown = (Ivl::from(deviation) + Ivl::from(moved)).hi;
            grown.is_finite().then_some(grown)
        }
        None => {
            let part_nurb = part.nurb.as_ref()?;
            let (a, b) = (*part_nurb.knots().first()?, *part_nurb.knots().last()?);
            let count = |u: &[f64], t: f64| u.iter().filter(|&&x| x == t).count();
            let keeps_all = whole_nurb
                .knots()
                .iter()
                .filter(|&&t| a < t && t < b)
                .all(|&t| count(part_nurb.knots(), t) >= count(whole_nurb.knots(), t));
            // (no move: the parent's deviation bit for bit)
            let grown = if moved == 0.0 {
                deviation
            } else {
                (Ivl::from(deviation) + Ivl::from(moved)).hi
            };
            (keeps_all && grown.is_finite()).then_some(grown)
        }
    }
}

/// Not the fork's (#19957): the singular point the curve passes at `t`, where the two
/// surfaces meet with parallel normals (`S1 = S2`, `n1 = ±n2`), solved by `tracer` from
/// the curve's UV points there; `None` when the solve finds no such contact within the
/// tracer's node reach ([`node_reach`]) of the curve's point. The sine of the normals is
/// only a measure along the curve: its minimum is where this approximation of the curve
/// comes closest to the singular point, not the point itself. Every branch through a
/// branch point solves to the same contact, so all of them are split at one point.
#[allow(clippy::too_many_arguments)] // the two surfaces, their UV curves and the solver
pub(super) fn singular_point(
    k: &Kernel,
    tracer: &mut TangentTracer<'_>,
    srf1: &Surface,
    srf2: &Surface,
    uv1: &Curve,
    uv2: &Curve,
    t: f64,
    reach: f64,
) -> Result<Option<TcPt>> {
    let a = uv1.evaluate_point(k, t)?;
    let b = uv2.evaluate_point(k, t)?;
    let (a, b) = (Point2::new(a.x, a.y), Point2::new(b.x, b.y));
    let n1 = srf1.evaluate_normal(k, a, Side::Left, Side::Left)?;
    let n2 = srf2.evaluate_normal(k, b, Side::Left, Side::Left)?;
    let seed = (srf1.evaluate_point(k, a)? + srf2.evaluate_point(k, b)?) * 0.5;
    tracer.sign = if n1.dot(n2) < 0.0 { -1.0 } else { 1.0 };
    tracer.tangent = true;
    let mut x = [a.x, a.y, b.x, b.y];
    let Some(node) = tracer.solve(
        k,
        &mut x,
        SolveMode::Free,
        Vec3::ZERO,
        Vec3::ZERO,
        None,
        0.0,
    )?
    else {
        return Ok(None);
    };
    Ok((node.p.distance(seed) <= reach).then_some(node))
}

/// Not the fork's (#19957): moves the start (`start`) or the end of the clamped B-spline
/// `c` onto `(x, y)`, and onto `z` when given (a UV curve keeps its third coordinates), by
/// the move's blend along the curve; returns a bound, rounded up, on how far any point of
/// the curve moves. Each control point moves by `d` (the move) times `a_i`, the place of
/// its Greville abscissa in the interval `[a, b]` (`1 - a_i` for the start), and the end
/// control point onto the target exactly. For a non-rational curve that is `c(t) + d (t -
/// a) / (b - a)`: a polynomial of degree one is its B-spline with the Greville abscissae as
/// coefficients. A rational curve's control points are homogeneous, `(w P, w)`; each moves
/// by `w d a_i`, so the curve moves by `d` times `sum N_i w_i a_i / sum N_i w_i`, a convex
/// blend of the `a_i` when every weight is positive: 0 at the other end, 1 at this one.
/// Either way the knots and weights stay, the other end stays, and no point moves by more
/// than the largest move of a control point, which is the bound returned (the basis
/// functions, times the weights over their sum for a rational curve, are non-negative and
/// sum to one). Moving the end control point alone confines the move to the last span,
/// which a marcher's dense knots near a singular point make short: an end moved by 4.5e-5
/// over a span of 2.6e-5 kinks the curve.
///
/// A UV curve's move is held in its `domain`: the target lies in it (the tracer clamps
/// every step into the domains), but the blend moves the points between by up to the move,
/// and where the curve runs along a side of the domain with the move pointing out of it
/// they would leave it although both ends are inside. So each coordinate of a moved control
/// point stops at the domain's side, or where the point was when it was outside already:
/// the move takes no control point out of the domain or further out than it was (on a
/// rational curve, to the rounding of the product by its weight), and a curve whose control
/// points were in the domain stays in it (each of its points is a convex combination of
/// them). A held coordinate lies between where it was and where the blend would take it,
/// so no point moves further than the blend would move it.
///
/// `None`, with `c` unchanged, for a curve that is not a B-spline, has no NURB form, is
/// not clamped at both ends, or has a weight that is not finite and positive (no point of
/// the curve is then bounded by its control points); `None` too when the bound is not
/// finite, after the move (the caller then puts the parent curves back). A piece that
/// [`Curve::create_by_split_curve`] cut is clamped at both ends: its `Trim` takes it out
/// with `crv_trim`, which loads both end knots `p + 1` times.
fn move_end(
    c: &mut Curve,
    start: bool,
    x: f64,
    y: f64,
    z: Option<f64>,
    domain: Option<Extent2d>,
) -> Option<f64> {
    let CurveKind::BSpline(b) = c.kind_mut() else {
        return None;
    };
    let nurb = b.nurb.as_mut()?;
    let p = nurb.degree();
    let knots = nurb.knots().to_vec();
    let (&lo, &hi) = (knots.first()?, knots.last()?);
    let clamped = knots.iter().take_while(|&&t| t == lo).count() > p
        && knots.iter().rev().take_while(|&&t| t == hi).count() > p;
    let rational = nurb.cpts().iter().any(|cp| cp.w != NOW);
    let weights_positive = nurb
        .cpts()
        .iter()
        .all(|cp| cp.w == NOW || (cp.w.is_finite() && cp.w > 0.0));
    if !clamped || p == 0 || hi <= lo || (rational && !weights_positive) {
        return None;
    }
    let before = nurb.cpts().to_vec();
    let end = if start { before.first() } else { before.last() };
    let end = *end?;
    // the end's Euclidean point
    let w_end = if rational { end.w } else { 1.0 };
    let d = [
        x - end.x / w_end,
        y - end.y / w_end,
        z.map_or(0.0, |z| z - end.z / w_end),
    ];
    let degree = p as f64;
    let mut abscissae = Vec::new();
    for i in 0..before.len() {
        // the Greville abscissa of control point i
        let span = knots.get(i + 1..=i + p)?;
        abscissae.push(span.iter().sum::<f64>() / degree);
    }
    let last = before.len().checked_sub(1)?;
    for (i, (cp, xi)) in nurb.cpts_mut().iter_mut().zip(abscissae).enumerate() {
        let w = if rational { cp.w } else { 1.0 };
        let along = ((xi - lo) / (hi - lo)).clamp(0.0, 1.0);
        let share = if start { 1.0 - along } else { along };
        if (start && i == 0) || (!start && i == last) {
            // the end itself exactly
            cp.x = w * x;
            cp.y = w * y;
            if let Some(z) = z {
                cp.z = w * z;
            }
            continue;
        }
        cp.x += w * d[0] * share;
        cp.y += w * d[1] * share;
        if z.is_some() {
            cp.z += w * d[2] * share;
        }
        if let (Some(domain), Some(old)) = (domain, before.get(i)) {
            // out of the domain no further than the side, or than the point was
            let held = |c: &mut f64, was: f64, lo: f64, hi: f64| {
                let (now, was) = (*c / w, was / w);
                let (lo, hi) = (lo.min(was), hi.max(was));
                if now < lo {
                    *c = w * lo;
                } else if now > hi {
                    *c = w * hi;
                }
            };
            let (lo, hi) = (domain.min(), domain.max());
            held(&mut cp.x, old.x, lo.x, hi.x);
            held(&mut cp.y, old.y, lo.y, hi.y);
        }
    }
    // the largest move of a control point, in rounded interval arithmetic
    let mut worst = 0.0_f64;
    for (old, new) in before.iter().zip(nurb.cpts()) {
        let w = Ivl::from(if rational { old.w } else { 1.0 });
        let part = |a: f64, b: f64| Ivl::from(b) / w - Ivl::from(a) / w;
        let (dx, dy) = (part(old.x, new.x), part(old.y, new.y));
        let dz = if z.is_some() {
            part(old.z, new.z)
        } else {
            Ivl::from(0.0)
        };
        let moved = (dx * dx + dy * dy + dz * dz).sqrt().hi;
        if !moved.is_finite() {
            return None;
        }
        worst = worst.max(moved);
    }
    Some(worst)
}

/// Not the fork's (#25966): the two null lines of the quadratic form `A c² + 2 B c s + C s²`,
/// each as a pair `(c, s)` that is not `(0, 0)`; `None` unless `B² > A C` (two real lines
/// apart). With `q = -(B + sign(B) sqrt(B² - A C))`, never 0 then (`|q| >= sqrt(B² - A C)`),
/// the lines are `(q, A)` and `(C, q)` (`q² + 2 B q + A C = 0`), taken homogeneous so that
/// neither is a quotient: where `A` or `C` is 0 the line is an axis of the basis (`A = C =
/// 0` gives both axes), and the forms stay the stable ones of the quadratic formula.
fn null_lines(ca: f64, cb: f64, cc: f64) -> Option<[(f64, f64); 2]> {
    let disc = cb * cb - ca * cc;
    if !(disc.is_finite() && disc > 0.0) {
        return None;
    }
    let root = sqrt(disc);
    let qq = -(cb + if cb < 0.0 { -root } else { root });
    Some([(qq, ca), (cc, qq)])
}

/// Not the fork's (#25966): the two lines along which the intersection leaves the singular
/// point `x` (`u1 v1 u2 v2`, the tracer's node), each a unit 3D direction in the common
/// tangent plane; `None` where the contact is no branch point (a touch point, a tangent
/// curve or a coincidence) or a surface cannot be evaluated there.
///
/// Where the normals are parallel each surface is, to second order, the graph of half its
/// second fundamental form over the common tangent plane, both measured along the same
/// normal `n`; the surfaces meet where the two heights agree, so the branches leave along
/// the null lines of the difference `Q(t) = II1(t) - II2(t)` (the indefinite case of the
/// Dupin indicatrices, `docs/ssi.md` section 4.4). `II` of a 3D tangent `t` is
/// `n . (Suu du² + 2 Suv du dv + Svv dv²)`, `(du, dv)` the drop of `t` into the surface's
/// parameters. With `Q = A c² + 2 B c s + C s²` on an orthonormal basis `(a, b)` of the
/// tangent plane, the lines are the real roots of that quadratic, which exist apart when
/// `B² > A C`; each is taken in the numerically stable form.
pub(super) fn branch_lines(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    x: &[f64; 4],
) -> Result<Option<[Vec3; 2]>> {
    let [u1, v1, u2, v2] = *x;
    let (Some(e1), Some(e2)) = (tracer.eval(k, 0, u1, v1)?, tracer.eval(k, 1, u2, v2)?) else {
        return Ok(None);
    };
    let n = e1.n;
    let seed = if n.x.abs() < 0.6 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let Some((_, a)) = (seed - n * n.dot(seed)).length_and_unit() else {
        return Ok(None);
    };
    let b = n.cross(a);
    // the difference of the two second fundamental forms along `t`
    let q = |t: Vec3| -> Result<Option<f64>> {
        let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, x, t)? else {
            return Ok(None);
        };
        let ii = |suu: Vec3, suv: Vec3, svv: Vec3, du: f64, dv: f64| {
            n.dot(suu * (du * du) + suv * (2.0 * du * dv) + svv * (dv * dv))
        };
        Ok(Some(
            ii(e1.suu, e1.suv, e1.svv, du1, dv1) - ii(e2.suu, e2.suv, e2.svv, du2, dv2),
        ))
    };
    let (Some(qa), Some(qb), Some(qab)) = (q(a)?, q(b)?, q(a + b)?) else {
        return Ok(None);
    };
    let Some(pairs) = null_lines(qa, 0.5 * (qab - qa - qb), qb) else {
        return Ok(None);
    };
    let mut lines = [Vec3::ZERO; 2];
    for (line, (c, s)) in lines.iter_mut().zip(pairs) {
        let Some((_, d)) = (a * c + b * s).length_and_unit() else {
            return Ok(None);
        };
        *line = d;
    }
    Ok(Some(lines))
}

/// Not the fork's (#25966): the control point next to the start (`start`) or the end of the
/// clamped B-spline `c`, with what a turn of its end leg needs: its index, its weight (1
/// without weights), its Euclidean point and the end's. `None` for a curve that is not a
/// B-spline, has no NURB form, is not clamped at both ends, is of degree below 2, has fewer
/// than four control points (the one next to this end would also be next to the other end),
/// or has a weight that is not finite and positive (no point of the curve is then bounded by
/// its control points).
fn end_leg(c: &Curve, start: bool) -> Option<(usize, f64, [f64; 3], [f64; 3])> {
    let CurveKind::BSpline(b) = c.kind() else {
        return None;
    };
    let nurb = b.nurb.as_ref()?;
    let p = nurb.degree();
    let knots = nurb.knots();
    let (&lo, &hi) = (knots.first()?, knots.last()?);
    let clamped = knots.iter().take_while(|&&t| t == lo).count() > p
        && knots.iter().rev().take_while(|&&t| t == hi).count() > p;
    let count = nurb.cpts().len();
    let rational = nurb.cpts().iter().any(|cp| cp.w != NOW);
    let weights_positive = nurb
        .cpts()
        .iter()
        .all(|cp| cp.w == NOW || (cp.w.is_finite() && cp.w > 0.0));
    if !clamped || p < 2 || count < 4 || hi <= lo || (rational && !weights_positive) {
        return None;
    }
    let (end_i, next_i) = if start {
        (0, 1)
    } else {
        (count.checked_sub(1)?, count.checked_sub(2)?)
    };
    let end = *nurb.cpts().get(end_i)?;
    let next = *nurb.cpts().get(next_i)?;
    let w_end = if rational { end.w } else { 1.0 };
    let w = if rational { next.w } else { 1.0 };
    let e = [end.x / w_end, end.y / w_end, end.z / w_end];
    let n = [next.x / w, next.y / w, next.z / w];
    Some((next_i, w, n, e))
}

/// Not the fork's (#25966): puts the control point `i` of `c`, of weight `w`, at the
/// Euclidean point `to` (its first two coordinates on a UV curve, `dims` 2), and returns a
/// bound, rounded up, on how far any point of the curve moves: the control point's move, as
/// in [`move_end`] (the basis functions, times the weights over their sum on a rational curve
/// with positive weights, are non-negative and sum to one). `None`, with `c` unchanged, when
/// `to` or the bound is not finite.
fn put_control_point(c: &mut Curve, i: usize, w: f64, to: [f64; 3], dims: usize) -> Option<f64> {
    if !to.iter().take(dims).all(|c| c.is_finite()) {
        return None;
    }
    let CurveKind::BSpline(b) = c.kind_mut() else {
        return None;
    };
    let cp = b.nurb.as_mut()?.cpts_mut().get_mut(i)?;
    let was = *cp;
    cp.x = w * to[0];
    cp.y = w * to[1];
    if dims == 3 {
        cp.z = w * to[2];
    }
    // the control point's move, in rounded interval arithmetic
    let wi = Ivl::from(w);
    let part = |a: f64, b: f64| Ivl::from(b) / wi - Ivl::from(a) / wi;
    let (dx, dy) = (part(was.x, cp.x), part(was.y, cp.y));
    let dz = if dims == 3 {
        part(was.z, cp.z)
    } else {
        Ivl::from(0.0)
    };
    let moved = (dx * dx + dy * dy + dz * dz).sqrt().hi;
    if moved.is_finite() {
        Some(moved)
    } else {
        // put the control point back: `c` unchanged
        *cp = was;
        None
    }
}

/// Not the fork's (#25966): turns the end tangent of the clamped 3D B-spline `c` at its start
/// (`start`) or its end onto the direction `dir`, pointing into the curve: the control point
/// next to the end ([`end_leg`]) moves onto the ray from the end along `dir`, at the distance
/// it had from the end (a clamped curve leaves its end along that control polygon leg,
/// weighted or not). Returns the bound on the curve's move ([`put_control_point`]) and the
/// control point's move. `None`, with `c` unchanged, where [`end_leg`] has no leg or `dir`
/// or the move is not finite.
fn turn_end(c: &mut Curve, start: bool, dir: Vec3) -> Option<(f64, Vec3)> {
    let (i, w, n, e) = end_leg(c, start)?;
    let leg = Vec3::new(n[0] - e[0], n[1] - e[1], n[2] - e[2]);
    let (reach, norm) = (leg.length(), dir.length());
    if !(reach.is_finite() && norm.is_finite() && norm > 0.0) {
        return None;
    }
    let to = Vec3::new(e[0], e[1], e[2]) + dir * (reach / norm);
    let moved = put_control_point(c, i, w, [to.x, to.y, to.z], 3)?;
    Some((moved, to - Vec3::new(n[0], n[1], n[2])))
}

/// Not the fork's (#25966): moves the control point next to the start (`start`) or the end of
/// the clamped UV B-spline `c` ([`end_leg`]) by `(du, dv)`. `None`, with `c` unchanged, where
/// [`end_leg`] has no leg, or where the moved point would leave `domain` further than the side,
/// or than the point was ([`move_end`] holds its points there, but holding this one would turn
/// the leg off the direction it is moved onto).
fn shift_end_leg(c: &mut Curve, start: bool, du: f64, dv: f64, domain: Extent2d) -> Option<f64> {
    let (i, w, n, _) = end_leg(c, start)?;
    let to = [n[0] + du, n[1] + dv, 0.0];
    let (lo, hi) = (domain.min(), domain.max());
    for (t, (was, (lo, hi))) in to.iter().zip(n.iter().zip([(lo.x, hi.x), (lo.y, hi.y)])) {
        if !(lo.min(*was)..=hi.max(*was)).contains(t) {
            return None;
        }
    }
    put_control_point(c, i, w, to, 2)
}

/// Not the fork's (#30928): the first (`start`) or the last knot span of the clamped B-spline
/// `c` over its degree, the parameter length `h` of its end leg: its end derivative is
/// `(P_1 - P_0) / h`. `None` where [`end_leg`] has no leg or the span is empty.
fn end_span(c: &Curve, start: bool) -> Option<f64> {
    end_leg(c, start)?;
    let CurveKind::BSpline(b) = c.kind() else {
        return None;
    };
    let nurb = b.nurb.as_ref()?;
    let (p, knots) = (nurb.degree(), nurb.knots());
    let span = if start {
        knots.get(p + 1)? - knots.first()?
    } else {
        knots.last()? - knots.get(knots.len().checked_sub(p + 2)?)?
    };
    let h = span / p as f64;
    (h.is_finite() && h > 0.0).then_some(h)
}

/// Not the fork's (#30928): the move of the control point next to the start (`start`) or the
/// end of the clamped UV B-spline `uv` that makes its end leg `scale` times `(du, dv)`.
/// With `(du, dv)` the drop of a 3D curve's end leg and `scale` the UV curve's end span over
/// the 3D curve's ([`end_span`]), the UV curve's end derivative is then the drop of the 3D
/// curve's, whatever the UV leg was: the surface's image of the UV curve leaves the end as
/// the 3D curve does, to first order. A
/// UV curve's knots are not always its 3D curve's. On the torus of #30928 the UV curve's
/// last span before the branch point was 7.4e-5 where the 3D curve's was 3.6e-5, its leg
/// 4.9e-5 long and along the branch already where the 3D leg was 1.2e-5 and hooked; moved
/// by the drop of the 3D control point's move the leg left the branch by 3 degrees and the
/// next one turned back by 16, a radius of curvature of 6.4e-5 that the model check
/// refused. `None` where [`end_leg`] has no leg.
fn uv_leg_move(uv: &Curve, start: bool, scale: f64, du: f64, dv: f64) -> Option<(f64, f64)> {
    let (_, _, n, e) = end_leg(uv, start)?;
    Some((e[0] + scale * du - n[0], e[1] + scale * dv - n[1]))
}

/// Not the fork's (#30928): a bound, rounded up, on how far any point of the clamped 3D
/// B-spline `c` moves when its control point next to the start (`start`) or the end
/// ([`end_leg`]) moves by `moved`. A point of the curve moves by `moved` times that control
/// point's basis function (times its weight over the weights' sum on a rational curve),
/// which is 1 at most: `moved` bounds it on any curve. Where the curve has no weights and
/// its end span is a Bézier piece, the knot at the span's inner end of the degree's
/// multiplicity `p` (a marcher's curve: each of its spans is one), that basis function is
/// the Bernstein polynomial `p s (1 - s)^(p - 1)` over the span and 0 past it, at most
/// `(1 - 1/p)^(p - 1)` at `s = 1/p`: 4/9 of `moved` for the degree 3.
fn curve_move(c: &Curve, start: bool, moved: f64) -> f64 {
    let CurveKind::BSpline(b) = c.kind() else {
        return moved;
    };
    let (Some(nurb), Some(_)) = (b.nurb.as_ref(), end_leg(c, start)) else {
        return moved;
    };
    let (p, knots) = (nurb.degree(), nurb.knots());
    // the knots at the end span's inner end
    let inner = if start {
        knots.get(p + 1..=2 * p)
    } else {
        knots
            .len()
            .checked_sub(2 * p + 1)
            .and_then(|from| knots.get(from..from + p))
    };
    let bezier = inner.is_some_and(|ks| ks.first() == ks.last());
    if !bezier || nurb.cpts().iter().any(|cp| cp.w != NOW) {
        return moved;
    }
    let one = Ivl::from(1.0);
    let base = one.sub_ulp(one.div_ulp(Ivl::from(p as f64)));
    let mut bound = Ivl::from(moved);
    for _ in 1..p {
        bound = bound.mul_ulp(base);
    }
    bound.hi
}

/// Not the fork's (#25966): the branch of `lines` that a piece split at the singular point
/// `node` runs along there, as its index in `lines` and its direction signed into the piece;
/// `None` where no branch is clearly its own. It is the line nearest the chord from the node
/// to the piece's 3D curve `c3` at its first knot at least `reach` away from its start
/// (`start`) or its end (its far end when none is), within 30 degrees of it and nearer it
/// than the other line.
fn piece_branch(
    k: &Kernel,
    c3: &Curve,
    lines: [Vec3; 2],
    node: &TcPt,
    reach: f64,
    start: bool,
) -> Result<Option<(usize, Vec3)>> {
    let (knots, _) = c3.knots(k, None)?;
    let mut far = None;
    let mut ordered = knots;
    if !start {
        ordered.reverse();
    }
    for t in ordered {
        let q = c3.evaluate_point(k, t)?;
        far = Some(q);
        if q.distance(node.p) >= reach {
            break;
        }
    }
    let Some(far) = far else {
        return Ok(None);
    };
    let chord = far - node.p;
    let chord = chord - node.n * node.n.dot(chord);
    let Some((_, chord)) = chord.length_and_unit() else {
        return Ok(None);
    };
    let [first, second] = lines.map(|l| if l.dot(chord) < 0.0 { -l } else { l });
    let (index, best, other) = if first.dot(chord) >= second.dot(chord) {
        (0, first, second)
    } else {
        (1, second, first)
    };
    // within 30 degrees, and nearer than the other line
    if best.dot(chord) < 0.866_025_403_784_438_6 || best.dot(chord) <= other.dot(chord) {
        return Ok(None);
    }
    Ok(Some((index, best)))
}

/// Not the fork's (#25966): turns the end of a piece that a split left at the singular
/// point `node` onto the branch it runs along ([`piece_branch`]), and returns the bound on
/// its 3D curve's move ([`turn_end`]); `0.0` with the piece unchanged where no branch is
/// clearly its own.
///
/// The 3D curve's end tangent is turned onto the branch; the control point next to the end
/// of each UV curve moves by the drop of the 3D control point's move into that surface's
/// parameters at the node (the inverse of the surface's first derivatives on the tangent
/// plane), so the surface's image of the UV curve follows the 3D curve's turn to first order,
/// exactly on an affine surface, and the UV curve's end tangent is the drop of the 3D one
/// where it was before. Turning each curve onto its own direction at its own leg length would
/// not do that on a surface that scales its parameters unevenly. That holds for a UV curve
/// whose end span is the 3D curve's, its end leg then the drop of the 3D one. Where the spans
/// differ the legs are not each other's images, and the UV leg is put where its end
/// derivative is the drop of the turned 3D one ([`uv_leg_move`]). The piece is turned in all
/// three curves or in none: `0.0`, with the piece unchanged, where a turn fails or a UV
/// curve's moved control point would leave its domain ([`shift_end_leg`]).
///
/// The trace keeps one tangent at a point where it turns from one branch onto the other
/// (a branch point on the side of a domain, where the branch it came in on leaves it): the
/// tangent `n1 x n2` there, which vanishes, is the limit along neither branch. Both pieces
/// left that tangent at their ends over their last span, a hook of about `1e-5` onto the
/// branches' bisector; the edges made from them read as tangent at the vertex, and a
/// boolean joined them across it into one edge with a corner it could not fit (#25966).
/// Only such pieces are turned (the caller's check that the two pieces at the point run
/// along different branches): a trace that passes through the point along one branch
/// leaves it along that branch already, to the trace's tolerance. And only a hook within
/// that tolerance `tol` is turned: `0.0`, with the piece unchanged, where the turn may
/// move a point of the 3D curve further than `tol` ([`curve_move`]). The hook
/// of #25966 moved its control point by 3.6e-6 at the tolerance 5e-6. The hook of a torus
/// whose seam is the equator a cylinder touches from inside (#30928) moved its control point
/// by 6.0e-6 and its curve, a Bézier piece there, by 4/9 of that, 2.7e-6: left unturned it
/// went on past the side of the torus's domain, and the split was put back. A piece of a
/// circle-to-rectangle loft's shell, which went on along the other branch for 1.2e-4 before
/// it turned onto its own, would have moved its control point by 9e-5 and its offset loop
/// no longer closed within the tolerance.
///
/// Under [`HookTurns::ByControlPoint`] the limit holds for the control point, and every UV curve
/// moves by the drop of its move, as before #30928. A shell asks for that first (#40041).
/// Under [`HookTurns::ByCurve`] with [`NodeEnds::Paired`] an end whose control point would move
/// past it is left as traced, but a UV curve with another end span still follows its 3D curve.
#[allow(clippy::too_many_arguments)] // the piece's three curves and where they end
fn leave_along_branch(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    lines: [Vec3; 2],
    node: &TcPt,
    reach: f64,
    tol: f64,
    start: bool,
    pieces: [&mut Curve; 3],
    domains: [Extent2d; 2],
) -> Result<f64> {
    let [c3, uv1, uv2] = pieces;
    let Some((_, best)) = piece_branch(k, c3, lines, node, reach, start)? else {
        return Ok(0.0);
    };
    let [dom1, dom2] = domains;
    let mut turned = [
        c3.clone_for_evaluation()?,
        uv1.clone_for_evaluation()?,
        uv2.clone_for_evaluation()?,
    ];
    let [t3, tuv1, tuv2] = &mut turned;
    let Some((moved, shift)) = turn_end(t3, start, best) else {
        return Ok(0.0);
    };
    // a hook within the trace's tolerance only: a leg further off its branch is the
    // curve's own shape, which the turn would bend
    if curve_move(t3, start, moved) > tol {
        return Ok(0.0);
    }
    // where the control point moves past the tolerance, or a UV curve's end span is not the 3D
    // curve's, the two ways to turn an end differ: noted, so a refused operation can be done
    // again the other way
    let readings = k.contact_readings();
    let by_control_point = readings.hook_turns() == HookTurns::ByControlPoint;
    let span = end_span(t3, start);
    let spans = [end_span(tuv1, start), end_span(tuv2, start)];
    let other_spans = spans.iter().any(|own| *own != span);
    let past = moved > tol;
    if past || other_spans {
        readings.note_hook_in_doubt();
    }
    // (a turn past the tolerance may also part two pieces that run on into each other at the
    // node: left as traced where the caller asks for that, noted where not)
    if past && (by_control_point || readings.node_ends() == NodeEnds::Paired) {
        return Ok(0.0);
    }
    let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, &node.x, shift)? else {
        return Ok(0.0);
    };
    let mut moves = [(du1, dv1), (du2, dv2)];
    if other_spans && !by_control_point {
        // a UV curve whose end span is not the 3D curve's: its leg is not the drop of the
        // 3D one, and goes where its end derivative is the drop of the turned 3D one
        let (Some(span), Some((_, _, n, e))) = (span, end_leg(t3, start)) else {
            return Ok(0.0);
        };
        let leg = Vec3::new(n[0] - e[0], n[1] - e[1], n[2] - e[2]);
        let Some([lu1, lv1, lu2, lv2]) = tracer.drop_dir(k, &node.x, leg)? else {
            return Ok(0.0);
        };
        let legs = [(lu1, lv1), (lu2, lv2)];
        let uvs = [&*tuv1, &*tuv2];
        for (((to, uv), own), (lu, lv)) in moves.iter_mut().zip(uvs).zip(spans).zip(legs) {
            if own == Some(span) {
                continue;
            }
            let Some(own) = own else {
                return Ok(0.0);
            };
            let Some(m) = uv_leg_move(uv, start, own / span, lu, lv) else {
                return Ok(0.0);
            };
            *to = m;
        }
    }
    let [(du1, dv1), (du2, dv2)] = moves;
    if shift_end_leg(tuv1, start, du1, dv1, dom1).is_none()
        || shift_end_leg(tuv2, start, du2, dv2, dom2).is_none()
    {
        return Ok(0.0);
    }
    if past {
        readings.note_pair_turned();
    }
    let [t3, tuv1, tuv2] = turned;
    *c3 = t3;
    *uv1 = tuv1;
    *uv2 = tuv2;
    Ok(moved)
}

/// How many times [`uv_curve_in_domain`] halves a Bézier piece at most. A halving brings
/// the piece's control polygon four times nearer its curve (de Casteljau: the polygon's
/// distance from the curve is of its second differences, which a halving quarters), so
/// after 26 halvings it has come nearer by `4^-26 = 2^-52`, the relative rounding of the
/// coefficients themselves: deeper halving cannot decide what the rounding hides.
const HALVINGS: usize = 26;

/// How many Bézier pieces [`uv_curve_in_domain`] tries at most for one side of the domain.
/// A piece is halved only while a coefficient is below the side, near where the curve comes
/// closest to it, so a decided case needs a few pieces per halving there.
const PIECES: usize = 4096;

/// Whether every point of the UV curve `c` is proved to lie in `domain`, its whole natural
/// interval (solidcore's, not the fork's: `docs/ssi.md` section 8, item 6).
///
/// Each side of the domain is one inequality, `u >= u_min` say. With the homogeneous control
/// points `(X_i, Y_i, W_i)` (`W_i = 1` without weights), `u(t) - u_min = f(t) / W(t)` with
/// `f = sum N_i (X_i - u_min W_i)` and `W = sum N_i W_i`, the same basis functions. With
/// every weight positive `W > 0`, so the side holds where `f >= 0`: a spline whose
/// coefficients are all non-negative is (the basis functions are). Where one is negative,
/// `f` is taken to its Bézier pieces by inserting each inner knot up to the degree (Boehm)
/// and each piece halved (de Casteljau) until its coefficients are all non-negative, at
/// most [`HALVINGS`] times and [`PIECES`] pieces. The coefficients are enclosed in rounded
/// intervals; each step makes a point between two others (a knot insertion's ratio lies in
/// `[0, 1]`, a halving's is 1/2), so each new coefficient is also held to the hull of its
/// two, and a coefficient that is exactly 0 stays exactly 0. A curve that runs along a side
/// with its control points on it is thereby proved, and so is one whose control points stand
/// past a side while the curve does not. Nothing is sampled.
///
/// `false`, meaning not proved, for a curve that is not a B-spline, has no NURB form, is not
/// clamped at both ends, has a weight that is not finite and positive or a coordinate that is
/// not finite, for one that leaves the domain, and for one not decided within the budget.
///
/// # Errors
///
/// [`SolidError::Cancelled`] when the kernel is cancelled: the cancel token is polled at each
/// knot insertion and each piece.
fn uv_curve_in_domain(k: &Kernel, c: &Curve, domain: &Extent2d) -> Result<bool> {
    let CurveKind::BSpline(b) = c.kind() else {
        return Ok(false);
    };
    let Some(nurb) = b.nurb.as_ref() else {
        return Ok(false);
    };
    let (p, knots, cpts) = (nurb.degree(), nurb.knots(), nurb.cpts());
    let Some(n) = cpts.len().checked_sub(1) else {
        return Ok(false);
    };
    if p == 0 || nonempty_spans(knots, p, n).is_none() || !is_clamped(knots, p) {
        return Ok(false);
    }
    let rational = cpts.iter().any(|cp| cp.w != NOW);
    let mut homogeneous = Vec::new();
    for cp in cpts {
        let w = if rational { cp.w } else { 1.0 };
        if !(w.is_finite() && w > 0.0 && cp.x.is_finite() && cp.y.is_finite()) {
            return Ok(false);
        }
        homogeneous.push((cp.x, cp.y, w));
    }
    let (lo, hi) = (domain.min(), domain.max());
    // each side: the coordinate, its bound, and whether the curve is to stay above it
    for (in_u, bound, above) in [
        (true, lo.x, true),
        (true, hi.x, false),
        (false, lo.y, true),
        (false, hi.y, false),
    ] {
        if bound
            == if above {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }
        {
            continue;
        }
        let coefs = homogeneous.iter().map(|&(u, v, w)| {
            let (x, w) = (Ivl::from(if in_u { u } else { v }), Ivl::from(w));
            let side = Ivl::from(bound).mul_ulp(w);
            if above {
                x.sub_ulp(side)
            } else {
                side.sub_ulp(x)
            }
        });
        if !spline_non_negative(k, p, knots, coefs.collect())? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `a x + (1 - a) y` for `a` in `[0, 1]`, enclosed: the rounded intervals, held to the hull of
/// `x` and `y` (where the point lies, whatever `a` is).
fn between(a: Ivl, x: Ivl, y: Ivl) -> Ivl {
    let a = Ivl::new(a.lo.max(0.0), a.hi.min(1.0));
    let s = a.mul_ulp(x).add_ulp(Ivl::from(1.0).sub_ulp(a).mul_ulp(y));
    Ivl::new(s.lo.max(x.lo.min(y.lo)), s.hi.min(x.hi.max(y.hi)))
}

/// Whether the spline of degree `p` on the clamped `knots` with the enclosed coefficients
/// `coefs` is proved non-negative over its whole domain ([`uv_curve_in_domain`]). The
/// kernel's cancel token is polled at each knot insertion and each piece.
fn spline_non_negative(
    kernel: &Kernel,
    p: usize,
    knots: &[f64],
    mut coefs: Vec<Ivl>,
) -> Result<bool> {
    if coefs.iter().all(|c| c.lo >= 0.0) {
        return Ok(true);
    }
    let mut knots = knots.to_vec();
    let (Some(&first), Some(&last)) = (
        knots.get(p),
        knots.len().checked_sub(p + 1).and_then(|i| knots.get(i)),
    ) else {
        return Ok(false);
    };
    let mut inner: Vec<f64> = knots
        .iter()
        .copied()
        .filter(|&t| first < t && t < last)
        .collect();
    inner.dedup();
    for tau in inner {
        // Boehm's insertion of `tau` into the span `[U_k, U_k+1)` that holds it, up to the degree
        while knots.iter().filter(|&&t| t == tau).count() < p {
            kernel.check_cancelled(OP)?;
            let Some(k) = knots.iter().rposition(|&t| t <= tau) else {
                return Ok(false);
            };
            let Some(from) = k.checked_sub(p) else {
                return Ok(false);
            };
            let mut next = Vec::new();
            for i in 0..=coefs.len() {
                let c = if i <= from {
                    coefs.get(i)
                } else if i > k {
                    coefs.get(i - 1)
                } else {
                    let (Some(&u_i), Some(&u_ip), Some(&c_i), Some(&c_prev)) = (
                        knots.get(i),
                        knots.get(i + p),
                        coefs.get(i),
                        coefs.get(i - 1),
                    ) else {
                        return Ok(false);
                    };
                    let a = Ivl::from(tau)
                        .sub_ulp(Ivl::from(u_i))
                        .div_ulp(Ivl::from(u_ip).sub_ulp(Ivl::from(u_i)));
                    next.push(between(a, c_i, c_prev));
                    continue;
                };
                let Some(&c) = c else {
                    return Ok(false);
                };
                next.push(c);
            }
            coefs = next;
            // `k` came from `rposition`, so the new knot goes right after it (as `insert(k + 1)`)
            knots = knots
                .iter()
                .take(k + 1)
                .copied()
                .chain(std::iter::once(tau))
                .chain(knots.iter().skip(k + 1).copied())
                .collect();
        }
    }
    // each non-empty span's coefficients are now its Bézier piece's
    let Some(spans) = coefs
        .len()
        .checked_sub(1)
        .and_then(|n| nonempty_spans(&knots, p, n))
    else {
        return Ok(false);
    };
    let mut stack = Vec::new();
    for i in spans {
        let Some(piece) = i.checked_sub(p).and_then(|from| coefs.get(from..=i)) else {
            return Ok(false);
        };
        stack.push((piece.to_vec(), 0));
    }
    let mut tried = 0;
    while let Some((piece, depth)) = stack.pop() {
        kernel.check_cancelled(OP)?;
        tried += 1;
        if tried > PIECES {
            return Ok(false);
        }
        if piece.iter().all(|c| c.lo >= 0.0) {
            continue;
        }
        // a piece's end coefficients are the curve's own values there
        let ends = [piece.first(), piece.last()];
        if depth >= HALVINGS || ends.iter().any(|e| e.is_none_or(|e| e.hi < 0.0)) {
            return Ok(false);
        }
        // de Casteljau at 1/2
        let (mut left, mut right, mut row) = (Vec::new(), Vec::new(), piece);
        while let (Some(&l), Some(&r)) = (row.first(), row.last()) {
            left.push(l);
            right.push(r);
            row = row
                .windows(2)
                .filter_map(|w| match w {
                    [a, b] => Some(between(Ivl::from(0.5), *b, *a)),
                    _ => None,
                })
                .collect();
        }
        right.reverse();
        stack.push((left, depth + 1));
        stack.push((right, depth + 1));
    }
    Ok(true)
}

/// Whether the UV curve `c` on `srf` is proved to run along one side of `domain` over its whole
/// length (solidcore's, not the fork's): every point of the surface under it within `tol` of the
/// one with the parameter that is constant on that side put onto it.
///
/// `|S_u|` and `|S_v|` are bounded over the strip about the side ([`MoveBound::speed_over`]), so
/// a parameter no further from the side than `tol` over the bound moves the point by no more than
/// `tol`; the curve is proved inside that strip on its control points ([`uv_curve_in_domain`]).
/// Nothing is sampled. `false`, meaning not proved, for a surface without such a bound.
///
/// # Errors
///
/// As [`uv_curve_in_domain`].
fn runs_along_a_side(
    k: &Kernel,
    srf: &Surface,
    c: &Curve,
    domain: &Extent2d,
    tol: f64,
) -> Result<bool> {
    let Some(bound) = MoveBound::of_refit(k, srf) else {
        return Ok(false);
    };
    let (lo, hi) = (domain.min(), domain.max());
    for (in_u, side) in [(true, lo.x), (true, hi.x), (false, lo.y), (false, hi.y)] {
        if !side.is_finite() {
            continue;
        }
        // the strip `width` to either side of it, and as much past both its ends
        let strip = |width: f64| {
            let mut strip = if in_u {
                Extent2d::from_bounds(side, lo.y, side, hi.y)
            } else {
                Extent2d::from_bounds(lo.x, side, hi.x, side)
            };
            *strip.expand_absolute(width)
        };
        // the speed across the side over that strip
        let speed = |width: f64| {
            let (from, to) = (strip(width).min(), strip(width).max());
            bound
                .speed_over([from.x, to.x], [from.y, to.y])
                .map(|(u, v)| if in_u { u } else { v })
                .filter(|s| *s > 0.0)
        };
        // the width the speed on the side itself allows, then what the speed over that strip
        // does; rounded down
        let Some(first) = speed(0.0).map(|s| tol / s) else {
            continue;
        };
        let Some(width) = speed(first).map(|s| first.min(tol / s) * (1.0 - 4.0 * f64::EPSILON))
        else {
            continue;
        };
        let strip = strip(width);
        if uv_curve_in_domain(k, c, &strip)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn at(v: &[f64], i: usize) -> Result<f64> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "sample index out of range"))
}

/// Whether two branches of the crossing part at the node `x`, at a sine of more than `least`
/// ([`PARTING`] at a near node, [`BRANCHES_PART`] at a branch point). Where two surfaces touch along
/// a curve they are a hair apart all the way and every point of it solves as a node too, and
/// rounding makes two lines of its one direction ([`branch_lines`]), apart by the square root of
/// the relative error of the curvatures: nothing to cut a curve at.
fn branches_part(k: &Kernel, tracer: &TangentTracer<'_>, x: &[f64; 4], least: f64) -> Result<bool> {
    Ok(branch_lines(k, tracer, x)?.is_some_and(|[a, b]| a.cross(b).length() > least))
}

/// The sine of the angle at which two branches part at a near node ([`branches_part`]), about six
/// degrees.
const PARTING: f64 = 0.1;

/// Where a crossing curve passes a near node: a point where the surfaces lie parallel, no more
/// than the trace's tolerance apart, and two branches of their crossing come together. The curve
/// passes beside it, not through it, and on which side is settled by a gap under the tolerance.
pub(crate) struct NearPass {
    /// The curve, by its place in the curve arrays.
    pub(super) curve: usize,
    /// The parameter at which it comes closest.
    pub(super) t: f64,
    pub(super) node: TcPt,
}

/// The sine of the angle between two surfaces' normals under which a curve may be passing a near
/// node ([`NearPass`]).
const NEARLY_PARALLEL: f64 = 1.0e-2;

/// `sm_SplitCurvesAtSingularPoints`: splits every crossing or near-tangent B-spline
/// curve (and its two UV curves) where the surface normals turn parallel inside it:
/// `s(t) = |n1 x n2|` is sampled 8 times per knot span, each sharp local minimum is
/// refined by golden section, and the curve is split where `s < 1e-6`, the angle rises
/// above `1e-3` again both between the previous split (or the start) and the point and
/// after it, and the point lies more than `10 * tol_3d` from both ends. Not the fork's
/// (#19957): the split is at the singular point itself ([`singular_point`], solved in
/// `uv_domains` by the tangent tracer of model size `size`), where both pieces' 3D and UV
/// curves are made to end ([`move_end`]); a minimum where no such point solves is no
/// singular point and is not split. Not the fork's either (solidcraft#36413): a trace that came
/// in on one branch and left on the other cuts the corner between them, so its sine stays above
/// `1e-6`; where it passes a singular point no further off than a trace may ([`within_trace`])
/// and two branches cross there ([`branches_part`]) it is split at its nearest point to it.
/// The fork split at the sine's minimum, which is where
/// this approximation of the curve passes closest to the singular point: two branches
/// crossing there, each split at its own minimum, ended 1.5e-5 to 4.5e-5 apart, more
/// than the tolerance, and the boolean found no vertex where they meet. The leading part
/// stays in place; each tail is appended to the arrays with the curve's type. Every
/// piece's deviation is `piece_deviation`'s: the parent's, grown by the certified move of
/// its ends onto the singular point and of any end-span cleanup (3D only; the UV curves'
/// move is not recorded); a curve with a piece that has none is left as it was, as is one
/// whose first move failed. The UV curves' moves are held in `uv_domains` ([`move_end`]),
/// and a curve one of whose moved UV curves is not proved inside its domain, enlarged by
/// the trace's `uv_tol` (`EFF_ZERO (1 + max_dimension)`, [`uv_curve_in_domain`]), is left
/// as it was too, unless the trace turned there from one branch onto the other, one of its
/// pieces runs along a side of a domain ([`runs_along_a_side`]) and its UV curves were not
/// proved inside before the split either.
///
/// # Errors
///
/// Those of `GetKnots`, the curve evaluations, `IsDegenerate` and the UV curves'
/// `CreateBySplitCurve` (`SER`); [`SolidError::Unported`] from any evaluation.
#[allow(clippy::too_many_arguments)] // the fork's five curve arrays
pub(crate) fn split_curves_at_singular_points(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    size: f64,
    curves_3d: &mut Vec<Curve>,
    uv1_curves: &mut Vec<Curve>,
    uv2_curves: &mut Vec<Curve>,
    curve_types: &mut Vec<TsectCurveType>,
    deviations: &mut Vec<f64>,
    near_passes: &mut Vec<NearPass>,
) -> Result<()> {
    const SAMPLES_PER_SPAN: usize = 8;
    let golden = 0.5 * (sqrt(5.0) - 1.0);
    let mut tracer = TangentTracer::new([srf1, srf2], uv_domains, tol_3d, size);
    // it takes two surfaces for touching when a tenth of its tolerance apart: this one, when the
    // trace's tolerance apart
    let mut wider = TangentTracer::new([srf1, srf2], uv_domains, 10.0 * tol_3d, size);
    let reach = node_reach(tol_3d, size);
    // a curve passes a gap `g` at a distance of about `sqrt(2 g r)`, `r` the radius the surfaces
    // part with: farther than one that misses the point by the trace's error
    let near_reach = 10.0 * reach;

    // (solidcraft#36413) the singular points solved so far, and the curves still to split. The
    // solve can fail from one trace's points and find the point from another's, a hair beside
    // them (where patches of an extended surface join, its curvature jumps); a trace that then
    // stayed whole was a second copy of the pieces the others were split into. So a trace on
    // which it fails where the normals are parallel waits until the others are done, and is
    // split at the point one of them gave.
    let mut nodes: Vec<TcPt> = Vec::new();
    let mut order: std::collections::VecDeque<(usize, bool)> =
        (0..curves_3d.len()).map(|ii| (ii, false)).collect();
    'curves: while let Some((ii, again)) = order.pop_front() {
        let (Some(c3), Some(uv1), Some(uv2)) =
            (curves_3d.get(ii), uv1_curves.get(ii), uv2_curves.get(ii))
        else {
            continue;
        };
        let curve_type = curve_types
            .get(ii)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "curve types shorter than curves"))?;
        if curve_type != TsectCurveType::Crossing && curve_type != TsectCurveType::NearTangent {
            continue;
        }
        if !matches!(c3.kind(), CurveKind::BSpline(_)) || c3.is_degenerate(k, EFF_ZERO, None)? {
            continue;
        }

        // sample s(t) on every knot span
        let (knots, _) = c3.knots(k, None)?;
        if knots.len() < 2 {
            continue;
        }
        let mut ts = Vec::new();
        let mut ss = Vec::new();
        for span in knots.windows(2) {
            let (k0, k1) = (at(span, 0)?, at(span, 1)?);
            for jj in 0..SAMPLES_PER_SPAN {
                let t = k0 + (k1 - k0) * (jj as f64) / (SAMPLES_PER_SPAN as f64);
                ts.push(t);
                ss.push(singular_sine(k, srf1, srf2, uv1, uv2, t)?);
            }
        }
        let last_knot = at(&knots, knots.len() - 1)?;
        ts.push(last_knot);
        ss.push(singular_sine(k, srf1, srf2, uv1, uv2, last_knot)?);

        let start = c3.evaluate_point(k, at(&ts, 0)?)?;
        let end = c3.evaluate_point(k, at(&ts, ts.len() - 1)?)?;

        let mut splits = Vec::new();
        // how far the near nodes it is split at lie from the surfaces, at most: half their gap,
        // for a node's point is the mean of the two surfaces' ([`TcPt`])
        let mut split_off = 0.0_f64;
        let first_pass = near_passes.len();
        let mut last_split_index = 0; // sample index of the previous split (or the curve start)
        for kk in 1..ss.len().saturating_sub(1) {
            let (s_prev, s_k, s_next) = (at(&ss, kk - 1)?, at(&ss, kk)?, at(&ss, kk + 1)?);
            if s_k < 0.0 || s_prev < 0.0 || s_next < 0.0 {
                continue;
            }
            if !(s_k <= s_prev && s_k < s_next) {
                continue;
            }
            // golden section refine on [t(k-1), t(k+1)]
            let (mut a, mut b) = (at(&ts, kk - 1)?, at(&ts, kk + 1)?);
            let mut c = b - golden * (b - a);
            let mut d = a + golden * (b - a);
            let mut fc = singular_sine(k, srf1, srf2, uv1, uv2, c)?;
            let mut fd = singular_sine(k, srf1, srf2, uv1, uv2, d)?;
            let mut it = 0;
            while it < 80 && b - a > EFF_ZERO * (1.0 + a.abs()) {
                if fc < fd {
                    b = d;
                    d = c;
                    fd = fc;
                    c = b - golden * (b - a);
                    fc = singular_sine(k, srf1, srf2, uv1, uv2, c)?;
                } else {
                    a = c;
                    c = d;
                    fc = fd;
                    d = a + golden * (b - a);
                    fd = singular_sine(k, srf1, srf2, uv1, uv2, d)?;
                }
                it += 1;
            }
            let t_star = 0.5 * (a + b);
            let s_star = singular_sine(k, srf1, srf2, uv1, uv2, t_star)?;
            let p = c3.evaluate_point(k, t_star)?;
            // the curve must really cross the point: the intersection angle has to rise
            // again between the previous split (or the curve start) and this point and
            // between this point and the curve end
            let rise = |range: core::ops::Range<usize>| {
                ss.get(range)
                    .unwrap_or_default()
                    .iter()
                    .fold(0.0_f64, |m, &s| if s > m { s } else { m })
            };
            let rise_before = rise(last_split_index..kk);
            let rise_after = rise(kk + 1..ss.len());
            // a true crossing on both sides, away from the curve ends
            if !(s_star >= 0.0
                && rise_before > 1.0e-3
                && rise_after > 1.0e-3
                && p.distance(start) > 10.0 * tol_3d
                && p.distance(end) > 10.0 * tol_3d)
            {
                continue;
            }
            let solved = singular_point(k, &mut tracer, srf1, srf2, uv1, uv2, t_star, reach)?;
            // the contact there, whether another trace gave it
            let contact = match solved {
                // (a contact that solves only within the tolerance: held against the others')
                Some(node) if node.gap > EFF_ZERO * (1.0 + size) => {
                    if !again {
                        // (read again from its start then, near passes too)
                        near_passes.truncate(first_pass);
                        order.push_back((ii, true));
                        continue 'curves;
                    }
                    if beside_a_node(k, c3, &nodes, (&ts, &ss), t_star, reach, tol_3d)? {
                        continue;
                    }
                    Some((node, false))
                }
                Some(node) => {
                    nodes.push(node);
                    Some((node, false))
                }
                None if s_star < PARALLEL && !again => {
                    near_passes.truncate(first_pass);
                    order.push_back((ii, true));
                    continue 'curves;
                }
                None => nodes
                    .iter()
                    .map(|n| (n.p.distance(p), n))
                    .filter(|&(d, _)| d <= reach)
                    .min_by(|(a, _), (b, _)| a.total_cmp(b))
                    .map(|(_, &node)| (node, true)),
            };
            // parallel to numerical precision there, or (solidcore's, solidcraft#36413) a
            // trace that turned at the point from one branch onto the other: it cuts the
            // corner between them, so its sine never falls to zero, yet it passes the point
            // as near as a trace of either branch may, and is split where it comes closest
            let mut split = match contact {
                Some((node, false)) if s_star < 1.0e-6 => Some((t_star, node)),
                // no dip: beside a curve along which the surfaces touch the sine stays level
                Some((node, _)) if min2(rise_before, rise_after) >= 10.0 * s_star => {
                    match nearest_on(k, c3, node.p, tol_3d)? {
                        Some((t, distance)) => {
                            let sine = singular_sine(k, srf1, srf2, uv1, uv2, t)?;
                            let through = sine >= 0.0
                                && within_trace(distance, sine, 2.0 * tol_3d, reach)
                                && branches_part(k, &tracer, &node.x, BRANCHES_PART)?;
                            through.then_some((t, node))
                        }
                        None => None,
                    }
                }
                _ => None,
            };
            if split.is_none() && solved.is_none() && s_star < 1.0e-6 {
                // the surfaces miss each other there by no more than the tolerance
                let near = singular_point(k, &mut wider, srf1, srf2, uv1, uv2, t_star, reach)?;
                if let Some(near) = near.filter(|near| near.gap <= tol_3d) {
                    if branches_part(k, &wider, &near.x, PARTING)? {
                        split_off = split_off.max(0.5 * near.gap);
                        split = Some((t_star, near));
                    }
                }
            }
            let Some((split, node)) = split else {
                // it passes beside the point where the surfaces are parallel, or they miss
                // each other there by more than the solve takes for a contact
                if s_star < NEARLY_PARALLEL {
                    let near =
                        singular_point(k, &mut wider, srf1, srf2, uv1, uv2, t_star, near_reach)?;
                    if let Some(node) = near {
                        if node.gap <= tol_3d && branches_part(k, &wider, &node.x, PARTING)? {
                            near_passes.push(NearPass {
                                curve: ii,
                                t: t_star,
                                node,
                            });
                        }
                    }
                }
                continue;
            };
            // the splits rise along the curve, each at a point of its own
            if splits.last().is_some_and(|&(before, last): &(f64, TcPt)| {
                split <= before || last.p.distance(node.p) <= 10.0 * tol_3d
            }) {
                continue;
            }
            splits.push((split, node));
            last_split_index = kk;
        }

        // split from the last parameter down: the curve keeps the leading part, each new
        // curve is a tail
        if splits.is_empty() {
            continue;
        }
        // the parents stay as they are, for the pieces' deviations and to be put back; the
        // splits work on exact copies (`clone_for_evaluation`: no copy-constructor knot
        // fix-up, so the copies are the parents bit for bit)
        let (Some(c3), Some(uv1), Some(uv2)) = (
            curves_3d.get_mut(ii),
            uv1_curves.get_mut(ii),
            uv2_curves.get_mut(ii),
        ) else {
            continue;
        };
        let (work_3, work_uv1, work_uv2) = (
            c3.clone_for_evaluation()?,
            uv1.clone_for_evaluation()?,
            uv2.clone_for_evaluation()?,
        );
        let parent_3 = core::mem::replace(c3, work_3);
        let parent_uv1 = core::mem::replace(uv1, work_uv1);
        let parent_uv2 = core::mem::replace(uv2, work_uv2);
        let mut tails = Vec::new();
        let mut ended = true;
        // how far the moves onto the singular points may have moved the lead's 3D curve
        let mut lead_moved = 0.0_f64;
        // the singular point the lead now ends at, with its branches (none: the curve's end)
        let mut lead_end: Option<([Vec3; 2], TcPt)> = None;
        for &(split, node) in splits.iter().rev() {
            let (Some(c3), Some(uv1), Some(uv2)) = (
                curves_3d.get_mut(ii),
                uv1_curves.get_mut(ii),
                uv2_curves.get_mut(ii),
            ) else {
                break;
            };
            let Some(tail_3) = ignored(c3.create_by_split_curve(k, split))? else {
                continue;
            };
            let mut tail_uv1 = uv1.create_by_split_curve(k, split)?;
            let mut tail_uv2 = uv2.create_by_split_curve(k, split)?;
            let mut tail_3 = tail_3;
            // both pieces end at the singular point
            let [u1, v1, u2, v2] = node.x;
            let Point3 { x, y, z } = node.p;
            let lead_move = move_end(c3, false, x, y, Some(z), None);
            let tail_move = move_end(&mut tail_3, true, x, y, Some(z), None);
            let [dom1, dom2] = uv_domains;
            for (piece, start, (pu, pv), dom) in [
                (&mut *uv1, false, (u1, v1), dom1),
                (&mut tail_uv1, true, (u1, v1), dom1),
                (&mut *uv2, false, (u2, v2), dom2),
                (&mut tail_uv2, true, (u2, v2), dom2),
            ] {
                ended &= move_end(piece, start, pu, pv, None, Some(dom)).is_some();
            }
            let (Some(lead_move), Some(tail_move)) = (lead_move, tail_move) else {
                ended = false;
                break;
            };
            // the tail carries the lead's earlier moves and its own start's
            let tail_moved = (Ivl::from(lead_moved) + Ivl::from(tail_move)).hi;
            lead_moved = (Ivl::from(lead_moved) + Ivl::from(lead_move)).hi;
            // the branches there, for the turns once every piece is moved (#25966): only
            // where the trace turned there from one branch onto the other, the two pieces
            // running along different branches; a trace that passes through along one
            // branch already leaves the point along it
            let mut lines = None;
            if let Some(found) = branch_lines(k, &tracer, &node.x)? {
                let lead_branch = piece_branch(k, c3, found, &node, reach, false)?;
                let tail_branch = piece_branch(k, &tail_3, found, &node, reach, true)?;
                let turned = matches!(
                    (lead_branch, tail_branch),
                    (Some((lead_i, _)), Some((tail_i, _))) if lead_i != tail_i
                );
                if turned {
                    lines = Some((found, node));
                }
            }
            tails.push((tail_3, tail_uv1, tail_uv2, tail_moved, lines, lead_end));
            lead_end = lines;
        }
        // each piece leaves its singular points along its own branches (#25966), turned
        // after every move onto them: a later split's move of a piece's start reaches the
        // control points of the whole piece, the one next to its end too, and would turn that
        // end off its branch again
        if ended {
            let turn = |pieces: [&mut Curve; 3],
                        start: bool,
                        at: Option<([Vec3; 2], TcPt)>|
             -> Result<f64> {
                let Some((lines, node)) = at else {
                    return Ok(0.0);
                };
                leave_along_branch(
                    k, &tracer, lines, &node, reach, tol_3d, start, pieces, uv_domains,
                )
            };
            if let (Some(c3), Some(uv1), Some(uv2)) = (
                curves_3d.get_mut(ii),
                uv1_curves.get_mut(ii),
                uv2_curves.get_mut(ii),
            ) {
                let turned = turn([c3, uv1, uv2], false, lead_end)?;
                lead_moved = (Ivl::from(lead_moved) + Ivl::from(turned)).hi;
            }
            for (tail_3, tail_uv1, tail_uv2, moved, start_at, end_at) in &mut tails {
                let first = turn(
                    [&mut *tail_3, &mut *tail_uv1, &mut *tail_uv2],
                    true,
                    *start_at,
                )?;
                let last = turn(
                    [&mut *tail_3, &mut *tail_uv1, &mut *tail_uv2],
                    false,
                    *end_at,
                )?;
                *moved = (Ivl::from(*moved) + Ivl::from(first) + Ivl::from(last)).hi;
            }
        }
        // every moved UV curve is proved inside its domain, or the parents go back: holding
        // the control points keeps in only a curve whose control points were in. The
        // domain is the trace's: each enlarged by `EFF_ZERO (1 + its largest coordinate)`,
        // the `uv_tol` within which `trace_curve_with` takes a traced point to be in it
        // (`check_in_domains`); the traced parents themselves touch a side from just past it
        let [dom1, dom2] = uv_domains.map(|mut dom| {
            let uv_tol = EFF_ZERO * (1.0 + dom.max_dimension());
            *dom.expand_absolute(uv_tol)
        });
        let inside = |uv1: Option<&Curve>, uv2: Option<&Curve>| -> Result<bool> {
            let (Some(uv1), Some(uv2)) = (uv1, uv2) else {
                return Ok(false);
            };
            Ok(uv_curve_in_domain(k, uv1, &dom1)? && uv_curve_in_domain(k, uv2, &dom2)?)
        };
        // Parents not proved inside themselves do not hold their pieces to it where the trace
        // turned from one branch onto the other and one of the pieces runs along a side: it runs
        // past the side by the trace's own error (1e-7 on a box's edge), a cut and the moves take
        // no control point further out than it was, and putting such parents back would only
        // bring back the bend from one branch onto the other
        let mut held = true;
        if ended
            && tails.iter().any(|(_, _, _, _, lines, _)| lines.is_some())
            && !inside(Some(&parent_uv1), Some(&parent_uv2))?
        {
            let leads = uv1_curves.get(ii).zip(uv2_curves.get(ii));
            let pieces = leads.into_iter().chain(tails.iter().map(|t| (&t.1, &t.2)));
            let [side1, side2] = uv_domains;
            for (uv1, uv2) in pieces {
                if runs_along_a_side(k, srf1, uv1, &side1, tol_3d)?
                    || runs_along_a_side(k, srf2, uv2, &side2, tol_3d)?
                {
                    held = false;
                    break;
                }
            }
        }
        if ended && held {
            ended = inside(uv1_curves.get(ii), uv2_curves.get(ii))?;
            for (_, uv1, uv2, ..) in &tails {
                ended = ended && inside(Some(uv1), Some(uv2))?;
            }
        }
        let deviation = deviations
            .get(ii)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "deviations shorter than curves"))?;
        // each piece's deviation, certified against its parent (solidcore's, not the
        // fork's copy): `None` puts the parents back, as for a curve none of whose cuts held
        // or whose first move failed after its cut (no tail then; its working copies may be
        // cut and moved). Once one piece has none, no other piece's is taken.
        let lead_dev = curves_3d
            .get(ii)
            .filter(|_| ended && !tails.is_empty())
            .and_then(|lead| piece_deviation(&parent_3, lead, deviation, lead_moved));
        let devs = lead_dev.and_then(|lead_dev| {
            let tail_devs: Option<Vec<f64>> = tails
                .iter()
                .map(|(tail_3, _, _, moved, ..)| {
                    piece_deviation(&parent_3, tail_3, deviation, *moved)
                })
                .collect();
            // the 3D curves end on the node's point, the UV curves on the surfaces' points
            // beside it: no move of a 3D curve measures that
            let gapped = |d: f64| {
                if split_off > 0.0 {
                    (Ivl::from(d) + Ivl::from(split_off)).hi
                } else {
                    d
                }
            };
            Some((
                gapped(lead_dev),
                tail_devs?.into_iter().map(gapped).collect::<Vec<_>>(),
            ))
        });
        let Some((lead_dev, tail_devs)) = devs else {
            if let (Some(c3), Some(uv1), Some(uv2)) = (
                curves_3d.get_mut(ii),
                uv1_curves.get_mut(ii),
                uv2_curves.get_mut(ii),
            ) {
                *c3 = parent_3;
                *uv1 = parent_uv1;
                *uv2 = parent_uv2;
            }
            continue;
        };
        // (solidcraft#36413) a hook past the tolerance, which the turns above leave, onto the
        // branch as the trace's own stations show it: three branches and more can meet where
        // the patches of a surface join, and `branch_lines` knows two
        let straighten = |pieces: [&mut Curve; 3], start: bool, dev: &mut f64| -> Result<()> {
            let [c3, uv1, uv2] = pieces;
            let traced = [&*c3, &*uv1, &*uv2];
            let Some(([n3, n1, n2], off)) =
                super::node_ends::straighten_hook(k, &tracer, [srf1, srf2], tol_3d, traced, start)?
            else {
                return Ok(());
            };
            if inside(Some(&*uv1), Some(&*uv2))? && !inside(Some(&n1), Some(&n2))? {
                return Ok(());
            }
            (*c3, *uv1, *uv2) = (n3, n1, n2);
            *dev = dev.max(off);
            Ok(())
        };
        if let (Some(c3), Some(uv1), Some(uv2), Some(d)) = (
            curves_3d.get_mut(ii),
            uv1_curves.get_mut(ii),
            uv2_curves.get_mut(ii),
            deviations.get_mut(ii),
        ) {
            *d = lead_dev;
            straighten([c3, uv1, uv2], false, d)?;
        }
        // (the tails are in order from the last: each but that one ends at a node too)
        let mut last = true;
        for ((mut tail_3, mut tail_uv1, mut tail_uv2, ..), mut tail_dev) in
            tails.into_iter().zip(tail_devs)
        {
            for start in [true, false] {
                if start || !last {
                    let pieces = [&mut tail_3, &mut tail_uv1, &mut tail_uv2];
                    straighten(pieces, start, &mut tail_dev)?;
                }
            }
            last = false;
            // the pieces keep the curve's parameters, so a pass goes with the piece it is on
            let ivl = tail_3.natural_interval();
            for pass in near_passes.iter_mut().skip(first_pass) {
                if ivl.min() < pass.t && pass.t < ivl.max() {
                    pass.curve = curves_3d.len();
                }
            }
            curves_3d.push(tail_3);
            uv1_curves.push(tail_uv1);
            uv2_curves.push(tail_uv2);
            curve_types.push(curve_type);
            deviations.push(tail_dev);
        }
    }
    Ok(())
}

/// Not the fork's (#25935): ends each crossing curve that stopped short of a singular point
/// on that point. An intersection curve of two faces ends on a side of a domain, at a
/// singular point (where the surfaces meet with parallel normals and branches of the
/// intersection meet), or closes. A marcher cannot step onto a singular point, so a traced
/// curve that runs into one stops a little before it, inside both domains: a ruling of a loft's
/// wall lying in a plane that also holds the wall's top edge stopped 2e-5 below the point
/// where the two meet, and the boolean found no vertex there (the loop left open). So at each
/// end of a crossing curve that lies inside both domains (off each side by more than the
/// trace's `uv_tol`), the singular point is solved from the end's UV points
/// ([`singular_point`], within the tracer's node reach) and, where one solves at a touching
/// point the intersection reported (within `tol_3d`) and the end is not on it already, the
/// curve's 3D and UV curves are made to end there ([`move_end`]): the curve and the point are
/// two results of one intersection that meet. The intersection's domains reach past the
/// faces', so an end inside them can still be on a face's edge: a curve ending near a
/// singular point that the intersection did not report is left as traced (the offsets of a
/// shell's tangent walls end on their faces' edges 1.2e-5 from where they cross, and moving
/// them there made the shell invalid). A curve that closes has no end. As for a split, the curve's
/// deviation grows by the certified move ([`piece_deviation`]), and the curve is put back as
/// it was when a move fails, its deviation cannot be bounded, or a moved UV curve is not
/// proved inside its domain enlarged by `uv_tol` ([`uv_curve_in_domain`]).
///
/// # Errors
///
/// Those of the curve evaluations and of [`singular_point`] and [`uv_curve_in_domain`].
#[allow(clippy::too_many_arguments)] // the fork's curve arrays, as the split's
pub(crate) fn end_curves_at_singular_points(
    k: &Kernel,
    srf1: &Surface,
    srf2: &Surface,
    tol_3d: f64,
    uv_domains: [Extent2d; 2],
    size: f64,
    curves_3d: &mut [Curve],
    uv1_curves: &mut [Curve],
    uv2_curves: &mut [Curve],
    curve_types: &[TsectCurveType],
    deviations: &mut [f64],
) -> Result<()> {
    let mut tracer = TangentTracer::new([srf1, srf2], uv_domains, tol_3d, size);
    let reach = node_reach(tol_3d, size);
    // the trace's domains, each enlarged by its `uv_tol` (as the split proves its pieces in)
    let enlarged = uv_domains.map(|mut dom| {
        let uv_tol = EFF_ZERO * (1.0 + dom.max_dimension());
        (*dom.expand_absolute(uv_tol), uv_tol)
    });
    // whether a UV point lies inside its domain, off every side by more than `uv_tol`
    let inside = |p: Point3, (dom, uv_tol): (Extent2d, f64)| {
        let (lo, hi) = (dom.min(), dom.max());
        p.x > lo.x + 2.0 * uv_tol
            && p.x < hi.x - 2.0 * uv_tol
            && p.y > lo.y + 2.0 * uv_tol
            && p.y < hi.y - 2.0 * uv_tol
    };
    // the touching points the intersection reported (degenerate curves): a curve end is moved
    // only onto one of these, joining two of the intersection's own results
    let mut touching = Vec::new();
    for (c, kind) in curves_3d.iter().zip(curve_types) {
        if *kind == TsectCurveType::Touching {
            touching.push(c.evaluate_point(k, c.natural_interval().min())?);
        }
    }
    if touching.is_empty() {
        return Ok(());
    }
    for ii in 0..curves_3d.len() {
        let crossing = matches!(
            curve_types.get(ii),
            Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
        );
        let (Some(c3), Some(uv1), Some(uv2)) = (
            curves_3d.get_mut(ii),
            uv1_curves.get_mut(ii),
            uv2_curves.get_mut(ii),
        ) else {
            continue;
        };
        if !crossing
            || !matches!(c3.kind(), CurveKind::BSpline(_))
            || c3.is_degenerate(k, EFF_ZERO, None)?
        {
            continue;
        }
        // a curve that closes has no end: its start and end lie inside the domains together
        // (a small loop round a tangent contact), and neither stopped short
        if c3.is_closed(k, &c3.natural_interval(), tol_3d)? {
            continue;
        }
        for start in [true, false] {
            let ivl = c3.natural_interval();
            let t = if start { ivl.min() } else { ivl.max() };
            let (a, b) = (uv1.evaluate_point(k, t)?, uv2.evaluate_point(k, t)?);
            if !(inside(a, enlarged[0]) && inside(b, enlarged[1])) {
                continue;
            }
            let Some(node) = singular_point(k, &mut tracer, srf1, srf2, uv1, uv2, t, reach)? else {
                continue;
            };
            if node.p == c3.evaluate_point(k, t)?
                || !touching.iter().any(|q| q.distance(node.p) <= tol_3d)
            {
                continue;
            }
            let deviation = deviations
                .get(ii)
                .copied()
                .ok_or_else(|| SolidError::invalid_input(OP, "deviations shorter than curves"))?;
            // the move works on exact copies; the parents go back when it does not hold
            let parent_3 = core::mem::replace(c3, c3.clone_for_evaluation()?);
            let parent_uv1 = core::mem::replace(uv1, uv1.clone_for_evaluation()?);
            let parent_uv2 = core::mem::replace(uv2, uv2.clone_for_evaluation()?);
            let [u1, v1, u2, v2] = node.x;
            let Point3 { x, y, z } = node.p;
            let moved = move_end(c3, start, x, y, Some(z), None);
            let ended = move_end(uv1, start, u1, v1, None, Some(uv_domains[0])).is_some()
                && move_end(uv2, start, u2, v2, None, Some(uv_domains[1])).is_some()
                && uv_curve_in_domain(k, uv1, &enlarged[0].0)?
                && uv_curve_in_domain(k, uv2, &enlarged[1].0)?;
            let grown = moved
                .filter(|_| ended)
                .and_then(|moved| piece_deviation(&parent_3, c3, deviation, moved));
            if let (Some(grown), Some(d)) = (grown, deviations.get_mut(ii)) {
                *d = grown;
            } else {
                *c3 = parent_3;
                *uv1 = parent_uv1;
                *uv2 = parent_uv2;
            }
        }
    }
    Ok(())
}

/// The sine of the normals under which a trace is taken to run through a singular point even where
/// none solves from its points ([`split_curves_at_singular_points`]).
const PARALLEL: f64 = 1.0e-4;

/// The sine of the normals up to which the surfaces between two minima along a trace read as one
/// near contact ([`beside_a_node`]).
const NEAR_CONTACT: f64 = 0.01;

/// Whether the contact a trace passes at `t`, solved only within the tolerance,
/// is where the trace stepped across from one branch to another that runs beside it, and no
/// branch point: one of `nodes`, the exact ones the other traces gave, lies on the trace too, and
/// between the two the sine of the normals (`samples`: the parameters and the sines) never rises
/// past [`NEAR_CONTACT`]. Near a point where branches cross at a small angle they lie closer
/// together than the tolerance can tell apart, for hundreds of times that length.
fn beside_a_node(
    k: &Kernel,
    c3: &Curve,
    nodes: &[TcPt],
    (ts, ss): (&[f64], &[f64]),
    t: f64,
    reach: f64,
    tol: f64,
) -> Result<bool> {
    for node in nodes {
        let Some((at, distance)) = nearest_on(k, c3, node.p, tol)? else {
            continue;
        };
        if distance > reach {
            continue;
        }
        let (lo, hi) = (at.min(t), at.max(t));
        let mut between = ts.iter().zip(ss).filter(|&(&t, _)| lo <= t && t <= hi);
        if between.all(|(_, &s)| s <= NEAR_CONTACT) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The least sine between the two branches through a branch point ([`branches_part`]).
const BRANCHES_PART: f64 = 0.01;

/// The interior points of a curve at which [`drop_repeated_curves`] compares it with another.
const REPEAT_SAMPLES: u32 = 16;

/// Whether two points `distance` apart can be one point of a crossing that two traces hold, where
/// the surfaces cross at the sine `sine` and the points lie `off` from the surfaces, summed over
/// both points and both surfaces: a step across the crossing that moves by `e1` along one unit
/// normal and by `e2` along the other is at most `(e1 + e2) / sine` long. `reach`
/// ([`node_reach`]) caps it where the sine goes to zero. (No quotient, for a zero sine; a NaN is
/// not within.)
fn within_trace(distance: f64, sine: f64, off: f64, reach: f64) -> bool {
    distance <= reach && distance * sine <= off
}

/// How far the point of a trace at `t` lies from the two surfaces at its UV points, summed, each
/// at least the trace's tolerance `tol_3d`. Measured, not read off the trace's deviation: that is
/// the largest the marcher saw at its own points, and a trace of long steps can lie a hundred
/// times that off between them.
fn trace_off(
    k: &Kernel,
    surfaces: [&Surface; 2],
    [c3, uv @ ..]: [&Curve; 3],
    t: f64,
    tol_3d: f64,
) -> Result<f64> {
    let p = c3.evaluate_point(k, t)?;
    let mut off = 0.0;
    for (surface, c) in surfaces.iter().zip(uv) {
        let q = c.evaluate_point(k, t)?;
        let q = surface.evaluate_point(k, Point2::new(q.x, q.y))?;
        off += p.distance(q).max(tol_3d);
    }
    Ok(off)
}

/// The point of `c` nearest `p`, its parameter and distance; `None` where the drop finds none.
fn nearest_on(k: &Kernel, c: &Curve, p: Point3, tol: f64) -> Result<Option<(f64, f64)>> {
    let ivl = c.natural_interval();
    let drop = c.drop_point(k, &ivl, p, None, tol, None, SolverOperation::Minimize);
    Ok(ignored(drop)?
        .filter(|d| d.success)
        .map(|d| (d.parameter, d.distance)))
}

/// Whether the intersection curve `a` (its 3D curve, then its two UV curves) runs along `b`:
/// from each of [`REPEAT_SAMPLES`] points inside it, `b` is no further away than two traces of
/// one crossing can be, at the same place of both surfaces (the two sides of a seam are not one
/// curve), with the surfaces crossing there in the same sense (the two crossings that bound a
/// thin lens are not one curve).
///
/// How far apart that is depends on the angle ([`within_trace`]). The UV images (`|du| |S_u| +
/// |dv| |S_v|`, each traced apart from the 3D curve) get twice that. Two different crossings of
/// one sense have a crossing of the other sense between them, so curves this near each other, end
/// to end and in one sense, are one.
fn runs_along(
    k: &Kernel,
    surfaces: [&Surface; 2],
    tol_3d: f64,
    reach: f64,
    a: [&Curve; 3],
    b: [&Curve; 3],
) -> Result<bool> {
    let ([a3, a_uv @ ..], [b3, b_uv @ ..]) = (a, b);
    let ivl = a3.natural_interval();
    for i in 1..=REPEAT_SAMPLES {
        let t = ivl.evaluate(f64::from(i) / f64::from(REPEAT_SAMPLES + 1));
        let Some((s, distance)) = nearest_on(k, b3, a3.evaluate_point(k, t)?, tol_3d)? else {
            return Ok(false);
        };
        let mut normals = [[Vec3::ZERO; 2]; 2];
        // how far apart the two UV images are, on the surface they are further apart on
        let mut apart = 0.0_f64;
        for (((surface, uv_a), uv_b), [n_a, n_b]) in
            surfaces.iter().zip(a_uv).zip(b_uv).zip(&mut normals)
        {
            let (pa, pb) = (uv_a.evaluate_point(k, t)?, uv_b.evaluate_point(k, s)?);
            let (pa, pb) = (Point2::new(pa.x, pa.y), Point2::new(pb.x, pb.y));
            let ders = surface.evaluate(k, pa, 1, 1, EvaluateFlags::default())?;
            let (Some(su), Some(sv)) = (
                ders.get(1).and_then(|r| r.first()),
                ders.first().and_then(|r| r.get(1)),
            ) else {
                return Ok(false);
            };
            let moved = (pa.x - pb.x).abs() * su.length() + (pa.y - pb.y).abs() * sv.length();
            if !moved.is_finite() {
                return Ok(false);
            }
            apart = apart.max(moved);
            *n_a = surface.evaluate_normal(k, pa, Side::Right, Side::Right)?;
            *n_b = surface.evaluate_normal(k, pb, Side::Right, Side::Right)?;
        }
        let [[a1, b1], [a2, b2]] = normals;
        let (cross_a, cross_b) = (a1.cross(a2), b1.cross(b2));
        let sine = cross_a.length().min(cross_b.length());
        let off = trace_off(k, surfaces, a, t, tol_3d)? + trace_off(k, surfaces, b, s, tol_3d)?;
        let near = |d: f64| within_trace(d, sine, off, reach);
        if !(near(distance) && near(0.5 * apart)) || cross_a.dot(cross_b) <= 0.0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An end tangent within this sine of its end span is smooth ([`end_turn`]): a span's own
/// curvature, not a hook.
const SMOOTH_END: f64 = 1e-3;

/// The sine of the angle by which `c` turns within its first or its last knot span, the larger:
/// between the tangent at the end and the chord of the span; 1 where it turns back or has no
/// tangent there. A trace that turned at a singular point from one branch onto the other holds
/// one tangent there, on neither branch, and its pieces end in a hook ([`leave_along_branch`]
/// straightens only one within the trace's tolerance).
fn end_turn(k: &Kernel, c: &Curve) -> Result<f64> {
    let (knots, _) = c.knots(k, None)?;
    let mut inward = knots.clone();
    inward.reverse();
    let mut worst = 0.0_f64;
    for (ts, last) in [(knots, false), (inward, true)] {
        let mut ts = ts.into_iter();
        let (Some(end), Some(next)) = (ts.next(), ts.next()) else {
            return Ok(1.0);
        };
        let ders = c.evaluate(k, end, 1, last, true)?;
        let (Some(&p), Some(&d)) = (ders.first(), ders.get(1)) else {
            return Ok(1.0);
        };
        let into = if last { -d } else { d };
        let chord = c.evaluate_point(k, next)? - p;
        let (Some((_, into)), Some((_, chord))) = (into.length_and_unit(), chord.length_and_unit())
        else {
            return Ok(1.0);
        };
        if into.dot(chord) <= 0.0 {
            return Ok(1.0);
        }
        worst = worst.max(into.cross(chord).length());
    }
    Ok(worst)
}

/// The furthest the trace `c` lies from its surfaces ([`trace_off`]) at [`REPEAT_SAMPLES`] points
/// inside it.
fn worst_off(k: &Kernel, surfaces: [&Surface; 2], c: [&Curve; 3], tol_3d: f64) -> Result<f64> {
    let ivl = c[0].natural_interval();
    let mut worst = 0.0_f64;
    for i in 1..=REPEAT_SAMPLES {
        let t = ivl.evaluate(f64::from(i) / f64::from(REPEAT_SAMPLES + 1));
        worst = worst.max(trace_off(k, surfaces, c, t, tol_3d)?);
    }
    Ok(worst)
}

/// Not the fork's (tangency-labs/solidcraft#36413): keeps one of the crossing curves that are the
/// same piece of the intersection: one on its surfaces ([`worst_off`]) before one that strays from
/// them, then the one whose ends hook least ([`end_turn`]), of those with smooth ends the one of
/// least deviation (the first of equals).
///
/// Two passes find crossing curves: the marcher, and the tangent tracer's branches through the
/// points where the surfaces touch. A branch that runs on through such a point covers several of the
/// marcher's curves, which stop there, so neither pass sees the other's as its own; split at
/// that point ([`split_curves_at_singular_points`]), its pieces are the curves already found.
/// The offsets of two neighbouring sides of a loft whose crease closes at a middle section meet
/// in one such curve, and each of its pieces came back up to five times: the mate, which joins an
/// end only to the one end that continues it, took every joint for a branching.
///
/// Two curves are one piece when their ends are the same two points (in either order) and each runs
/// along the other (`runs_along`). Two traces of one crossing need not stop at one point: each ends
/// where its own last step met the side of a surface, or short of a point where the surfaces touch,
/// so their ends can be the same within the reach of such a point ([`node_reach`]), and of two that
/// differ by more than `10 tol_3d` the longer is kept. But where the surfaces miss touching by a
/// hair on a side of a domain, `super::node_ends::end_at_nodes` brings the ends beside that point
/// ([`near_node`]) onto it, and needs every trace that stops there: ends apart there are two. Closed
/// and degenerate curves and the other types are left. Returns the places the curves dropped had,
/// rising.
///
/// # Errors
///
/// Those of the curve and surface evaluations.
pub(crate) fn drop_repeated_curves(
    k: &Kernel,
    surfaces: [&Surface; 2],
    tol_3d: f64,
    size: f64,
    uv_domains: [Extent2d; 2],
    curves: &mut TsectCurves,
) -> Result<Vec<usize>> {
    // (the splits' own measure of a point at a curve's end)
    let (joint, reach) = (10.0 * tol_3d, node_reach(tol_3d, size));
    let mut tracer = TangentTracer::new(surfaces, uv_domains, tol_3d, size);
    // whether an end of `a` lies past the end of `b` there
    let runs_past = |a: usize, b: usize, curves: &TsectCurves| -> Result<bool> {
        let (Some(a), Some(b)) = (curves.curves_3d.get(a), curves.curves_3d.get(b)) else {
            return Ok(false);
        };
        let ivl = a.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let end = a.evaluate_point(k, t)?;
            if nearest_on(k, b, end, tol_3d)?.is_some_and(|(_, d)| d > joint) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    // each curve that can repeat another: its place in the arrays and its two ends
    let mut open = Vec::new();
    for (i, (c, kind)) in curves.curves_3d.iter().zip(&curves.curve_types).enumerate() {
        if !matches!(kind, TsectCurveType::Crossing | TsectCurveType::NearTangent)
            || c.is_degenerate(k, EFF_ZERO, None)?
        {
            continue;
        }
        let ivl = c.natural_interval();
        let ends = [
            c.evaluate_point(k, ivl.min())?,
            c.evaluate_point(k, ivl.max())?,
        ];
        if ends[0].distance(ends[1]) > joint {
            open.push((i, ends));
        }
    }
    let family = |i: usize| -> Option<[&Curve; 3]> {
        let [uv1, uv2] = &curves.uv_curves;
        Some([curves.curves_3d.get(i)?, uv1.get(i)?, uv2.get(i)?])
    };
    // whether the curve `i` is a better trace of the piece than `j`
    let better = |i: usize, j: usize| -> Result<bool> {
        let (Some(a), Some(b)) = (family(i), family(j)) else {
            return Ok(false);
        };
        // within ten tolerances of each surface is on them
        let on = 20.0 * tol_3d;
        let off_a = worst_off(k, surfaces, a, tol_3d)?.max(on);
        let off_b = worst_off(k, surfaces, b, tol_3d)?.max(on);
        if off_a != off_b {
            return Ok(off_a < off_b);
        }
        let turn_a = end_turn(k, a[0])?.max(SMOOTH_END);
        let turn_b = end_turn(k, b[0])?.max(SMOOTH_END);
        let deviation = |i: usize| curves.deviations.get(i).copied().unwrap_or(f64::INFINITY);
        if turn_a != turn_b {
            return Ok(turn_a < turn_b);
        }
        // (of two that end a hair apart, the longer: the crossing goes that far)
        let (past_a, past_b) = (runs_past(i, j, curves)?, runs_past(j, i, curves)?);
        if past_a != past_b {
            return Ok(past_a);
        }
        Ok(deviation(i) < deviation(j))
    };
    // whether an end of `c`, one of `ends`, is none of `other` and lies beside a near node
    let mut still_moves =
        |[c, uv1, uv2]: [&Curve; 3], ends: [Point3; 2], other: [Point3; 2]| -> Result<bool> {
            let ivl = c.natural_interval();
            for (t, p) in [ivl.min(), ivl.max()].into_iter().zip(ends) {
                if other.iter().any(|&q| p.distance(q) <= joint) {
                    continue;
                }
                let within = (tol_3d, reach);
                let node = near_node(k, &mut tracer, surfaces, uv_domains, [uv1, uv2], t, within);
                if ignored(node)?.flatten().is_some() {
                    return Ok(true);
                }
            }
            Ok(false)
        };
    let mut kept: Vec<(usize, [Point3; 2])> = Vec::new();
    let mut repeated = Vec::new();
    for (i, ends) in open {
        let mut same = None;
        for (at, &(j, other)) in kept.iter().enumerate() {
            let meet = |p: Point3, q: Point3| p.distance(q) <= reach;
            let along = meet(ends[0], other[0]) && meet(ends[1], other[1]);
            let against = meet(ends[0], other[1]) && meet(ends[1], other[0]);
            if !(along || against) {
                continue;
            }
            let (Some(a), Some(b)) = (family(i), family(j)) else {
                continue;
            };
            if runs_along(k, surfaces, tol_3d, reach, a, b)?
                && runs_along(k, surfaces, tol_3d, reach, b, a)?
                && !still_moves(a, ends, other)?
                && !still_moves(b, other, ends)?
            {
                same = Some((at, j));
                break;
            }
        }
        match same {
            Some((at, j)) if better(i, j)? => {
                repeated.push(j);
                if let Some(slot) = kept.get_mut(at) {
                    *slot = (i, ends);
                }
            }
            Some(_) => repeated.push(i),
            None => kept.push((i, ends)),
        }
    }
    repeated.sort_unstable();
    for &i in repeated.iter().rev() {
        remove_curve(curves, i);
    }
    Ok(repeated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ContactReadings;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as Nurb;
    use crate::nurbs::math::{CPoint, NOW, NOZ};

    /// A cubic with one interior knot, at 1; rational (one weight 2) when asked.
    fn parent(rational: bool) -> Curve {
        let w = if rational { 1.0 } else { NOW };
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, w),
            CPoint::new(1.0, 2.0, 0.5, w),
            if rational {
                // homogeneous: (3, 3, -1) at weight 2
                CPoint::new(6.0, 6.0, -2.0, 2.0)
            } else {
                CPoint::new(3.0, 3.0, -1.0, w)
            },
            CPoint::new(4.0, 1.0, 2.0, w),
            CPoint::new(6.0, 0.0, 1.0, w),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        Curve::from(BSplineCurve::from_gw_nurb(3, &Nurb::new(pw, 3, u).unwrap()))
    }

    fn knots_of(c: &Curve) -> Vec<f64> {
        let CurveKind::BSpline(b) = c.kind() else {
            panic!("not a B-spline")
        };
        b.nurb.as_ref().unwrap().knots().to_vec()
    }

    /// The largest distance, at 2001 parameters of the piece, between it and its parent.
    fn sampled(k: &Kernel, whole: &Curve, piece: &Curve) -> f64 {
        let u = knots_of(piece);
        let (a, b) = (u[0], u[u.len() - 1]);
        (0..=2000)
            .map(|j| {
                let t = a + (b - a) * f64::from(j) / 2000.0;
                let p = whole.evaluate_point(k, t).unwrap();
                p.distance(piece.evaluate_point(k, t).unwrap())
            })
            .fold(0.0_f64, f64::max)
    }

    /// The cubic `u = t`, `v = v(t)` over `[0, 1]`, `v` by its Bernstein coefficients.
    fn uv_cubic(v: [f64; 4]) -> Curve {
        let pw = v
            .iter()
            .enumerate()
            .map(|(i, v)| CPoint::new(i as f64 / 3.0, *v, 0.0, NOW))
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Curve::from(BSplineCurve::from_gw_nurb(3, &Nurb::new(pw, 3, u).unwrap()))
    }

    /// On a flat face, `v = t (t - 1/2) (t - 1)` is on the side `v = 0` at both its knots and
    /// halfway between them, and 0.047 off it at `t = 1/4`: it does not run along that side. A
    /// curve that stays within the tolerance of the side does, on either side of it; one that
    /// ends three tolerances away does not.
    #[test]
    fn a_curve_runs_along_a_side_only_over_its_whole_length() {
        let k = Kernel::default();
        let tol = 1e-6;
        let square = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let face = Surface::from(crate::surface::plane::Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            crate::geom::vector2d::Vec2::new(1.0, 1.0),
            &square,
        ));
        let along = |v: [f64; 4]| runs_along_a_side(&k, &face, &uv_cubic(v), &square, tol).unwrap();
        // t^3 - 3/2 t^2 + t/2 in Bernstein form
        let weaving = [0.0, 1.0 / 6.0, -1.0 / 6.0, 0.0];
        let c = uv_cubic(weaving);
        for t in [0.0, 0.5, 1.0] {
            assert!(c.evaluate_point(&k, t).unwrap().y.abs() < 1e-15);
        }
        assert!((c.evaluate_point(&k, 0.25).unwrap().y - 0.046_875).abs() < 1e-15);
        assert!(!along(weaving));
        assert!(along([0.0; 4]));
        assert!(along([-1e-7, 2e-7, -2e-7, 1e-7]));
        assert!(!along([0.0, 0.0, 0.0, 3.0 * tol]));
        // beside the opposite side
        assert!(along([1.0, 1.0 + 1e-7, 1.0, 1.0]));
        assert!(!along([0.5; 4]));
    }

    /// Pieces cut away from a knot are the parent's restriction to rounding and keep its
    /// deviation bit for bit; a piece whose end span (shorter than the zone tolerance)
    /// the split's `Trim` removes is reshaped, and its deviation grows by at least the
    /// move.
    #[test]
    fn a_split_piece_s_deviation_covers_its_move_from_the_parent() {
        let k = Kernel::default();
        let dev = 0.25;
        let mut lead = parent(false);
        let tail = lead.create_by_split_curve(&k, 1.7).unwrap();
        let whole = parent(false);
        assert_eq!(piece_deviation(&whole, &lead, dev, 0.0), Some(dev));
        assert_eq!(piece_deviation(&whole, &tail, dev, 0.0), Some(dev));

        let mut lead = parent(false);
        let tail = lead.create_by_split_curve(&k, 1.0 - 1e-7).unwrap();
        // the cleanup ran: the tail lost the knot at 1
        assert!(!knots_of(&tail).contains(&1.0), "{:?}", knots_of(&tail));
        let moved = sampled(&k, &whole, &tail);
        assert!(moved > 0.0, "the tail did not move");
        let got = piece_deviation(&whole, &tail, dev, 0.0).unwrap();
        assert!(
            got >= dev + moved && got <= dev + 1e-4,
            "{got} vs {dev} + {moved}"
        );
    }

    /// A rational piece is not bounded: it keeps the parent's deviation when it holds every
    /// parent knot inside its interval, and has none (its curve stays unsplit) when the
    /// split's cleanup could have dropped one (it does not run on this rational tail, so the
    /// dropped-knot piece is built directly).
    #[test]
    fn a_rational_piece_is_kept_only_as_the_parent_s_restriction() {
        let k = Kernel::default();
        let whole = parent(true);
        let mut lead = parent(true);
        let tail = lead.create_by_split_curve(&k, 1.7).unwrap();
        assert_eq!(piece_deviation(&whole, &lead, 0.25, 0.0), Some(0.25));
        assert_eq!(piece_deviation(&whole, &tail, 0.25, 0.0), Some(0.25));
        // a rational piece over [1 - 1e-7, 2.5] without the parent's knot at 1, as a
        // cleanup would leave it
        let a = 1.0 - 1e-7;
        let pw = vec![
            CPoint::new(2.0, 2.0, 0.0, 1.0),
            CPoint::new(6.0, 6.0, -2.0, 2.0),
            CPoint::new(4.0, 1.0, 2.0, 1.0),
            CPoint::new(6.0, 0.0, 1.0, 1.0),
        ];
        let u = vec![a, a, a, a, 2.5, 2.5, 2.5, 2.5];
        let cleaned = Curve::from(BSplineCurve::from_gw_nurb(3, &Nurb::new(pw, 3, u).unwrap()));
        assert_eq!(piece_deviation(&whole, &cleaned, 0.25, 0.0), None);
    }

    /// A non-rational bilinear patch over `[0, 1]^2`: `x = u`, `y = v`, `z` from the rows
    /// `zs` (degree `zs.len() - 1` in `u`).
    fn patch(zs: &[f64]) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        let p = zs.len() - 1;
        let net = zs
            .iter()
            .enumerate()
            .map(|(i, &z)| {
                let x = i as f64 / p as f64;
                vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 1.0, z, NOW)]
            })
            .collect();
        let mut u = vec![0.0; p + 1];
        u.extend(vec![1.0; p + 1]);
        let net = Patch::new(net, p, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&net))
    }

    /// The straight UV curve from `a` to `b` over `[0, 2.5]`.
    fn uv_line(a: (f64, f64), b: (f64, f64)) -> Curve {
        let pw = [
            CPoint::new(a.0, a.1, NOZ, NOW),
            CPoint::new(b.0, b.1, NOZ, NOW),
        ];
        Curve::from(BSplineCurve::from_data(2, 1, 3, 1, &pw, &[0.0, 0.0, 2.5, 2.5]).unwrap())
    }

    /// A refused split puts the parents back exactly. The plane z = 0 and the trough
    /// `z = (2u - 1)^2` have parallel normals at u = 1/2, which the second UV curve
    /// reaches at t = 1.25, so the crossing is split there. Its 3D curve is rational
    /// (unit weights) and its first span [0, 1] collapses to a pole at the start, so the
    /// split's `Trim` cleans that span off the lead piece and drops the parent's knot
    /// at 1. A rational piece cannot be bounded (`piece_deviation` is `None`) and the curve
    /// is left unsplit: the three parents must come back with their knots, control
    /// points, owner and recorded edge tolerance. A `Clone` (the copy constructor) drops
    /// the owner and the tolerance and merges the first UV curve's knots 1e-14 apart,
    /// so this fails if the parents are kept as `Clone`s. The same curve non-rational is
    /// bounded, and its split at 1.25 stands.
    #[test]
    fn a_refused_singular_split_restores_the_parents_exactly() {
        let k = Kernel::default();
        let plane = patch(&[0.0, 0.0]);
        let trough = patch(&[1.0, -1.0, 1.0]);
        // P0..P3 lie within 1e-7: the span [0, 1] collapses to a pole at the start
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(1e-8, 2e-8, 0.5e-8, 1.0),
            CPoint::new(3e-8, 3e-8, -1e-8, 1.0),
            CPoint::new(4e-8, 1e-8, 2e-8, 1.0),
            CPoint::new(6.0, 0.0, 1.0, 1.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let mut c3 = Curve::from(BSplineCurve::from_gw_nurb(3, &Nurb::new(pw, 3, u).unwrap()));
        let edge = crate::geom::object::ObjectRef {
            type_code: 16016, // SM_TYPE of an edge
            key: crate::geom::attribute::ObjectKey(7),
        };
        let _ = c3.set_owner(Some(edge), None);
        c3.set_owner_zone_tol_3d(Some(3e-6));
        // a knot pair 1e-14 apart, which the copy constructor (`Clone`) would merge
        let mut b = BSplineCurve::from_data(
            2,
            3,
            5,
            1,
            &[0.0, 1.0, 1.0 + 1e-14, 2.5].map(|t| {
                let x = 0.2 + 0.6 * t / 2.5;
                CPoint::new(x, x, NOZ, NOW)
            }),
            &[0.0, 0.0, 1.0, 1.0, 2.5, 2.5],
        )
        .unwrap();
        b.get_or_create_gw_nurb()
            .unwrap()
            .knots_mut()
            .copy_from_slice(&[0.0, 0.0, 1.0, 1.0 + 1e-14, 2.5, 2.5]);
        let mut uv1 = Curve::from(b);
        let _ = uv1.set_owner(Some(edge), None);
        assert_ne!(knots_of(&uv1.clone()), knots_of(&uv1));
        let uv2 = uv_line((0.0, 0.5), (1.0, 0.5));

        let mut curves_3d = vec![c3.clone_for_evaluation().unwrap()];
        let mut uv1_curves = vec![uv1.clone_for_evaluation().unwrap()];
        let mut uv2_curves = vec![uv2.clone_for_evaluation().unwrap()];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![0.25];
        split_curves_at_singular_points(
            &k,
            &plane,
            &trough,
            1e-12,
            [Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0); 2],
            1.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();

        // the split at 1.25 makes a lead piece without the knot at 1, which is refused
        let mut lead = c3.clone_for_evaluation().unwrap();
        let tail = lead.create_by_split_curve(&k, 1.25).unwrap();
        assert!(!knots_of(&lead).contains(&1.0), "{:?}", knots_of(&lead));
        assert_eq!(piece_deviation(&c3, &lead, 0.25, 0.0), None);
        assert_eq!(piece_deviation(&c3, &tail, 0.25, 0.0), Some(0.25));

        assert_eq!(
            (curves_3d.len(), uv1_curves.len(), uv2_curves.len()),
            (1, 1, 1)
        );
        assert_eq!(
            (curve_types, deviations),
            (vec![TsectCurveType::Crossing], vec![0.25])
        );
        for (got, want) in [
            (&curves_3d[0], &c3),
            (&uv1_curves[0], &uv1),
            (&uv2_curves[0], &uv2),
        ] {
            let (CurveKind::BSpline(g), CurveKind::BSpline(w)) = (got.kind(), want.kind()) else {
                panic!("not a B-spline")
            };
            let (g, w) = (g.nurb.as_ref().unwrap(), w.nurb.as_ref().unwrap());
            assert_eq!(g.knots(), w.knots());
            assert_eq!(g.cpts(), w.cpts());
            assert_eq!(got.owner(), want.owner());
            assert_eq!(got.owner_zone_tol_3d(), want.owner_zone_tol_3d());
        }
        assert_eq!(curves_3d[0].owner(), Some(edge));
        assert_eq!(curves_3d[0].owner_zone_tol_3d(), Some(3e-6));
        assert_eq!(knots_of(&uv1_curves[0])[3], 1.0 + 1e-14);

        // the same curve, non-rational: its pieces are bounded and the split stands
        let CurveKind::BSpline(b) = c3.kind() else {
            panic!("not a B-spline")
        };
        let pw = b.nurb.as_ref().unwrap().cpts().iter();
        let pw = pw.map(|c| CPoint::new(c.x, c.y, c.z, NOW)).collect();
        let u = knots_of(&c3);
        let polynomial = Curve::from(BSplineCurve::from_gw_nurb(3, &Nurb::new(pw, 3, u).unwrap()));
        let mut curves_3d = vec![polynomial];
        let mut uv1_curves = vec![uv1.clone_for_evaluation().unwrap()];
        let mut uv2_curves = vec![uv2];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![0.25];
        split_curves_at_singular_points(
            &k,
            &plane,
            &trough,
            1e-12,
            [Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0); 2],
            1.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(curves_3d.len(), 2);
        let (lead, tail) = (knots_of(&curves_3d[0]), knots_of(&curves_3d[1]));
        assert!((lead[lead.len() - 1] - 1.25).abs() < 1e-6, "{lead:?}");
        assert!((tail[0] - 1.25).abs() < 1e-6, "{tail:?}");
    }

    /// The two saddles of [`split_beside_a_branch_point`], whose lines of intersection cross at
    /// the origin (a branch point), and a traced line of theirs: the one at 15 degrees, moved
    /// `side` aside, as a cubic on `knots` with r = 1 - t along it, with its UV curves on both
    /// (parameter for parameter). The 3D curve and the first UV curve are rational with the
    /// weights `weight_3d` and `weight_uv1` on every control point, or not ([`NOW`]).
    /// Returns the strip, the turned strip, the 3D curve, its UV curves and the strip's domain
    /// (both strips have it).
    fn beside_a_branch_point(
        k: &Kernel,
        weight_3d: f64,
        weight_uv1: f64,
        side: f64,
        knots: &[f64],
    ) -> (Surface, Surface, Curve, Curve, Curve, Extent2d) {
        use crate::math::det;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let turn = (-60.0_f64).to_radians();
        let (s, c) = det::sin_cos(turn);
        let saddle = |s: f64, c: f64| {
            let p = |x: f64, y: f64, z: f64| Vec3::new(c * x - s * y, s * x + c * y, z);
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    p(-50.0, -1.0, -0.5),
                    p(50.0, -1.0, 0.5),
                    p(-50.0, 1.0, 0.5),
                    p(50.0, 1.0, -0.5),
                )
                .unwrap(),
            )
        };
        let (strip, turned) = (saddle(0.0, 1.0), saddle(s, c));
        // the line at 15 degrees through the origin, moved `side` aside, r = 1 - t
        let d = 15.0_f64.to_radians();
        let at = |r: f64| {
            Vec3::new(
                r * det::cos(d) - side * det::sin(d),
                r * det::sin(d) + side * det::cos(d),
                0.0,
            )
        };
        // the parameters of a point of the strip's patch, and of the turned one's
        let uv = |p: Vec3| ((p.x + 50.0) / 100.0, (p.y + 1.0) / 2.0);
        let unturned = |p: Vec3| Vec3::new(c * p.x + s * p.y, -s * p.x + c * p.y, p.z);
        // a cubic on `knots` (r = 1 - t) on the strip's saddle: x and y are affine in t and
        // z = -xy/100 quadratic, so each control point is the polar form at its three knots
        // (the Greville abscissa for x and y)
        let (p0, p1) = (at(1.0), at(0.0));
        let (x1, y1) = (p1.x - p0.x, p1.y - p0.y);
        let net = |f: &dyn Fn(Vec3) -> CPoint| {
            let pw = knots
                .windows(3)
                .skip(1)
                .take(knots.len() - 4)
                .map(|w| {
                    let mean = (w[0] + w[1] + w[2]) / 3.0;
                    let pairs = (w[0] * w[1] + w[0] * w[2] + w[1] * w[2]) / 3.0;
                    let (x, y) = (p0.x + x1 * mean, p0.y + y1 * mean);
                    let z =
                        -(p0.x * p0.y + (p0.x * y1 + x1 * p0.y) * mean + x1 * y1 * pairs) / 100.0;
                    f(Vec3::new(x, y, z))
                })
                .collect();
            Curve::from(BSplineCurve::from_gw_nurb(
                3,
                &Nurb::new(pw, 3, knots.to_vec()).unwrap(),
            ))
        };
        // homogeneous control points of weight `w` (none for `NOW`)
        let weighted = |w: f64, x: f64, y: f64, z: f64| {
            if w == NOW {
                CPoint::new(x, y, z, NOW)
            } else {
                let z = if z == NOZ { NOZ } else { w * z };
                CPoint::new(w * x, w * y, z, w)
            }
        };
        let c3 = net(&|p| weighted(weight_3d, p.x, p.y, p.z));
        let uv1 = net(&|p| {
            let (u, v) = uv(p);
            weighted(weight_uv1, u, v, NOZ)
        });
        let uv2 = net(&|p| {
            let (u, v) = uv(unturned(p));
            CPoint::new(u, v, NOZ, NOW)
        });
        // the UV curves are the 3D curve's, parameter for parameter
        let last = *knots.last().unwrap();
        for t in [0.15 * last, 0.5 * last, 0.85 * last] {
            let p = c3.evaluate_point(k, t).unwrap();
            for (srf, uvc) in [(&strip, &uv1), (&turned, &uv2)] {
                let q = uvc.evaluate_point(k, t).unwrap();
                let on = srf.evaluate_point(k, Point2::new(q.x, q.y)).unwrap();
                // on the strip exactly, within 3e-7 of the turned saddle (the line is aside)
                assert!(on.distance(p) < 1e-6, "{on:?} {p:?}");
            }
        }
        let dom = strip.natural_uv_domain_with_nurb(k).unwrap();
        (strip, turned, c3, uv1, uv2, dom)
    }

    /// #19957: a crossing curve that passes a branch point a little off it, as a traced
    /// approximation may, is split at the point, and both pieces end there. The surfaces are
    /// the end faces of a 2 mm thickened ruled loft between a 100 mm line along x and one along
    /// y 100 mm above it and of its copy turned -60 degrees about z, as bilinear patches (exact
    /// saddles): z = -xy/100 over |x| <= 50, |y| <= 1, and the same turned. Both pass the origin
    /// with the normal z and cross along two lines through it, at 15 and 105 degrees; within
    /// about 0.02 of the origin they are within the tolerance 5e-6 of each other, so a traced
    /// line may pass the origin anywhere in that disc. The curve is the line at 15 degrees
    /// moved 1.2e-5 aside, as the marcher traced it in the strips' join. Split where the sine
    /// of the normals is least along it, its pieces ended at the foot of the origin, 1.2e-5
    /// away, and the other line's pieces elsewhere: no vertex held both and the join was
    /// refused with the loop left open. Each end moves by its blend along its piece, so the
    /// far ends stay. The 3D curve and the first UV curve are rational with the weights
    /// `weight_3d` and `weight_uv1` on every control point (the same curves), or not
    /// ([`NOW`]). Returns the pieces' deviations (the curve's was 1e-6).
    fn split_beside_a_branch_point(weight_3d: f64, weight_uv1: f64) -> Vec<f64> {
        let k = Kernel::default();
        let knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
        let (strip, turned, c3, uv1, uv2, dom) =
            beside_a_branch_point(&k, weight_3d, weight_uv1, 1.2e-5, &knots);
        let uv = |p: Vec3| ((p.x + 50.0) / 100.0, (p.y + 1.0) / 2.0);
        let (start, end) = (
            c3.evaluate_point(&k, 0.0).unwrap(),
            c3.evaluate_point(&k, 2.0).unwrap(),
        );
        let mut curves_3d = vec![c3];
        let mut uv1_curves = vec![uv1];
        let mut uv2_curves = vec![uv2];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![1e-6];
        split_curves_at_singular_points(
            &k,
            &strip,
            &turned,
            5e-6,
            [dom; 2],
            100.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(curves_3d.len(), 2, "{curve_types:?}");
        let ends = |c: &Curve| {
            let ivl = c.natural_interval();
            [
                c.evaluate_point(&k, ivl.min()).unwrap(),
                c.evaluate_point(&k, ivl.max()).unwrap(),
            ]
        };
        let ([a0, a1], [b0, b1]) = (ends(&curves_3d[0]), ends(&curves_3d[1]));
        // both pieces end at the branch point, the origin; the far ends stay
        assert!(a1.length() < 1e-9 && b0.length() < 1e-9, "{a1:?} {b0:?}");
        assert!(
            a0.distance(start) < 1e-12 && b1.distance(end) < 1e-12,
            "{a0:?} {b1:?}"
        );
        // and so do the UV curves, at the origin's parameters
        for (uvs, (u, v)) in [(&uv1_curves, uv(Vec3::ZERO)), (&uv2_curves, uv(Vec3::ZERO))] {
            let (l, t) = (ends(&uvs[0])[1], ends(&uvs[1])[0]);
            for q in [l, t] {
                assert!((q.x - u).abs() < 1e-9 && (q.y - v).abs() < 1e-9, "{q:?}");
            }
        }
        deviations
    }

    /// The branch point split of `split_beside_a_branch_point` on non-rational curves: each
    /// piece's deviation covers its move, 1.2e-5.
    #[test]
    fn a_crossing_curve_is_split_at_the_branch_point_it_passes() {
        let deviations = split_beside_a_branch_point(NOW, NOW);
        assert!(
            deviations.iter().all(|&d| d >= 1e-6 + 1.2e-5 * 0.99),
            "{deviations:?}"
        );
    }

    /// The same split on a rational 3D curve (weight 2) and first UV curve (weight 3), the
    /// same curves: each homogeneous control point moves by its weight times its share of
    /// the move, so the pieces end at the branch point as well, and each piece's deviation,
    /// which keeps the parent's without a certificate (a rational piece is not bounded
    /// against it), grows by the largest move of a control point, the end's 1.2e-5, and by
    /// no more.
    #[test]
    fn a_rational_crossing_curve_is_split_at_the_branch_point_it_passes() {
        let deviations = split_beside_a_branch_point(2.0, 3.0);
        let (low, high) = (1e-6 + 1.2e-5 * 0.99, 1e-6 + 1.2e-5 * 1.01);
        assert!(
            deviations.iter().all(|d| (low..=high).contains(d)),
            "{deviations:?}"
        );
    }

    /// #25935: a crossing curve that the marcher stopped short of a branch point the
    /// intersection reported as a touching point is made to end on it. The line at 15 degrees of
    /// [`beside_a_branch_point`] (on the line, not aside), from r = 1 to r = 2e-5, ends inside
    /// both strips' domains, 2e-5 from the origin where the two lines of intersection cross and
    /// where the intersection reported a touching point: its end moves onto the origin, in 3D
    /// and in both UV curves, its far end stays, and its deviation grows by the move. The same
    /// line to r = 0.5 ends far from any singular point (the origin is beyond the tracer's node
    /// reach) and keeps its end and its deviation.
    #[test]
    fn a_crossing_curve_stopped_short_of_a_branch_point_ends_on_it() {
        let k = Kernel::default();
        let stop = 1.0 - 2e-5;
        let short = [0.0, 0.0, 0.0, 0.0, 0.5 * stop, stop, stop, stop, stop];
        let half = [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.5, 0.5];
        let (strip, turned, c3, uv1, uv2, dom) = beside_a_branch_point(&k, NOW, NOW, 0.0, &short);
        let (_, _, far_3, far_uv1, far_uv2, _) = beside_a_branch_point(&k, NOW, NOW, 0.0, &half);
        let ends = |c: &Curve| {
            let ivl = c.natural_interval();
            [
                c.evaluate_point(&k, ivl.min()).unwrap(),
                c.evaluate_point(&k, ivl.max()).unwrap(),
            ]
        };
        let ([start, _], far_ends) = (ends(&c3), ends(&far_3));
        // the touching point at the origin, (0.5, 0.5) on both strips, as the intersection
        // reports it
        let point = |dim, p| Curve::from(BSplineCurve::create_degenerate_curve(dim, p).unwrap());
        let middle = Point3::new(0.5, 0.5, 0.0);
        let mut curves_3d = vec![c3, far_3, point(3, Point3::new(0.0, 0.0, 0.0))];
        let mut uv1_curves = vec![uv1, far_uv1, point(2, middle)];
        let mut uv2_curves = vec![uv2, far_uv2, point(2, middle)];
        let mut deviations = vec![1e-6, 1e-6, 0.0];
        end_curves_at_singular_points(
            &k,
            &strip,
            &turned,
            5e-6,
            [dom; 2],
            100.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &[
                TsectCurveType::Crossing,
                TsectCurveType::Crossing,
                TsectCurveType::Touching,
            ],
            &mut deviations,
        )
        .unwrap();
        let [a0, a1] = ends(&curves_3d[0]);
        assert!(a1.length() < 1e-9, "{a1:?}");
        assert!(a0.distance(start) < 1e-12, "{a0:?}");
        // the origin is (0.5, 0.5) on both strips
        for uvs in [&uv1_curves, &uv2_curves] {
            let q = ends(&uvs[0])[1];
            assert!(
                (q.x - 0.5).abs() < 1e-9 && (q.y - 0.5).abs() < 1e-9,
                "{q:?}"
            );
        }
        assert!(deviations[0] >= 1e-6 + 2e-5 * 0.99, "{deviations:?}");
        let [b0, b1] = ends(&curves_3d[1]);
        assert!(
            b0.distance(far_ends[0]) == 0.0 && b1.distance(far_ends[1]) == 0.0,
            "{b0:?} {b1:?}"
        );
        assert_eq!(deviations[1], 1e-6);
    }

    /// A B-spline of dimension `dim` (2: a UV curve) and degree `p` through the
    /// non-rational control points `pts` (weights `ws` when given).
    fn spline(dim: u64, p: usize, pts: &[(f64, f64, f64)], ws: &[f64], u: Vec<f64>) -> Curve {
        let pw = pts
            .iter()
            .enumerate()
            .map(|(i, &(x, y, z))| {
                let w = ws.get(i).copied().unwrap_or(NOW);
                let z = if dim == 2 { NOZ } else { z };
                if w == NOW {
                    CPoint::new(x, y, z, NOW)
                } else {
                    let wz = if z == NOZ { NOZ } else { w * z };
                    CPoint::new(w * x, w * y, wz, w)
                }
            })
            .collect();
        Curve::from(BSplineCurve::from_gw_nurb(
            dim,
            &Nurb::new(pw, p, u).unwrap(),
        ))
    }

    /// The largest v of the UV curve `uv` at 2001 parameters over `[0, 1]`.
    fn top(k: &Kernel, uv: &Curve) -> f64 {
        (0..=2000)
            .map(|j| uv.evaluate_point(k, f64::from(j) / 2000.0).unwrap().y)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The largest v among the control points of the UV curve `uv` (non-rational).
    fn top_control_point(uv: &Curve) -> f64 {
        let CurveKind::BSpline(b) = uv.kind() else {
            panic!("not a B-spline")
        };
        b.nurb
            .as_ref()
            .unwrap()
            .cpts()
            .iter()
            .map(|c| c.y)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// A moved UV curve whose control points are in its domain stays in it. The parabola with
    /// the control points `(0,
    /// 0.999)`, `(0.5, 1)` and `(1, 1)` lies in `[0, 1] x [-1, 1]`, and its start moved
    /// onto `(0, 1)`, a point of the domain, by the blend alone would move its middle control
    /// point by 0.0005 in v: the curve would be `v = 1 + 0.001 t (1 - t)`, out of the domain
    /// between its ends. The middle control point stops at the side instead, and the curve
    /// stays in the domain.
    #[test]
    fn a_moved_uv_curve_stays_in_its_domain() {
        let k = Kernel::default();
        let pts = [(0.0, 0.999, 0.0), (0.5, 1.0, 0.0), (1.0, 1.0, 0.0)];
        let quad = || spline(2, 2, &pts, &[], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let (mut uv, mut free) = (quad(), quad());
        // the blend alone leaves the domain
        move_end(&mut free, true, 0.0, 1.0, None, None).unwrap();
        assert!(top(&k, &free) > 1.0 + 2e-4, "{}", top(&k, &free));
        // held, it does not
        move_end(&mut uv, true, 0.0, 1.0, None, Some(dom)).unwrap();
        assert_eq!(top_control_point(&uv), 1.0);
        // (to the evaluation's rounding)
        assert!(top(&k, &uv) <= 1.0 + 4.0 * f64::EPSILON, "{}", top(&k, &uv));
        let start = uv.evaluate_point(&k, 0.0).unwrap();
        assert_eq!((start.x, start.y), (0.0, 1.0));
    }

    /// The hold on a rational UV curve: the parabola of
    /// `a_moved_uv_curve_stays_in_its_domain` with the weights 1, 2, 1. Its start moved onto
    /// `(0, 1)` by the blend alone takes the middle control point to 1.0005 in v (its
    /// homogeneous point moves by its weight times the share) and the curve to 1 + 1/3000 at
    /// `t = 1/2`; held, the control point stops at 1 and the curve stays in the domain.
    #[test]
    fn a_moved_rational_uv_curve_stays_in_its_domain() {
        let k = Kernel::default();
        let pts = [(0.0, 0.999, 0.0), (0.5, 1.0, 0.0), (1.0, 1.0, 0.0)];
        let ws = [1.0, 2.0, 1.0];
        let quad = || spline(2, 2, &pts, &ws, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        // the largest v of a control point, each by its weight
        let top_point = |uv: &Curve| {
            let CurveKind::BSpline(b) = uv.kind() else {
                panic!("not a B-spline")
            };
            let cpts = b.nurb.as_ref().unwrap().cpts();
            assert!(cpts.iter().all(|c| c.w != NOW), "not rational");
            cpts.iter()
                .map(|c| c.y / c.w)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let (mut uv, mut free) = (quad(), quad());
        // the blend alone leaves the domain
        move_end(&mut free, true, 0.0, 1.0, None, None).unwrap();
        assert!(
            (top_point(&free) - 1.0005).abs() < 1e-12,
            "{}",
            top_point(&free)
        );
        assert!(top(&k, &free) > 1.0 + 3e-4, "{}", top(&k, &free));
        // held, it does not
        move_end(&mut uv, true, 0.0, 1.0, None, Some(dom)).unwrap();
        assert_eq!(top_point(&uv), 1.0);
        // (to the evaluation's rounding)
        assert!(top(&k, &uv) <= 1.0 + 4.0 * f64::EPSILON, "{}", top(&k, &uv));
        let start = uv.evaluate_point(&k, 0.0).unwrap();
        assert_eq!((start.x, start.y), (0.0, 1.0));
    }

    /// A UV control point already out of its domain is moved no further out, and in as the
    /// blend takes it. The parabola with the control points `(0, 0.5)`, `(0.5, 1.2)` and `(1,
    /// 0.5)` is at most 0.85 in v, inside `[0, 1] x [-1, 1]`, with its middle control point
    /// outside. Its start moved onto `(0, 0.6)` would take that point to 1.25: it stays at 1.2,
    /// and the curve at most 0.9. Moved onto `(0, 0.4)`, the point goes to 1.15 and the curve
    /// to at most 0.802. Only the control points are held: moved onto `(0, 1)` instead, the
    /// middle one stays at 1.2 while the start rises to 1, and the curve reaches about 1.044,
    /// out of the domain; such a piece is not proved in its domain
    /// (`a_uv_curve_out_of_its_domain_is_not_proved_in_it`) and its curve is put back.
    #[test]
    fn a_moved_uv_control_point_outside_its_domain_goes_no_further_out() {
        let k = Kernel::default();
        let pts = [(0.0, 0.5, 0.0), (0.5, 1.2, 0.0), (1.0, 0.5, 0.0)];
        let quad = || spline(2, 2, &pts, &[], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let (mut out, mut back) = (quad(), quad());
        move_end(&mut out, true, 0.0, 0.6, None, Some(dom)).unwrap();
        assert_eq!(top_control_point(&out), 1.2);
        assert!(top(&k, &out) <= 0.9 + 1e-12, "{}", top(&k, &out));
        move_end(&mut back, true, 0.0, 0.4, None, Some(dom)).unwrap();
        assert!((top_control_point(&back) - 1.15).abs() < 1e-12);
        assert!(top(&k, &back) < 0.81, "{}", top(&k, &back));
    }

    /// A UV curve in its domain is proved in it by its refined control points
    /// ([`uv_curve_in_domain`]), also where a control point stands outside. The parabola of
    /// `a_moved_uv_control_point_outside_its_domain_goes_no_further_out`, `(0, 0.5)`,
    /// `(0.5, 1.2)`, `(1, 0.5)`, is at most 0.85 in v, inside `[0, 1] x [-1, 1]`; with the
    /// weights 1, 2, 1 at most `1.45 / 1.5`, about 0.967. The parabola held on the side
    /// `v = 1` (control points `(0, 1)`, `(0.5, 1)`, `(1, 1)`) runs along it: exactly on it,
    /// and proved. The quadratic with the knots 0, 0, 0, 1.25, 2.5, 2.5, 2.5 and the u
    /// coordinates 1, 0.495, 0.5052, 1 is at least `0.50005` in u (its first piece is the
    /// parabola 1, 0.495, 0.5001), inside `[0.5, 1]` with its second control point outside:
    /// proved through the knot insertion. A negative weight proves nothing.
    #[test]
    fn a_uv_curve_is_proved_in_its_domain_by_its_refined_control_points() {
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let pts = [(0.0, 0.5, 0.0), (0.5, 1.2, 0.0), (1.0, 0.5, 0.0)];
        let knots = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        assert!(uv_curve_in_domain(&k, &spline(2, 2, &pts, &[], knots()), &dom).unwrap());
        let rational = spline(2, 2, &pts, &[1.0, 2.0, 1.0], knots());
        assert!(uv_curve_in_domain(&k, &rational, &dom).unwrap());
        let side = [(0.0, 1.0, 0.0), (0.5, 1.0, 0.0), (1.0, 1.0, 0.0)];
        assert!(uv_curve_in_domain(&k, &spline(2, 2, &side, &[], knots()), &dom).unwrap());
        let dip = [
            (1.0, 0.2, 0.0),
            (0.495, 0.4, 0.0),
            (0.5052, 0.6, 0.0),
            (1.0, 0.8, 0.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 1.25, 2.5, 2.5, 2.5];
        let half = Extent2d::from_bounds(0.5, 0.0, 1.0, 1.0);
        assert!(uv_curve_in_domain(&k, &spline(2, 2, &dip, &[], u), &half).unwrap());
        let negative = spline(2, 2, &side, &[1.0, -0.5, 1.0], knots());
        assert!(!uv_curve_in_domain(&k, &negative, &dom).unwrap());
    }

    /// A UV curve out of its domain is not proved in it. The parabola of
    /// `a_moved_uv_control_point_outside_its_domain_goes_no_further_out` with its start moved
    /// onto `(0, 1)` and its middle control point held at 1.2: `v = (1 - t)^2 + 2.4 t (1 - t) +
    /// 0.5 t^2`, whose largest value is `1 + 2/45`, about 1.044, past the side `v = 1`. The
    /// same parabola before the move is proved in the domain. And the quadratic of
    /// `a_uv_curve_is_proved_in_its_domain_by_its_refined_control_points`, at least 0.50005 in
    /// u, is not proved in `[0.5005, 1] x [0, 1]`.
    #[test]
    fn a_uv_curve_out_of_its_domain_is_not_proved_in_it() {
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let pts = [(0.0, 0.5, 0.0), (0.5, 1.2, 0.0), (1.0, 0.5, 0.0)];
        let mut out = spline(2, 2, &pts, &[], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert!(uv_curve_in_domain(&k, &out, &dom).unwrap());
        move_end(&mut out, true, 0.0, 1.0, None, Some(dom)).unwrap();
        assert_eq!(top_control_point(&out), 1.2);
        assert!(top(&k, &out) > 1.044, "{}", top(&k, &out));
        assert!(!uv_curve_in_domain(&k, &out, &dom).unwrap());
        let dip = [
            (1.0, 0.2, 0.0),
            (0.495, 0.4, 0.0),
            (0.5052, 0.6, 0.0),
            (1.0, 0.8, 0.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 1.25, 2.5, 2.5, 2.5];
        let past = Extent2d::from_bounds(0.5005, 0.0, 1.0, 1.0);
        assert!(!uv_curve_in_domain(&k, &spline(2, 2, &dip, &[], u), &past).unwrap());
    }

    /// A cancelled kernel stops the proof: the quadratic of
    /// `a_uv_curve_is_proved_in_its_domain_by_its_refined_control_points` in `[0.5, 1] x
    /// [0, 1]`, whose second control point is outside, needs its inner knot inserted, and the
    /// cancel token is polled there.
    #[test]
    fn a_cancelled_kernel_stops_the_proof_of_a_uv_curve_in_its_domain() {
        let dip = [
            (1.0, 0.2, 0.0),
            (0.495, 0.4, 0.0),
            (0.5052, 0.6, 0.0),
            (1.0, 0.8, 0.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 1.25, 2.5, 2.5, 2.5];
        let half = Extent2d::from_bounds(0.5, 0.0, 1.0, 1.0);
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        token.cancel();
        let r = uv_curve_in_domain(&k, &spline(2, 2, &dip, &[], u), &half);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
    }

    /// The crossing of `a_curve_whose_first_move_fails_is_put_back` (the plane and the trough,
    /// split at t = 1.25, where the second UV curve reaches u = 1/2), with a polynomial 3D
    /// curve and a first UV curve that dips towards the side `u = u_lo` of its domain
    /// `[u_lo, 1] x [0, 1]`: the quadratic with the knots 0, 0, 0, 1.25, 2.5, 2.5, 2.5 and the
    /// control points `(1, 0.2)`, `(b, 0.4)`, `(1.0002 - b, 0.6)`, `(1, 0.8)`, which passes
    /// `(0.5001, 0.5)` at the split. The branch point is on the line u = 1/2 of both surfaces,
    /// so the first UV curve's lead piece, the parabola `1, b, 0.5001` in u, has its end moved
    /// to u = 1/2 with its middle control point held at `b`. Returns the three arrays after the
    /// split, and the first UV curve as it was.
    fn split_with_a_dipping_uv_curve(b: f64, u_lo: f64) -> [Vec<Curve>; 4] {
        let k = Kernel::default();
        let plane = patch(&[0.0, 0.0]);
        let trough = patch(&[1.0, -1.0, 1.0]);
        let along = |t: f64| {
            let x = 0.2 + 0.6 * t / 2.5;
            (x, x, 0.0)
        };
        let greville = [0.0, 1.0 / 3.0, 7.0 / 6.0, 2.0, 2.5].map(along);
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let c3 = spline(3, 3, &greville, &[], u);
        let dip = [
            (1.0, 0.2, 0.0),
            (b, 0.4, 0.0),
            (1.0002 - b, 0.6, 0.0),
            (1.0, 0.8, 0.0),
        ];
        let uv1 = spline(2, 2, &dip, &[], vec![0.0, 0.0, 0.0, 1.25, 2.5, 2.5, 2.5]);
        let uv2 = uv_line((0.0, 0.5), (1.0, 0.5));
        let mut curves_3d = vec![c3];
        let mut uv1_curves = vec![uv1.clone_for_evaluation().unwrap()];
        let mut uv2_curves = vec![uv2];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![1e-6];
        split_curves_at_singular_points(
            &k,
            &plane,
            &trough,
            1e-12,
            [
                Extent2d::from_bounds(u_lo, 0.0, 1.0, 1.0),
                Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            ],
            1.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();
        [curves_3d, uv1_curves, uv2_curves, vec![uv1]]
    }

    /// The least u of the UV curve `uv` at 2001 parameters over its natural interval.
    fn least_u(k: &Kernel, uv: &Curve) -> f64 {
        let ivl = uv.natural_interval();
        (0..=2000)
            .map(|j| {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(j) / 2000.0;
                uv.evaluate_point(k, t).unwrap().x
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// A split whose moved UV curve is proved in its domain stays, though a control point of
    /// it stands outside: `split_with_a_dipping_uv_curve` with `b = 0.4` in `[0.45, 1] x
    /// [0, 1]`. The lead piece, the parabola `1, 0.4, 0.5` in u after the move, is at least
    /// `0.34 / 0.7`, about 0.486, its middle control point 0.05 past the side.
    #[test]
    fn a_split_whose_moved_uv_curve_is_proved_in_its_domain_stays() {
        let k = Kernel::default();
        let [curves_3d, uv1s, _, _] = split_with_a_dipping_uv_curve(0.4, 0.45);
        assert_eq!((curves_3d.len(), uv1s.len()), (2, 2));
        let lead = &uv1s[0];
        let CurveKind::BSpline(b) = lead.kind() else {
            panic!("not a B-spline")
        };
        let us: Vec<f64> = b
            .nurb
            .as_ref()
            .unwrap()
            .cpts()
            .iter()
            .map(|c| c.x)
            .collect();
        assert!(us.iter().any(|&u| u < 0.45), "{us:?}");
        assert!(least_u(&k, lead) > 0.48, "{}", least_u(&k, lead));
        let end = lead
            .evaluate_point(&k, lead.natural_interval().max())
            .unwrap();
        assert!((end.x - 0.5).abs() < 1e-9, "{end:?}");
    }

    /// A split whose moved UV curve leaves its domain is put back:
    /// `split_with_a_dipping_uv_curve` with `b = 0.495` in `[0.5, 1] x [0, 1]`. The first UV
    /// curve is in its domain, at least 0.50005 in u, but its lead piece moved, the parabola
    /// `1, 0.495, 0.5` in u, is at least `0.254975 / 0.51`, about 0.49995: out of the domain
    /// by 4.9e-5 near its end, although each control point was moved no further out. The
    /// curve is left unsplit, its three parents as they were.
    #[test]
    fn a_split_whose_moved_uv_curve_leaves_its_domain_is_put_back() {
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.5, 0.0, 1.0, 1.0);
        let [curves_3d, uv1s, uv2s, parent] = split_with_a_dipping_uv_curve(0.495, 0.5);
        // the parent is in the domain; its lead piece, moved, is not
        assert!(
            least_u(&k, &parent[0]) > 0.5 + 4e-5,
            "{}",
            least_u(&k, &parent[0])
        );
        let mut lead = parent[0].clone_for_evaluation().unwrap();
        lead.create_by_split_curve(&k, 1.25).unwrap();
        move_end(&mut lead, false, 0.5, 0.5, None, Some(dom)).unwrap();
        assert!(least_u(&k, &lead) < 0.5 - 4e-5, "{}", least_u(&k, &lead));
        // so the curve is not split
        assert_eq!((curves_3d.len(), uv1s.len(), uv2s.len()), (1, 1, 1));
        assert_eq!(knots_of(&uv1s[0]), knots_of(&parent[0]));
        let (CurveKind::BSpline(g), CurveKind::BSpline(w)) = (uv1s[0].kind(), parent[0].kind())
        else {
            panic!("not a B-spline")
        };
        assert_eq!(
            g.nurb.as_ref().unwrap().cpts(),
            w.nurb.as_ref().unwrap().cpts()
        );
    }

    /// A curve whose first move fails after its cut is put back. The crossing of
    /// `a_refused_singular_split_restores_the_parents_exactly` (the plane and the trough, split
    /// at t = 1.25) with a 3D curve of a negative weight, on the lead's side: the cut holds,
    /// the move of the lead's end cannot be bounded ([`move_end`] is `None`) and no tail is
    /// made. The three parents come back unchanged, with the parent's deviation.
    #[test]
    fn a_curve_whose_first_move_fails_is_put_back() {
        let k = Kernel::default();
        let plane = patch(&[0.0, 0.0]);
        let trough = patch(&[1.0, -1.0, 1.0]);
        let along = |t: f64| {
            let x = 0.2 + 0.6 * t / 2.5;
            (x, x, 0.0)
        };
        let greville = [0.0, 1.0 / 3.0, 7.0 / 6.0, 2.0, 2.5].map(along);
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let c3 = spline(3, 3, &greville, &[1.0, -0.1, 1.0, 1.0, 1.0], u);
        let uv1 = uv_line((0.2, 0.2), (0.8, 0.8));
        let uv2 = uv_line((0.0, 0.5), (1.0, 0.5));
        // the cut alone holds
        let mut lead = c3.clone_for_evaluation().unwrap();
        lead.create_by_split_curve(&k, 1.25).unwrap();
        assert_eq!(move_end(&mut lead, false, 0.5, 0.5, Some(0.0), None), None);

        let mut curves_3d = vec![c3.clone_for_evaluation().unwrap()];
        let mut uv1_curves = vec![uv1.clone_for_evaluation().unwrap()];
        let mut uv2_curves = vec![uv2.clone_for_evaluation().unwrap()];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![0.25];
        split_curves_at_singular_points(
            &k,
            &plane,
            &trough,
            1e-12,
            [Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0); 2],
            1.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(deviations, vec![0.25]);
        for (got, want) in [(&curves_3d, &c3), (&uv1_curves, &uv1), (&uv2_curves, &uv2)] {
            assert_eq!(got.len(), 1);
            assert_eq!(knots_of(&got[0]), knots_of(want));
            let (CurveKind::BSpline(g), CurveKind::BSpline(w)) = (got[0].kind(), want.kind())
            else {
                panic!("not a B-spline")
            };
            assert_eq!(
                g.nurb.as_ref().unwrap().cpts(),
                w.nurb.as_ref().unwrap().cpts()
            );
        }
    }

    /// The plane z = 0 over `[-2, 2] x [-1, 1]` (`u = (x + 2) / 4`, `v = (y + 1) / 2`, a
    /// surface that scales its parameters unevenly) and the patch `z = (x² - 1) y` over the
    /// same square and parameters, of degree 2 in u (Bernstein coefficients 3, -5, 3 of
    /// `x² - 1` on `[-2, 2]`) and 1 in v. They meet along `y = 0` and the lines `x = ±1`,
    /// crossing at the branch points `(±1, 0, 0)`, where the patch's gradient vanishes and
    /// its second derivatives `f_xx = f_yy = 0`, `f_xy = ±2` are indefinite: the branches
    /// there are the x and y axes.
    fn plane_and_two_saddles() -> (Surface, Surface) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-2.0, -1.0, 0.0),
                Vec3::new(2.0, -1.0, 0.0),
                Vec3::new(-2.0, 1.0, 0.0),
                Vec3::new(2.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let net = [(-2.0, 3.0), (0.0, -5.0), (2.0, 3.0)]
            .iter()
            .map(|&(x, b)| vec![CPoint::new(x, -1.0, -b, NOW), CPoint::new(x, 1.0, b, NOW)])
            .collect();
        let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = Patch::new(net, 2, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        (plane, Surface::from(BSplineSurface::from_gw_nurb(&net)))
    }

    /// The parameters of the point `(x, y)` on both surfaces of `plane_and_two_saddles`.
    fn square_uv(x: f64, y: f64) -> (f64, f64) {
        ((x + 2.0) / 4.0, (y + 1.0) / 2.0)
    }

    /// The control points of a non-rational B-spline.
    fn cpts_of(c: &Curve) -> Vec<CPoint> {
        let CurveKind::BSpline(b) = c.kind() else {
            panic!("not a B-spline")
        };
        b.nurb.as_ref().unwrap().cpts().to_vec()
    }

    /// The unit directions of the first and the last control polygon leg of a non-rational
    /// B-spline (its end tangents, into the curve at the start and out of it at the end).
    fn end_legs(c: &Curve) -> [Vec3; 2] {
        let cp = cpts_of(c);
        let z = |p: &CPoint| if p.z == NOZ { 0.0 } else { p.z };
        let leg = |a: &CPoint, b: &CPoint| {
            Vec3::new(b.x - a.x, b.y - a.y, z(b) - z(a))
                .length_and_unit()
                .unwrap()
                .1
        };
        let n = cp.len();
        [leg(&cp[0], &cp[1]), leg(&cp[n - 2], &cp[n - 1])]
    }

    /// Where the difference of the two second fundamental forms has a zero diagonal on the
    /// tangent plane basis, the branches are that basis' axes. The plane z = 0 and the saddle
    /// `z = xy` (bilinear over `[-1, 1]²`) at the origin: `A = C = 0`, `B != 0`. Taking the
    /// lines as quotients over `A` gave an infinite coordinate there, and no branch.
    #[test]
    fn the_branches_of_a_saddle_on_its_tangent_plane_are_its_axes() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = Kernel::default();
        let bilinear = |z: f64| {
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    Vec3::new(-1.0, -1.0, z),
                    Vec3::new(1.0, -1.0, -z),
                    Vec3::new(-1.0, 1.0, -z),
                    Vec3::new(1.0, 1.0, z),
                )
                .unwrap(),
            )
        };
        let (plane, saddle) = (bilinear(0.0), bilinear(1.0));
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let tracer = TangentTracer::new([&plane, &saddle], [dom; 2], 1e-9, 2.0);
        let lines = branch_lines(&k, &tracer, &[0.5; 4]).unwrap().unwrap();
        let along = |d: Vec3| [d.x.abs(), d.y.abs(), d.z.abs()];
        let mut got = lines.map(along);
        got.sort_by(|a, b| b[0].total_cmp(&a[0]));
        assert_eq!(got, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], "{lines:?}");
        // and the stable forms where the diagonal is not zero: x² - 4 y² = 0, x = ±2 y
        let [(c0, s0), (c1, s1)] = null_lines(1.0, 0.0, -4.0).unwrap();
        let mut ratios = [c0 / s0, c1 / s1];
        ratios.sort_by(f64::total_cmp);
        assert_eq!(ratios, [-2.0, 2.0]);
        assert_eq!(null_lines(1.0, 0.0, 4.0), None);
    }

    /// A piece leaving the branch point `(1, 0, 0)` of `plane_and_two_saddles` along +x with a
    /// hook of 20 degrees over its first leg (0.03 long), as a trace that turned there from
    /// one branch onto the other leaves it; its UV curves are its exact images. `domain` is
    /// the plane's parameter domain, `tol` the trace's tolerance (the turn moves the control
    /// point by `2 * 0.03 * sin 10°`, 0.0104). Returns the 3D move `leave_along_branch`
    /// reports and the three curves.
    fn turned_hook(domain: Extent2d, tol: f64) -> (f64, [Curve; 3]) {
        let by = ContactReadings::default();
        let (moved, curves, _) = turned_hook_by(by, domain, tol);
        (moved, curves)
    }

    /// [`turned_hook`] by `readings`, and what they noted.
    fn turned_hook_by(
        readings: ContactReadings,
        domain: Extent2d,
        tol: f64,
    ) -> (f64, [Curve; 3], ContactReadings) {
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        let pts = [
            (1.0, 0.0),
            (1.0 + 0.03 * c, 0.03 * s),
            (1.5, 0.02),
            (1.9, 0.0),
        ];
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let xyz: Vec<_> = pts.iter().map(|&(x, y)| (x, y, 0.0)).collect();
        let uvs: Vec<_> = pts
            .iter()
            .map(|&(x, y)| {
                let (u, v) = square_uv(x, y);
                (u, v, 0.0)
            })
            .collect();
        let c3 = spline(3, 3, &xyz, &[], u.clone());
        let uv1 = spline(2, 3, &uvs, &[], u.clone());
        let uv2 = spline(2, 3, &uvs, &[], u);
        turn_at_branch_point_by(readings, [c3, uv1, uv2], domain, tol)
    }

    /// Turns the start of a piece (its 3D curve and its UV curves on the plane and on the
    /// patch of `plane_and_two_saddles`) that leaves their branch point `(1, 0, 0)` onto its
    /// branch, the plane's parameter domain `domain`, at the trace's tolerance `tol`. Returns
    /// the 3D move `leave_along_branch` reports and the three curves.
    fn turn_at_branch_point(curves: [Curve; 3], domain: Extent2d, tol: f64) -> (f64, [Curve; 3]) {
        let by = ContactReadings::default();
        let (moved, curves, _) = turn_at_branch_point_by(by, curves, domain, tol);
        (moved, curves)
    }

    /// [`turn_at_branch_point`] by `readings`, and what they noted.
    fn turn_at_branch_point_by(
        readings: ContactReadings,
        curves: [Curve; 3],
        domain: Extent2d,
        tol: f64,
    ) -> (f64, [Curve; 3], ContactReadings) {
        let mut k = Kernel::default();
        k.set_contact_readings(readings);
        let (plane, saddles) = plane_and_two_saddles();
        let [mut c3, mut uv1, mut uv2] = curves;
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let tracer = TangentTracer::new([&plane, &saddles], [full; 2], 1e-9, 4.0);
        let (u0, v0) = square_uv(1.0, 0.0);
        let node = TcPt {
            x: [u0, v0, u0, v0],
            p: Vec3::new(1.0, 0.0, 0.0),
            n: Vec3::new(0.0, 0.0, 1.0),
            n2: Vec3::new(0.0, 0.0, 1.0),
            gap: 0.0,
            ang: 0.0,
        };
        // the branches there, the x and y axes
        let lines = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let moved = leave_along_branch(
            &k,
            &tracer,
            lines,
            &node,
            1e-6,
            tol,
            true,
            [&mut c3, &mut uv1, &mut uv2],
            [domain, full],
        )
        .unwrap();
        (moved, [c3, uv1, uv2], k.contact_readings().clone())
    }

    /// A turned piece's UV curves follow its 3D curve. The hook of `turned_hook` turned onto
    /// +x: the 3D control point next to the start moves from `(1 + 0.03 cos 20°, 0.03 sin 20°)`
    /// onto `(1.03, 0)`. On the plane, which scales x by 4 and y by 2, the UV control point
    /// moves by the drop of that move, so the plane's image of the UV curve is the 3D curve
    /// (both are affine images of the same control points). Turning the UV leg onto the
    /// branch at its own length (0.0087) put its image's control point at x = 1.0349, and the
    /// curves 2e-3 apart.
    #[test]
    fn a_piece_turned_onto_its_branch_keeps_its_uv_curves_on_its_3d_curve() {
        let k = Kernel::default();
        let (plane, _) = plane_and_two_saddles();
        let (moved, [c3, uv1, _]) = turned_hook(Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0), 0.011);
        assert!(moved > 0.01 && moved < 0.011, "{moved}");
        let [start, _] = end_legs(&c3);
        assert!(start.y.abs() < 1e-15 && start.z.abs() < 1e-15, "{start:?}");
        let mut worst = 0.0_f64;
        for j in 0..=200 {
            let t = f64::from(j) / 200.0;
            let q = uv1.evaluate_point(&k, t).unwrap();
            let on = plane.evaluate_point(&k, Point2::new(q.x, q.y)).unwrap();
            worst = worst.max(on.distance(c3.evaluate_point(&k, t).unwrap()));
        }
        assert!(worst < 1e-14, "{worst}");
    }

    /// A turn whose UV control point would leave its domain leaves the piece as it was. The
    /// plane's domain is cut at u = 0.7572: the hook's UV control point next to the start is
    /// at u = 0.75705, in it, and the turn would take it to u = 0.7575, out. Holding it at
    /// the side turned the UV leg off the branch while the 3D leg was on it; the piece is not
    /// turned at all instead, in none of its three curves.
    #[test]
    fn a_turn_that_would_leave_the_domain_leaves_the_piece_as_it_was() {
        let narrow = Extent2d::from_bounds(0.0, 0.0, 0.7572, 1.0);
        let (_, wide) = turned_hook(Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0), 0.011);
        let (moved, curves) = turned_hook(narrow, 0.011);
        assert_eq!(moved, 0.0);
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        let [c3, uv1, uv2] = &curves;
        assert_eq!(cpts_of(c3)[1].x, 1.0 + 0.03 * c);
        assert_eq!(cpts_of(c3)[1].y, 0.03 * s);
        let (u, v) = square_uv(1.0 + 0.03 * c, 0.03 * s);
        for uv in [uv1, uv2] {
            assert_eq!((cpts_of(uv)[1].x, cpts_of(uv)[1].y), (u, v));
        }
        // the same hook in a wider domain is turned
        assert_ne!(cpts_of(&wide[0])[1].y, 0.03 * s);
    }

    /// A hook further off its branch than the trace's tolerance is the curve's own shape and
    /// is not turned. The hook of `turned_hook` would move its control point by
    /// `2 * 0.03 * sin 10°`, 0.010419, and its curve, one Bézier piece, by `3 t (1 - t)²`
    /// times that: 4/9 of it at t = 1/3, 0.004631. That is past the tolerance 0.0046, and the
    /// piece is left as it was.
    #[test]
    fn a_turn_beyond_the_tolerance_leaves_the_piece_as_it_was() {
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let (moved, [c3, ..]) = turned_hook(full, 0.0046);
        assert_eq!(moved, 0.0);
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        assert_eq!(cpts_of(&c3)[1].x, 1.0 + 0.03 * c);
        assert_eq!(cpts_of(&c3)[1].y, 0.03 * s);
    }

    /// A hook is within the trace's tolerance where its curve is, though its control point
    /// is further off the branch (#30928). The hook of `turned_hook` moves its control point
    /// by 0.010419 and no point of its curve by more than 4/9 of that, 0.004631: at the
    /// tolerance 0.0047 it is turned, and the move reported is the control point's. Held to
    /// the control point's move the turn was refused, and the piece went on past the side
    /// of its domain.
    #[test]
    fn a_turn_whose_curve_stays_within_the_tolerance_is_made() {
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let (moved, [c3, ..]) = turned_hook(full, 0.0047);
        assert!(moved > 0.0104 && moved < 0.0105, "{moved}");
        let [start, _] = end_legs(&c3);
        assert!(start.y.abs() < 1e-15 && start.z.abs() < 1e-15, "{start:?}");
    }

    /// Turned by the control point, as a shell asks first (#40041), the hook of `turned_hook` is
    /// left as it was at the tolerance 0.0047, which its control point's move of 0.010419 is
    /// past, and noted as in doubt. Turned by the curve it is left too where such ends are to
    /// stay as traced, and turned where not, with both doubts noted. At the tolerance 0.02 every
    /// way turns it alike and nothing is noted.
    #[test]
    fn a_turn_by_the_control_point_is_held_to_its_move() {
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let by = |turns, ends, tol| {
            let readings = ContactReadings::drawing(ends).turning(turns);
            turned_hook_by(readings, full, tol)
        };
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        let ways = [
            (HookTurns::ByControlPoint, NodeEnds::Straight, false),
            (HookTurns::ByControlPoint, NodeEnds::Paired, false),
            (HookTurns::ByCurve, NodeEnds::Paired, false),
            (HookTurns::ByCurve, NodeEnds::Straight, true),
        ];
        for (turns, ends, turned) in ways {
            let (moved, [c3, ..], noted) = by(turns, ends, 0.0047);
            assert_eq!(moved > 0.0104, turned, "{turns:?}, {ends:?}: {moved}");
            let at = cpts_of(&c3)[1];
            assert_eq!(
                at.x == 1.0 + 0.03 * c && at.y == 0.03 * s,
                !turned,
                "{turns:?}, {ends:?}"
            );
            assert!(noted.hook_in_doubt(), "{turns:?}, {ends:?}");
            assert_eq!(noted.turned_a_pair(), turned, "{turns:?}, {ends:?}");

            let (moved, [c3, ..], noted) = by(turns, ends, 0.02);
            assert!(moved > 0.0104, "{turns:?}, {ends:?}: {moved}");
            assert!(
                (cpts_of(&c3)[1].x - 1.03).abs() < 1e-12,
                "{turns:?}, {ends:?}"
            );
            assert!(!noted.hook_in_doubt() && !noted.turned_a_pair());
        }
    }

    /// A UV curve whose end span is not its 3D curve's still leaves the branch point as the
    /// 3D curve does (#30928). The hook of `turned_hook`, with its 3D curve and the patch's
    /// UV curve cut at t = 1/2 (de Casteljau: the same curves, their first span 1/2 and
    /// their first leg half as long, 0.015) and the plane's UV curve left whole (span 1,
    /// its leg the image of the whole 0.03). The 3D leg turns onto +x at its length: its
    /// end derivative is `3 * 0.015 / (1/2)` along +x. The plane's UV curve has that end
    /// derivative with its leg's image at `(0.03, 0)` from the branch point. Moved by the
    /// drop of the 3D control point's move, the image of its leg was at
    /// `(0.03 cos 20° + 0.015 (1 - cos 20°), 0.015 sin 20°)`, 9.6 degrees off the branch.
    #[test]
    fn a_uv_curve_with_another_end_span_follows_the_turned_3d_curve() {
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        let whole = [
            (1.0, 0.0),
            (1.0 + 0.03 * c, 0.03 * s),
            (1.5, 0.02),
            (1.9, 0.0),
        ];
        // the two halves of the Bézier piece `whole`
        let mid = |a: (f64, f64), b: (f64, f64)| (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
        let [b0, b1, b2, b3] = whole;
        let (l1, m, r2) = (mid(b0, b1), mid(b1, b2), mid(b2, b3));
        let (l2, r1) = (mid(l1, m), mid(m, r2));
        let cut = [b0, l1, l2, mid(l2, r1), r1, r2, b3];
        let cut_u = vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let whole_u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let xyz: Vec<_> = cut.iter().map(|&(x, y)| (x, y, 0.0)).collect();
        let image = |pts: &[(f64, f64)]| -> Vec<(f64, f64, f64)> {
            pts.iter()
                .map(|&(x, y)| {
                    let (u, v) = square_uv(x, y);
                    (u, v, 0.0)
                })
                .collect()
        };
        let c3 = spline(3, 3, &xyz, &[], cut_u.clone());
        let uv1 = spline(2, 3, &image(&whole), &[], whole_u);
        let uv2 = spline(2, 3, &image(&cut), &[], cut_u);
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let (moved, [c3, uv1, uv2]) = turn_at_branch_point([c3, uv1, uv2], full, 0.006);
        assert!(moved > 0.0052 && moved < 0.0053, "{moved}");
        // the 3D leg, 0.015 along +x
        let p = cpts_of(&c3)[1];
        assert!((p.x - 1.015).abs() < 1e-14 && p.y.abs() < 1e-14, "{p:?}");
        // the legs' images on the plane (x = 4 u - 2, y = 2 v - 1)
        let on_plane = |uv: &Curve| {
            let q = cpts_of(uv)[1];
            (4.0 * q.x - 2.0, 2.0 * q.y - 1.0)
        };
        let (x, y) = on_plane(&uv1);
        assert!((x - 1.03).abs() < 1e-14 && y.abs() < 1e-14, "({x}, {y})");
        let (x, y) = on_plane(&uv2);
        assert!((x - 1.015).abs() < 1e-14 && y.abs() < 1e-14, "({x}, {y})");
    }

    /// Splits the 3D curve `xyz` (a cubic with the knots `u`, on the plane z = 0) of
    /// `plane_and_two_saddles`, with its UV curves its exact images on both surfaces, at the
    /// branch points it passes; returns the pieces' 3D curves, the plane's UV curves, the
    /// saddles' and the deviations (the curve's was 1e-6).
    fn split_on_plane_and_two_saddles(xyz: &[(f64, f64, f64)], u: Vec<f64>) -> [Vec<Curve>; 3] {
        let k = Kernel::default();
        let (plane, saddles) = plane_and_two_saddles();
        let uvs: Vec<_> = xyz
            .iter()
            .map(|&(x, y, _)| {
                let (u, v) = square_uv(x, y);
                (u, v, 0.0)
            })
            .collect();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut curves_3d = vec![spline(3, 3, xyz, &[], u.clone())];
        let mut uv1_curves = vec![spline(2, 3, &uvs, &[], u.clone())];
        let mut uv2_curves = vec![spline(2, 3, &uvs, &[], u)];
        let mut curve_types = vec![TsectCurveType::Crossing];
        let mut deviations = vec![1e-6];
        split_curves_at_singular_points(
            &k,
            &plane,
            &saddles,
            5e-6,
            [dom; 2],
            4.0,
            &mut curves_3d,
            &mut uv1_curves,
            &mut uv2_curves,
            &mut curve_types,
            &mut deviations,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(deviations.iter().all(|&d| d >= 1e-6), "{deviations:?}");
        [curves_3d, uv1_curves, uv2_curves]
    }

    /// A curve that turns from one branch onto the other at two branch points leaves each
    /// along its branches. The trace of `plane_and_two_saddles` up the line x = -1 to the
    /// branch point `(-1, 0, 0)`, along y = 0 to `(1, 0, 0)` and up x = 1: a cubic through
    /// both points (knots of multiplicity 3 there), each leg next to them (1e-5 long) hooked
    /// 20 degrees towards the way the trace goes on, as a trace that turns there keeps one
    /// tangent; turning it moves its control point by 3.5e-6, within the tolerance 5e-6. It
    /// is split at both points into three pieces, and the control point next to each piece's
    /// end at a branch point is turned onto that piece's branch, in 3D and in both UV curves:
    /// the middle piece at both its ends. Without the turns every such leg was 20 degrees off
    /// its branch.
    #[test]
    fn a_curve_turning_at_two_branch_points_leaves_each_along_its_branches() {
        let (s, c) = crate::math::det::sin_cos(20.0_f64.to_radians());
        let h = 1e-5;
        let xyz = [
            (-1.0, -1.0),
            (-1.0, -0.6),
            (-1.0 - h * s, -h * c),
            (-1.0, 0.0),
            (-1.0 + h * c, h * s),
            (-0.3, 0.0),
            (0.3, 0.0),
            (1.0 - h * c, -h * s),
            (1.0, 0.0),
            (1.0 + h * s, h * c),
            (1.0, 0.6),
            (1.0, 1.0),
        ]
        .map(|(x, y)| (x, y, 0.0));
        let u = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 5.0, 5.0, 5.0, 5.0,
        ];
        let [curves_3d, uv1_curves, uv2_curves] = split_on_plane_and_two_saddles(&xyz, u);
        assert_eq!(curves_3d.len(), 3);
        // the lead (up x = -1), the tail (up x = 1), the middle (along y = 0): each end at a
        // branch point, and whether its branch is x (or y)
        let at_branch = [(0, 1, false), (1, 0, false), (2, 0, true), (2, 1, true)];
        for (piece, end, along_x) in at_branch {
            for (curves, what) in [
                (&curves_3d, "3D"),
                (&uv1_curves, "uv1"),
                (&uv2_curves, "uv2"),
            ] {
                let d = end_legs(&curves[piece])[end];
                let off = if along_x { d.y } else { d.x };
                // (a leg of 1e-5 holds its points to about 1e-16, a direction to 1e-11)
                assert!(
                    off.abs() < 1e-9 && d.z.abs() < 1e-9,
                    "piece {piece} end {end} {what}: {d:?}"
                );
            }
        }
    }

    /// A curve that passes through branch points along one branch is not turned there: it
    /// leaves them along that branch already, to the trace's tolerance. The line `y = 2e-7`
    /// from x = -2 to 2 on the plane of `plane_and_two_saddles`, a cubic with interior knots,
    /// passes 2e-7 beside both branch points `(±1, 0, 0)`; it is split at both and its three
    /// pieces moved onto them, by the move's blend, which leaves the control point next to
    /// the lead's end and the tail's start beside the branch (a share of the move; the middle
    /// piece's two moves, shares summing to one at each control point, take all of it onto
    /// the line). Turning those onto the branch, as for a trace that turned there, bent a
    /// crossing's pieces at their ends, and booleans that joined through such points
    /// (`boolean_regression_tests`) were refused.
    #[test]
    fn a_curve_passing_through_branch_points_is_not_turned() {
        let aside = 2e-7;
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0, 1.0, 1.0, 1.0];
        // x = 4 t - 2: the control points at the Greville abscissae
        let xyz: Vec<_> = u
            .windows(3)
            .skip(1)
            .take(8)
            .map(|w| (4.0 * w.iter().sum::<f64>() / 3.0 - 2.0, aside, 0.0))
            .collect();
        let [curves_3d, ..] = split_on_plane_and_two_saddles(&xyz, u);
        assert_eq!(curves_3d.len(), 3);
        // the lead [-2, -1] and the tail [1, 2]
        for (piece, end) in [(0, 1), (1, 0)] {
            let cp = cpts_of(&curves_3d[piece]);
            let next = if end == 0 { cp[1] } else { cp[cp.len() - 2] };
            assert!(
                next.y > 0.0 && next.y < aside,
                "piece {piece} end {end}: {next:?}"
            );
        }
    }

    /// The plane z = 0 over `[-1, 1]^2` and a second surface over it, `z` at its four corners
    /// `(-1, -1), (-1, 1), (1, -1), (1, 1)`: bilinear, both `u = (x + 1) / 2`, `v = (y + 1) / 2`.
    fn over_the_plane(z: [f64; 4]) -> [Surface; 2] {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        [[0.0; 4], z].map(|[a, b, c, d]| {
            let net = vec![
                vec![
                    CPoint::new(-1.0, -1.0, a, NOW),
                    CPoint::new(-1.0, 1.0, b, NOW),
                ],
                vec![
                    CPoint::new(1.0, -1.0, c, NOW),
                    CPoint::new(1.0, 1.0, d, NOW),
                ],
            ];
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            let net = Patch::new(net, 1, 1, knots.clone(), knots).unwrap();
            Surface::from(BSplineSurface::from_gw_nurb(&net))
        })
    }

    /// The whole domains of two patches over `[0, 1]` squared.
    fn whole() -> [Extent2d; 2] {
        [Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0); 2]
    }

    /// The trace of degree one through the points `(x, y)` in the plane z = 0.
    fn trace(points: &[(f64, f64)]) -> [Curve; 3] {
        let last = points.len() - 1;
        let mut knots = vec![0.0];
        knots.extend((0..=last).map(|i| i as f64));
        knots.push(last as f64);
        trace_with(points, 1, &knots)
    }

    /// The trace in the plane z = 0 with the control points `(x, y)`: its 3D curve and its UV
    /// curve on either surface of [`over_the_plane`].
    fn trace_with(points: &[(f64, f64)], degree: usize, knots: &[f64]) -> [Curve; 3] {
        let curve = |at: &dyn Fn(f64, f64) -> CPoint| {
            let pw = points.iter().map(|&(x, y)| at(x, y)).collect();
            let nurb = Nurb::new(pw, degree, knots.to_vec()).unwrap();
            Curve::from(BSplineCurve::from_gw_nurb(3, &nurb))
        };
        let uv = |x: f64, y: f64| CPoint::new((x + 1.0) / 2.0, (y + 1.0) / 2.0, NOZ, NOW);
        [
            curve(&|x, y| CPoint::new(x, y, 0.0, NOW)),
            curve(&uv),
            curve(&uv),
        ]
    }

    /// `traces` with their deviations, all crossing curves.
    fn found(traces: Vec<([Curve; 3], f64)>) -> TsectCurves {
        let mut out = TsectCurves {
            curves_3d: Vec::new(),
            uv_curves: [Vec::new(), Vec::new()],
            curve_types: Vec::new(),
            deviations: Vec::new(),
        };
        for ([c3, uv1, uv2], deviation) in traces {
            out.curves_3d.push(c3);
            out.uv_curves[0].push(uv1);
            out.uv_curves[1].push(uv2);
            out.curve_types.push(TsectCurveType::Crossing);
            out.deviations.push(deviation);
        }
        out
    }

    /// The 3D curves that the trace of `plane` and `other` through `points` is split into.
    fn split_between(
        plane: &Surface,
        other: &Surface,
        tol: f64,
        points: &[(f64, f64)],
    ) -> Vec<Curve> {
        split_trace(plane, other, tol, trace(points)).curves_3d
    }

    /// What `traced`, a trace of `plane` and `other`, is split into.
    fn split_trace(plane: &Surface, other: &Surface, tol: f64, traced: [Curve; 3]) -> TsectCurves {
        let k = Kernel::default();
        let mut out = found(vec![(traced, 1e-8)]);
        let domain = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        let [uv1, uv2] = &mut out.uv_curves;
        split_curves_at_singular_points(
            &k,
            plane,
            other,
            tol,
            [domain; 2],
            2.0,
            &mut out.curves_3d,
            uv1,
            uv2,
            &mut out.curve_types,
            &mut out.deviations,
            &mut Vec::new(),
        )
        .unwrap();
        out
    }

    /// solidcraft#36413: the saddle z = x y meets the plane z = 0 along both axes, which cross at
    /// the origin, where the surfaces touch. A trace that came in along the x axis and left along
    /// the y axis, cutting the corner 1e-4 from the origin, lies within `(1e-4)^2 / 4` of the
    /// saddle, yet its sine never falls below about 7e-5 (the sine at `(x, y)` is
    /// `sqrt(x^2 + y^2)` to first order). It is split in two there, both ending at the origin.
    #[test]
    fn a_trace_that_turns_at_a_branch_point_is_split_there() {
        let k = Kernel::default();
        let e = 1e-4;
        let [plane, saddle] = over_the_plane([1.0, -1.0, -1.0, 1.0]);
        let points = [(-1.0, 0.0), (-e, 0.0), (0.0, e), (0.0, 1.0)];
        let c3 = split_between(&plane, &saddle, 1e-6, &points);
        assert_eq!(c3.len(), 2);
        let at = |c: &Curve, last: bool| {
            let ivl = c.natural_interval();
            c.evaluate_point(&k, if last { ivl.max() } else { ivl.min() })
                .unwrap()
        };
        assert!(at(&c3[0], false).distance(Vec3::new(-1.0, 0.0, 0.0)) < 1e-12);
        assert!(at(&c3[0], true).distance(Vec3::ZERO) < 1e-9);
        assert!(at(&c3[1], false).distance(Vec3::ZERO) < 1e-9);
        assert!(at(&c3[1], true).distance(Vec3::new(0.0, 1.0, 0.0)) < 1e-12);
    }

    /// solidcraft#36413: the same saddle, and a trace that runs through the origin itself, in
    /// along the x axis and out along the y axis, with one tangent there: the axes' bisector,
    /// over a span of 0.01 to either side. Split at the origin, each piece keeps to its own axis
    /// up to it: left bent, the two run on into each other there as one smooth curve.
    #[test]
    fn the_pieces_of_a_trace_that_turns_end_along_their_own_branches() {
        let k = Kernel::default();
        let tol = 1e-6;
        let [plane, saddle] = over_the_plane([1.0, -1.0, -1.0, 1.0]);
        let (h, bent) = (0.01, 0.01 / 3.0 * 0.5_f64.sqrt());
        let third = |a: f64, b: f64| [a + (b - a) / 3.0, a + (b - a) * 2.0 / 3.0];
        let [a1, a2] = third(1.0, h);
        let points = [
            (-1.0, 0.0),
            (-a1, 0.0),
            (-a2, 0.0),
            (-h, 0.0),
            (-h * 2.0 / 3.0, 0.0),
            (-bent, -bent),
            (0.0, 0.0),
            (bent, bent),
            (0.0, h * 2.0 / 3.0),
            (0.0, h),
            (0.0, a2),
            (0.0, a1),
            (0.0, 1.0),
        ];
        let t = [0.0, 1.0 - h, 1.0, 1.0 + h, 2.0];
        let knots: Vec<f64> = t
            .iter()
            .enumerate()
            .flat_map(|(i, &t)| vec![t; if i % 4 == 0 { 4 } else { 3 }])
            .collect();
        let out = split_trace(&plane, &saddle, tol, trace_with(&points, 3, &knots));
        assert_eq!(out.curves_3d.len(), 2);
        let [uv1, uv2] = &out.uv_curves;
        for (i, c) in out.curves_3d.iter().enumerate() {
            let off_axis = |p: Vec3| if i == 0 { p.y.abs() } else { p.x.abs() };
            let ivl = c.natural_interval();
            for s in 0..=400 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(s) / 400.0;
                let p = c.evaluate_point(&k, t).unwrap();
                assert!(off_axis(p) < 1e-9, "piece {i} at {t}: {p:?}");
                for uv in [&uv1[i], &uv2[i]] {
                    let q = uv.evaluate_point(&k, t).unwrap();
                    let q = Vec3::new(2.0 * q.x - 1.0, 2.0 * q.y - 1.0, 0.0);
                    assert!(q.distance(p) < 1e-9, "piece {i} at {t}: {q:?} for {p:?}");
                }
            }
            let end = if i == 0 { ivl.max() } else { ivl.min() };
            let d = c.evaluate(&k, end, 1, i == 0, false).unwrap();
            let (_, along) = d[1].length_and_unit().unwrap();
            assert!(off_axis(along) < 1e-9, "piece {i} ends along {along:?}");
            assert!(out.deviations[i] <= tol);
        }
    }

    /// solidcraft#36413: z = y^2 - e^2 crosses the plane z = 0 along y = e at the sine 2 e, and
    /// comes within e^2 of touching it all along the x axis, e beside. A trace of that crossing,
    /// its sine dipping by a tenth at its middle, passes no branch point and stays whole.
    #[test]
    fn a_trace_beside_a_curve_of_contact_is_not_split() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        let [plane, _] = over_the_plane([0.0; 4]);
        let e = 2e-3;
        // y^2 over [-1, 1] has the Bezier ordinates 1, -1, 1
        let row = |x: f64| -> Vec<CPoint> {
            [(-1.0, 1.0), (0.0, -1.0), (1.0, 1.0)]
                .map(|(y, z)| CPoint::new(x, y, z - e * e, NOW))
                .to_vec()
        };
        let knots_v = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = vec![row(-1.0), row(1.0)];
        let net = Patch::new(net, 1, 2, vec![0.0, 0.0, 1.0, 1.0], knots_v).unwrap();
        let trough = Surface::from(BSplineSurface::from_gw_nurb(&net));
        let points = [(-1.0, e), (0.0, 0.9 * e), (1.0, e)];
        assert_eq!(split_between(&plane, &trough, 5e-5, &points).len(), 1);
    }

    /// solidcraft#36413: the planes z = 0 and z = x cross along the y axis at 45 degrees. Of four
    /// traces of it, one the other way round, one 2e-3 off at its middle that claims the least
    /// deviation, and one that leaves its end in a hook, the true one is left. (The tolerance is
    /// 1e-4, so 2e-3 is off the surfaces: the ten tolerances of a trace on them are 1e-3.)
    #[test]
    fn a_crossing_found_again_is_reported_once_by_its_best_trace() {
        let k = Kernel::default();
        let [plane, slope] = over_the_plane([-1.0, -1.0, 1.0, 1.0]);
        let straight = || trace(&[(0.0, -1.0), (0.0, 0.0), (0.0, 1.0)]);
        let reversed = trace(&[(0.0, 1.0), (0.0, 0.0), (0.0, -1.0)]);
        // off in 3D only: its UV curves keep to the crossing
        let [bulged, ..] = trace(&[(0.0, -1.0), (2e-3, 0.0), (0.0, 1.0)]);
        let [_, uv1, uv2] = straight();
        let stray = [bulged, uv1, uv2];
        // it leaves its first end at 45 degrees to the crossing
        let hooked = trace_with(
            &[(0.0, -1.0), (1e-4, 1e-4 - 1.0), (0.0, -0.999), (0.0, 1.0)],
            2,
            &[0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
        );
        let mut curves = found(vec![
            (stray, 0.0),
            (hooked, 0.0),
            (reversed, 2e-5),
            (straight(), 1e-5),
        ]);
        drop_repeated_curves(&k, [&plane, &slope], 1e-4, 2.0, whole(), &mut curves).unwrap();
        assert_eq!(curves.curves_3d.len(), 1);
        assert_eq!(curves.uv_curves.each_ref().map(Vec::len), [1, 1]);
        assert_eq!(curves.curve_types.len(), 1);
        assert_eq!(curves.deviations, [1e-5]);
        for y in [-0.7, 0.0, 0.4] {
            let on = nearest_on(&k, &curves.curves_3d[0], Vec3::new(0.0, y, 0.0), 1e-9);
            assert!(on.unwrap().unwrap().1 < 1e-12, "y = {y}");
        }
    }

    /// solidcraft#36413: a trace that stops short of the point where two branches cross, by more
    /// than a joint and less than the point's reach, repeats one that ends there: the saddle z = x y
    /// over the plane, both traces along x = 0. Along the side x = -1 of the saddle z = (x + 1) y,
    /// where `node_ends` still moves the short one onto the point, both are left.
    #[test]
    fn a_trace_short_of_a_branch_point_repeats_unless_its_end_still_moves() {
        let k = Kernel::default();
        let tol = 1e-6;
        let short = 0.5 * node_reach(tol, 2.0);
        assert!(short > 10.0 * tol);
        for (z, x, left) in [
            ([1.0, -1.0, -1.0, 1.0], 0.0, 1),
            ([0.0, 0.0, -2.0, 2.0], -1.0, 2),
        ] {
            let [plane, saddle] = over_the_plane(z);
            let mut curves = found(vec![
                (trace(&[(x, -1.0), (x, -short)]), 0.0),
                (trace(&[(x, -1.0), (x, 0.0)]), 0.0),
            ]);
            drop_repeated_curves(&k, [&plane, &saddle], tol, 2.0, whole(), &mut curves).unwrap();
            assert_eq!(curves.curves_3d.len(), left, "x = {x}");
            // the longer trace is among them
            let on = nearest_on(
                &k,
                &curves.curves_3d[left - 1],
                Vec3::new(x, 0.0, 0.0),
                1e-9,
            );
            assert!(on.unwrap().unwrap().1 < 1e-12, "x = {x}");
        }
    }

    /// Curves with the same two ends that are not one crossing are all kept: the saddle z = x y
    /// cut by a trace out along a branch and one round it, and the two sides of a thin lens, which
    /// the surfaces cross in opposite senses.
    #[test]
    fn curves_between_the_same_ends_that_differ_are_kept() {
        let k = Kernel::default();
        let [plane, slope] = over_the_plane([-1.0, -1.0, 1.0, 1.0]);
        let mut curves = found(vec![
            (trace(&[(0.0, -1.0), (0.0, 1.0)]), 0.0),
            (trace(&[(0.0, -1.0), (0.1, 0.0), (0.0, 1.0)]), 0.0),
        ]);
        drop_repeated_curves(&k, [&plane, &slope], 1e-4, 2.0, whole(), &mut curves).unwrap();
        assert_eq!(curves.curves_3d.len(), 2);

        // the trough z = (2 u - 1)^2 - h^2 dips below the plane z = 0 between u = (1 -+ h) / 2:
        // two crossings h apart at the sine 4 h, where a trace may lie tol / (4 h) off
        let h = 1e-3;
        let (floor, trough) = (patch(&[0.0, 0.0]), {
            // Bernstein coefficients of (2 u - 1)^2 - h^2
            patch(&[1.0 - h * h, -1.0 - h * h, 1.0 - h * h])
        });
        let side = |u: f64| {
            let line = |z: f64| {
                let pw = vec![CPoint::new(u, 0.0, z, NOW), CPoint::new(u, 1.0, z, NOW)];
                let knots = vec![0.0, 0.0, 1.0, 1.0];
                Curve::from(BSplineCurve::from_gw_nurb(
                    3,
                    &Nurb::new(pw, 1, knots).unwrap(),
                ))
            };
            [line(0.0), line(NOZ), line(NOZ)]
        };
        let tol = 1e-4;
        let mut curves = found(vec![
            (side((1.0 - h) / 2.0), 0.0),
            (side((1.0 + h) / 2.0), 0.0),
        ]);
        drop_repeated_curves(&k, [&floor, &trough], tol, 2.0, whole(), &mut curves).unwrap();
        assert_eq!(curves.curves_3d.len(), 2);
    }
}
