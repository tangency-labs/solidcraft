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
//! | `singular_sine` (private)          | `sm_SingularSine`                  |
//! | `piece_deviation` (private)        | (solidcore's: certified piece deviation) |
//! | `singular_point` (private)         | (solidcore's: the split at the singular point) |
//! | `move_end` (private)               | (solidcore's: the pieces end there) |
//! | `uv_curve_in_domain` (private)     | (solidcore's: the moved UV curves proved in their domains) |
//! | `branch_lines` (private)           | (solidcore's: the branches at the singular point) |
//! | `turn_end` (private), `leave_along_branch` (private) | (solidcore's: each piece leaves it along its branch) |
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
//! fork's (#25966): each piece then leaves the singular point along its own branch, the
//! null line of the two surfaces' second fundamental forms' difference nearest its chord
//! (`branch_lines`), its end tangent turned onto it in 3D and in both parameter planes
//! (`leave_along_branch`); a trace that turned from one branch onto the other there kept
//! one tangent for both, and the pieces hooked onto the branches' bisector. The move of a
//! UV curve takes none of its control points out of its domain, or further out than it
//! was, and a curve is kept split only when each moved UV curve is proved inside its domain
//! as the trace takes it, enlarged by the trace's `uv_tol` (`uv_curve_in_domain`);
//! otherwise it is put back. A moved piece's deviation is its 3D
//! curve's: it does not cover how far each surface's image of its UV curve is from it
//! (open: `docs/ssi.md` section 8, item 4).

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve_n_lib::piece_moves_at_most;
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOW;
use crate::nurbs::nurbs_crv::{is_clamped, nonempty_spans};
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

