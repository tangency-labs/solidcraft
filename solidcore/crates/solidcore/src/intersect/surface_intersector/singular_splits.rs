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
//! | `uv_hull_inside` (private)         | (solidcore's: moved UV curves in their domains) |
//! | `moved_piece_deviation` (private)  | (solidcore's: a moved piece's gap to both surfaces) |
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
//! the fork split at the minimum and left the pieces where the curve passes. A moved piece's
//! deviation is also at least the proved gap between its 3D curve and each surface's image
//! of its UV curve (`moved_piece_deviation`), and its UV curves are proved inside their
//! domains; a curve whose moved pieces cannot be is left unsplit.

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
use crate::query::curve_surface_gap::curve_uv_gap_bound;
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
/// not recorded (as for the joins of `join_through_tangent_points`, #17210). A piece moved
/// onto a singular point has the gap to both surfaces added ([`moved_piece_deviation`]).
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
/// `None`, with `c` unchanged, for a curve that is not a B-spline, has no NURB form, is
/// not clamped at both ends, or has a weight that is not finite and positive (no point of
/// the curve is then bounded by its control points); `None` too when the bound is not
/// finite, after the move (the caller then puts the parent curves back). A piece that
/// [`Curve::create_by_split_curve`] cut is clamped at both ends: its `Trim` takes it out
/// with `crv_trim`, which loads both end knots `p + 1` times.
fn move_end(c: &mut Curve, start: bool, x: f64, y: f64, z: Option<f64>) -> Option<f64> {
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

/// Not the fork's (#19957): whether every point of the UV curve `uv` lies in `domain`,
/// proved by the hull of its control points (every point of a B-spline with positive
/// weights is a convex combination of them, and the domain is a box), each coordinate's
/// quotient by its weight enclosed outward (a non-rational control point is exact).
/// [`move_end`] moves a UV curve's points by up to its move: one where the curve runs along
/// a side of the domain, with the move pointing out, may leave it although both of its ends
/// are inside. False for a curve that is not a B-spline with a NURB form or has a control
/// point that is not finite or a weight that is not positive.
fn uv_hull_inside(uv: &Curve, domain: Extent2d) -> bool {
    let CurveKind::BSpline(b) = uv.kind() else {
        return false;
    };
    let Some(nurb) = b.nurb.as_ref() else {
        return false;
    };
    let (lo, hi) = (domain.min(), domain.max());
    nurb.cpts().iter().all(|cp| {
        // a non-rational point is exact; a rational one's quotient within an ulp
        let (u, v) = if cp.w == NOW {
            (Ivl::from(cp.x), Ivl::from(cp.y))
        } else {
            let w = Ivl::from(cp.w);
            (Ivl::from(cp.x).div_ulp(w), Ivl::from(cp.y).div_ulp(w))
        };
        (cp.w == NOW || (cp.w.is_finite() && cp.w > 0.0))
            && lo.x <= u.lo
            && u.hi <= hi.x
            && lo.y <= v.lo
            && v.hi <= hi.y
    })
}

/// Not the fork's (#19957): the deviation of a piece the split moved ([`move_end`]), with
/// `uvs` its UV curves on `surfaces`: [`piece_deviation`]'s (the parent's `deviation` grown
/// by the 3D move `moved`), and at least the proved bound on `|C(t) - S(W(t))|` over the
/// piece for each surface ([`curve_uv_gap_bound`], to the caller's scale `floor`). The UV
/// curves move by their own blends, and on a surface that is not affine their image is not
/// the 3D curve's move: on `S(u, v) = (u, (1 + 24 u^2 (1 - u^2)) v, 0)` the line `(t, 0)`
/// with its start moved by `d` in v is `5.5 d / 2` from the axis at `t = 1/2`, where the 3D
/// curve moved by `d / 2`. The gap bounds the distance of the 3D curve from both surfaces,
/// so the deviation holds for both (`docs/ssi.md` section 8, item 4).
///
/// `None` (the caller puts the parents back) when `piece_deviation` has none, a UV curve
/// is not proved inside its domain in `domains` ([`uv_hull_inside`]) or a gap is not
/// enclosed.
///
/// # Errors
///
/// Those of [`curve_uv_gap_bound`].
#[allow(clippy::too_many_arguments)] // the piece's three curves, its parent and surfaces
fn moved_piece_deviation(
    k: &Kernel,
    surfaces: [&Surface; 2],
    domains: [Extent2d; 2],
    floor: f64,
    parent: &Curve,
    piece: &Curve,
    uvs: [&Curve; 2],
    deviation: f64,
    moved: f64,
) -> Result<Option<f64>> {
    let Some(mut worst) = piece_deviation(parent, piece, deviation, moved) else {
        return Ok(None);
    };
    let Some(c) = piece.b_spline_base() else {
        return Ok(None);
    };
    let ivl = piece.natural_interval();
    for ((surface, domain), uv) in surfaces.into_iter().zip(domains).zip(uvs) {
        let Some(w) = uv.b_spline_base() else {
            return Ok(None);
        };
        if !uv_hull_inside(uv, domain) {
            return Ok(None);
        }
        let range = [ivl.min(), ivl.max()];
        let Some(gap) = curve_uv_gap_bound(k, c, w, surface, range, floor)? else {
            return Ok(None);
        };
        if !gap.is_finite() {
            return Ok(None);
        }
        worst = worst.max(gap);
    }
    Ok(Some(worst))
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
/// its ends onto the singular point and of any end-span cleanup, and at least the proved
/// gap between the piece's 3D curve and each surface's image of its UV curve
/// ([`moved_piece_deviation`]); a curve with a piece whose gap is not enclosed or whose UV
/// curve is not proved inside its domain is left as it was, as is one whose first move
/// failed.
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
            let lead_move = move_end(c3, false, x, y, Some(z));
            let tail_move = move_end(&mut tail_3, true, x, y, Some(z));
            for (piece, start, (pu, pv)) in [
                (&mut *uv1, false, (u1, v1)),
                (&mut tail_uv1, true, (u1, v1)),
                (&mut *uv2, false, (u2, v2)),
                (&mut tail_uv2, true, (u2, v2)),
            ] {
                ended &= move_end(piece, start, pu, pv, None).is_some();
            }
            let (Some(lead_move), Some(tail_move)) = (lead_move, tail_move) else {
                ended = false;
                break;
            };
            // the tail carries the lead's earlier moves and its own start's
            let tail_moved = (Ivl::from(lead_moved) + Ivl::from(tail_move)).hi;
            lead_moved = (Ivl::from(lead_moved) + Ivl::from(lead_move)).hi;
            tails.push((tail_3, tail_uv1, tail_uv2, tail_moved));
        }
        let deviation = deviations
            .get(ii)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "deviations shorter than curves"))?;
        // each piece's deviation, certified against its parent (solidcore's, not the
        // fork's copy) and against both surfaces: `None` undoes this curve's splits
        let surfaces = [srf1, srf2];
        let floor = 0.01 * tol_3d;
        let lead_dev = match (curves_3d.get(ii), uv1_curves.get(ii), uv2_curves.get(ii)) {
            (Some(lead), Some(lead_uv1), Some(lead_uv2)) if ended && !tails.is_empty() => {
                moved_piece_deviation(
                    k,
                    surfaces,
                    uv_domains,
                    floor,
                    &parent_3,
                    lead,
                    [lead_uv1, lead_uv2],
                    deviation,
                    lead_moved,
                )?
            }
            _ => None,
        };
        let mut tail_devs = Some(Vec::new());
        for (tail_3, tail_uv1, tail_uv2, moved) in &tails {
            let Some(devs) = tail_devs.as_mut() else {
                break;
            };
            match moved_piece_deviation(
                k,
                surfaces,
                uv_domains,
                floor,
                &parent_3,
                tail_3,
                [tail_uv1, tail_uv2],
                deviation,
                *moved,
            )? {
                Some(dev) => devs.push(dev),
                None => tail_devs = None,
            }
        }
        // a curve none of whose cuts held, or whose first move failed after its cut (no
        // tail then), is put back too: its working copies may be cut and moved
        let (true, false, Some(lead_dev), Some(tail_devs)) =
            (ended, tails.is_empty(), lead_dev, tail_devs)
        else {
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

    /// The patch over `[0, 1] x [-1, 1]` with `x = u`, `y = g(u) v`, `z = 0`, where `gs` are
    /// the Bernstein coefficients of `g` (degree `gs.len() - 1` in `u`).
    fn fan(gs: &[f64]) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as Patch;
        let p = gs.len() - 1;
        let net = gs
            .iter()
            .enumerate()
            .map(|(i, &g)| {
                let x = i as f64 / p as f64;
                vec![CPoint::new(x, -g, 0.0, NOW), CPoint::new(x, g, 0.0, NOW)]
            })
            .collect();
        let mut u = vec![0.0; p + 1];
        u.extend(vec![1.0; p + 1]);
        let net = Patch::new(net, p, 1, u, vec![-1.0, -1.0, 1.0, 1.0]).unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&net))
    }

    /// The largest distance, at 2001 parameters of the 3D curve `c3` over `[0, 1]`, between
    /// it and `srf`'s image of its UV curve `uv`.
    fn image_gap(k: &Kernel, srf: &Surface, c3: &Curve, uv: &Curve) -> f64 {
        (0..=2000)
            .map(|j| {
                let t = f64::from(j) / 2000.0;
                let q = uv.evaluate_point(k, t).unwrap();
                let on = srf.evaluate_point(k, Point2::new(q.x, q.y)).unwrap();
                on.distance(c3.evaluate_point(k, t).unwrap())
            })
            .fold(0.0_f64, f64::max)
    }

    /// A moved piece's deviation covers its UV curves' image, not only its 3D move. On
    /// `S(u, v) = (u, (1 + 24 u^2 (1 - u^2)) v, 0)` (`g` has the Bernstein coefficients 1, 1,
    /// 5, 13, 1 and `g(1/2) = 5.5`) and on the plane `(u, v, 0)`, the line `C(t) = (t, 0, 0)`
    /// with UV curves `(t, 0)` has its start moved by `d` along y, and in v, as a split onto
    /// a singular point there would move it. The 3D curve is then `d (1 - t)` from the axis,
    /// and the first surface's image of the UV curve `g(t) d (1 - t)`: 2.25 d from the curve at
    /// `t = 1/2`, where the move is d/2. The deviation was the 3D move, d.
    #[test]
    fn a_moved_piece_s_deviation_covers_its_uv_curves_image() {
        let k = Kernel::default();
        let (bent, flat) = (fan(&[1.0, 1.0, 5.0, 13.0, 1.0]), fan(&[1.0, 1.0]));
        let mid = bent.evaluate_point(&k, Point2::new(0.5, 1.0)).unwrap();
        assert!((mid.y - 5.5).abs() < 1e-12, "{mid:?}");
        let line = |dim| {
            spline(
                dim,
                1,
                &[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)],
                &[],
                vec![0.0, 0.0, 1.0, 1.0],
            )
        };
        let parent = line(3);
        let (mut c3, mut uv1, mut uv2) = (line(3), line(2), line(2));
        let d = 1e-5;
        let moved = move_end(&mut c3, true, 0.0, d, Some(0.0)).unwrap();
        for uv in [&mut uv1, &mut uv2] {
            move_end(uv, true, 0.0, d, None).unwrap();
        }
        let gap = image_gap(&k, &bent, &c3, &uv1);
        assert!(gap >= 2.25 * d * (1.0 - 1e-9), "{gap}");
        // the plane's image is the 3D curve
        assert!(image_gap(&k, &flat, &c3, &uv2) < 1e-15);
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let dev = moved_piece_deviation(
            &k,
            [&bent, &flat],
            [dom; 2],
            1e-8,
            &parent,
            &c3,
            [&uv1, &uv2],
            0.0,
            moved,
        )
        .unwrap()
        .unwrap();
        assert!(
            dev >= gap && dev <= 1.1 * gap,
            "{dev} against the gap {gap}"
        );
    }

    /// A moved UV curve has to stay in its domain. The parabola with the control points `(0,
    /// 0.999)`, `(0.5, 1)` and `(1, 1)` lies in `[0, 1] x [-1, 1]`, and its start moved
    /// onto `(0, 1)`, a point of the domain, moves its middle control point by 0.0005 in v: the
    /// curve is then `v = 1 + 0.001 t (1 - t)`, out of the domain between its ends. The 3D
    /// curve is the same on the plane `(u, v, 0)`, so its gap is nought; the piece is refused
    /// for the domain alone.
    #[test]
    fn a_moved_uv_curve_that_leaves_its_domain_is_refused() {
        let k = Kernel::default();
        let flat = fan(&[1.0, 1.0]);
        let pts = [(0.0, 0.999, 0.0), (0.5, 1.0, 0.0), (1.0, 1.0, 0.0)];
        let quad = |dim| spline(dim, 2, &pts, &[], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let dom = Extent2d::from_bounds(0.0, -1.0, 1.0, 1.0);
        let parent = quad(3);
        let (mut c3, mut uv) = (quad(3), quad(2));
        assert!(uv_hull_inside(&uv, dom));
        let moved = move_end(&mut c3, true, 0.0, 1.0, Some(0.0)).unwrap();
        move_end(&mut uv, true, 0.0, 1.0, None).unwrap();
        let mid = uv.evaluate_point(&k, 0.5).unwrap();
        assert!(mid.y > 1.0 + 2e-4, "{mid:?}");
        assert!(!uv_hull_inside(&uv, dom));
        let dev = moved_piece_deviation(
            &k,
            [&flat, &flat],
            [dom; 2],
            1e-8,
            &parent,
            &c3,
            [&uv, &uv],
            0.0,
            moved,
        )
        .unwrap();
        assert_eq!(dev, None);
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
        assert_eq!(move_end(&mut lead, false, 0.5, 0.5, Some(0.0)), None);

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