use super::tangent_curves::node_reach;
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
fn singular_point(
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
fn branch_lines(k: &Kernel, tracer: &TangentTracer<'_>, x: &[f64; 4]) -> Result<Option<[Vec3; 2]>> {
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
    let (ca, cc) = (qa, qb);
    let cb = 0.5 * (qab - qa - qb);
    let disc = cb * cb - ca * cc;
    if !(disc.is_finite() && disc > 0.0) {
        return Ok(None);
    }
    let root = sqrt(disc);
    // q = -(B + sign(B) sqrt(disc)) is never 0 here (|q| >= sqrt(disc) > 0)
    let qq = -(cb + if cb < 0.0 { -root } else { root });
    // the roots of A c² + 2 B c s + C s² as (c, s): over s = 1 when |A| >= |C|, else c = 1
    let pairs = if ca.abs() >= cc.abs() {
        [(qq / ca, 1.0), (cc / qq, 1.0)]
    } else {
        [(1.0, qq / cc), (1.0, ca / qq)]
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

/// Not the fork's (#25966): turns the end tangent of the clamped B-spline `c` at its start
/// (`start`) or its end onto the direction `(x, y)`, and `z` when given, pointing into the
/// curve: the control point next to the end moves onto the ray from the end along that
/// direction, at the distance it had from the end (a clamped curve leaves its end along
/// that control polygon leg, weighted or not). Returns a bound, rounded up, on how far any
/// point of the curve moves: the control point's move, as in [`move_end`] (the basis
/// functions, times the weights over their sum on a rational curve with positive weights,
/// are non-negative and sum to one). A UV curve's turned control point is held in `domain`
/// as [`move_end`] holds its points.
///
/// `None`, with `c` unchanged, for a curve that is not a B-spline, has no NURB form, is
/// not clamped at both ends, is of degree below 2, has fewer than four control points (the
/// turned one would also be the other end's), has a weight that is not finite and positive,
/// or a direction or bound that is not finite.
fn turn_end(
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
    let leg = [next.x / w - e[0], next.y / w - e[1], next.z / w - e[2]];
    let dims = if z.is_some() { 3 } else { 2 };
    let reach = sqrt(leg.iter().take(dims).map(|c| c * c).sum());
    let dir = [x, y, z.unwrap_or(0.0)];
    let norm = sqrt(dir.iter().take(dims).map(|c| c * c).sum());
    if !(reach.is_finite() && norm.is_finite() && norm > 0.0) {
        return None;
    }
    let mut to = [0.0_f64; 3];
    for ((t, &e), &d) in to.iter_mut().zip(&e).zip(&dir).take(dims) {
        *t = e + reach * d / norm;
    }
    if let Some(domain) = domain {
        // out of the domain no further than the side, or than the point was
        let was = [next.x / w, next.y / w];
        let (dlo, dhi) = (domain.min(), domain.max());
        for (t, (was, (lo, hi))) in to
            .iter_mut()
            .zip(was.iter().zip([(dlo.x, dhi.x), (dlo.y, dhi.y)]))
        {
            let (lo, hi) = (lo.min(*was), hi.max(*was));
            if *t < lo {
                *t = lo;
            } else if *t > hi {
                *t = hi;
            }
        }
    }
    if !to.iter().all(|c| c.is_finite()) {
        return None;
    }
    let cp = nurb.cpts_mut().get_mut(next_i)?;
    cp.x = w * to[0];
    cp.y = w * to[1];
    if z.is_some() {
        cp.z = w * to[2];
    }
    // the control point's move, in rounded interval arithmetic
    let wi = Ivl::from(w);
    let part = |a: f64, b: f64| Ivl::from(b) / wi - Ivl::from(a) / wi;
    let (dx, dy) = (part(next.x, cp.x), part(next.y, cp.y));
    let dz = if z.is_some() {
        part(next.z, cp.z)
    } else {
        Ivl::from(0.0)
    };
    let moved = (dx * dx + dy * dy + dz * dz).sqrt().hi;
    if moved.is_finite() {
        Some(moved)
    } else {
        // put the control point back: `c` unchanged
        *cp = next;
        None
    }
}

/// Not the fork's (#25966): turns the end of a piece that a split left at the singular
/// point `node` onto the branch it runs along, in 3D and in both parameter planes, and
/// returns the bound on its 3D curve's move ([`turn_end`]); `0.0` with the piece unchanged
/// where no branch is clearly its own. The piece's branch is the line of `lines`
/// (signed into the piece) nearest the chord from the node to the piece's first knot at
/// least `reach` away (its far end when none is), within 30 degrees of it and nearer it
/// than the other line. The piece is turned in all three curves or in none: `0.0`, with
/// the piece unchanged, where a turn fails.
///
/// The trace keeps one tangent at a point where it turns from one branch onto the other
/// (a branch point on the side of a domain, where the branch it came in on leaves it): the
/// tangent `n1 x n2` there, which vanishes, is the limit along neither branch. Both pieces
/// left that tangent at their ends over their last span, a hook of about `1e-5` onto the
/// branches' bisector; the edges made from them read as tangent at the vertex, and a
/// boolean joined them across it into one edge with a corner it could not fit (#25966).
#[allow(clippy::too_many_arguments)] // the piece's three curves and where they end
fn leave_along_branch(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    lines: [Vec3; 2],
    node: &TcPt,
    reach: f64,
    start: bool,
    pieces: [&mut Curve; 3],
    domains: [Extent2d; 2],
) -> Result<f64> {
    let [c3, uv1, uv2] = pieces;
    // the chord from the node along the piece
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
        return Ok(0.0);
    };
    let chord = far - node.p;
    let chord = chord - node.n * node.n.dot(chord);
    let Some((_, chord)) = chord.length_and_unit() else {
        return Ok(0.0);
    };
    let [first, second] = lines.map(|l| if l.dot(chord) < 0.0 { -l } else { l });
    let (best, other) = if first.dot(chord) >= second.dot(chord) {
        (first, second)
    } else {
        (second, first)
    };
    // within 30 degrees, and nearer than the other line
    if best.dot(chord) < 0.866_025_403_784_438_6 || best.dot(chord) <= other.dot(chord) {
        return Ok(0.0);
    }
    let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, &node.x, best)? else {
        return Ok(0.0);
    };
    let [dom1, dom2] = domains;
    let mut turned = [
        c3.clone_for_evaluation()?,
        uv1.clone_for_evaluation()?,
        uv2.clone_for_evaluation()?,
    ];
    let [t3, tuv1, tuv2] = &mut turned;
    let Some(moved) = turn_end(t3, start, best.x, best.y, Some(best.z), None) else {
        return Ok(0.0);
    };
    if turn_end(tuv1, start, du1, dv1, None, Some(dom1)).is_none()
        || turn_end(tuv2, start, du2, dv2, None, Some(dom2)).is_none()
    {
        return Ok(0.0);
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

fn at(v: &[f64], i: usize) -> Result<f64> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "sample index out of range"))
}

/// `sm_SplitCurvesAtSingularPoints`: splits every crossing or near-tangent B-spline
/// curve (and its two UV curves) where the surface normals turn parallel inside it:
/// `s(t) = |n1 x n2|` is sampled 8 times per knot span, each sharp local minimum is
/// refined by golden section, and the curve is split where `s < 1e-6`, the angle rises
/// above `1e-3` again both between the previous split (or the start) and the point and
/// after it, and the point lies more than `10 * tol_3d` from both ends. Not the fork's
/// (#19957): the split is at the singular point itself ([`singular_point`], solved in
/// `uv_domains` by the tangent tracer of model size `size`), where both pieces' 3D and UV
/// curves are made to end ([`move_end`]); a minimum where no such point solves is no
/// singular point and is not split. The fork split at the sine's minimum, which is where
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
/// as it was too.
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
) -> Result<()> {
    const SAMPLES_PER_SPAN: usize = 8;
    let golden = 0.5 * (sqrt(5.0) - 1.0);
    let mut tracer = TangentTracer::new([srf1, srf2], uv_domains, tol_3d, size);
    let reach = node_reach(tol_3d, size);

    let count = curves_3d.len();
    for ii in 0..count {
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
            // parallel to numerical precision, a true crossing on both sides, away from
            // the curve ends
            if (0.0..1.0e-6).contains(&s_star)
                && rise_before > 1.0e-3
                && rise_after > 1.0e-3
                && p.distance(start) > 10.0 * tol_3d
                && p.distance(end) > 10.0 * tol_3d
            {
                let Some(node) =
                    singular_point(k, &mut tracer, srf1, srf2, uv1, uv2, t_star, reach)?
                else {
                    continue;
                };
                splits.push((t_star, node));
                last_split_index = kk;
            }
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
            // each piece leaves the singular point along its own branch (#25966)
            let (mut lead_turn, mut tail_turn) = (0.0, 0.0);
            if let Some(lines) = branch_lines(k, &tracer, &node.x)? {
                lead_turn = leave_along_branch(
                    k,
                    &tracer,
                    lines,
                    &node,
                    reach,
                    false,
                    [&mut *c3, &mut *uv1, &mut *uv2],
                    uv_domains,
                )?;
                tail_turn = leave_along_branch(
                    k,
                    &tracer,
                    lines,
                    &node,
                    reach,
                    true,
                    [&mut tail_3, &mut tail_uv1, &mut tail_uv2],
                    uv_domains,
                )?;
            }
            // the tail carries the lead's earlier moves and its own start's
            let tail_moved =
                (Ivl::from(lead_moved) + Ivl::from(tail_move) + Ivl::from(tail_turn)).hi;
            lead_moved = (Ivl::from(lead_moved) + Ivl::from(lead_move) + Ivl::from(lead_turn)).hi;
            tails.push((tail_3, tail_uv1, tail_uv2, tail_moved));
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
        ended = ended && inside(uv1_curves.get(ii), uv2_curves.get(ii))?;
        for (_, uv1, uv2, _) in &tails {
            ended = ended && inside(Some(uv1), Some(uv2))?;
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
                .map(|(tail_3, _, _, moved)| piece_deviation(&parent_3, tail_3, deviation, *moved))
                .collect();
            Some((lead_dev, tail_devs?))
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
        if let Some(d) = deviations.get_mut(ii) {
            *d = lead_dev;
        }
        for ((tail_3, tail_uv1, tail_uv2, _), tail_dev) in tails.into_iter().zip(tail_devs) {
            curves_3d.push(tail_3);
            uv1_curves.push(tail_uv1);
            uv2_curves.push(tail_uv2);
            curve_types.push(curve_type);
            deviations.push(tail_dev);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        )
        .unwrap();
        assert_eq!(curves_3d.len(), 2);
        let (lead, tail) = (knots_of(&curves_3d[0]), knots_of(&curves_3d[1]));
        assert!((lead[lead.len() - 1] - 1.25).abs() < 1e-6, "{lead:?}");
        assert!((tail[0] - 1.25).abs() < 1e-6, "{tail:?}");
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
        use crate::math::det;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = Kernel::default();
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
        // the line at 15 degrees through the origin, moved 1.2e-5 aside, from r = 1 to r = -1
        let (d, side) = (15.0_f64.to_radians(), 1.2e-5);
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
        // a cubic with interior knots, parameter t from 0 to 2 for r from 1 to -1, on the
        // strip's saddle: x and y are affine in t and z = -xy/100 quadratic, so each control
        // point is the polar form at its three knots (the Greville abscissa for x and y)
        let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0];
        let (p0, p1) = (at(1.0), at(0.0));
        let (x1, y1) = (p1.x - p0.x, p1.y - p0.y);
        let net = |f: &dyn Fn(Vec3) -> CPoint| {
            let pw = knots
                .windows(3)
                .skip(1)
                .take(7)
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
                &Nurb::new(pw, 3, knots.clone()).unwrap(),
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
        for t in [0.3, 1.0, 1.7] {
            let p = c3.evaluate_point(&k, t).unwrap();
            for (srf, uvc) in [(&strip, &uv1), (&turned, &uv2)] {
                let q = uvc.evaluate_point(&k, t).unwrap();
                let on = srf.evaluate_point(&k, Point2::new(q.x, q.y)).unwrap();
                // on the strip exactly, within 3e-7 of the turned saddle (the line is aside)
                assert!(on.distance(p) < 1e-6, "{on:?} {p:?}");
            }
        }
        let (start, end) = (
            c3.evaluate_point(&k, 0.0).unwrap(),
            c3.evaluate_point(&k, 2.0).unwrap(),
        );
        let dom = strip.natural_uv_domain_with_nurb(&k).unwrap();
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
}
