//! Not upstream: the boundary fix-ups as they were before a trace had to be proved inside the
//! domain (#35013), for the second trace of a curve the proof refuses.
//!
//! The proof of [`super::fix_boundary_curves_bounded`] keeps a short trim curve smooth beside a
//! boundary, but not every trace can be proved: an offset has no speed bound over a box that
//! reaches its net's end, and a loose edge of an imported part leaves its face by more than the
//! drop's tolerance allows. Those parts were built with these fix-ups, so a refused trace is made
//! again with them ([`TraceOptions::before`](super::super::p3::TraceOptions)).

use super::super::p1::{OP_FIX_CURVES, RUNS_ALONG};
use super::{
    coord, end_bend, polygon_bound, span_of, turn_through, turns_more, uneven_widening, with_coord,
    Axis, Extent2d, IntersectFailure, Kernel, MoveBound, Point3, Result, SolidError, OP,
};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::b_spline_curve::p3::COSINE_TOL;

/// Keeps the piecewise cubic Bezier UV curve of `ctrl_poly` (knot points at every
/// third point) inside `uv_domain` (`sm_FixBoundaryCurves`): knot points outside are
/// snapped to the boundary; the neighbours of an interior knot point exactly on a
/// boundary move onto it; the inner neighbour of an end
/// point on a boundary is clamped into the domain. Returns whether a boundary
/// adjustment was made (`rbFixBCChange` is only ever set); fewer than four points
/// change nothing.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for `3k` points (`k >= 2`), which upstream reads past
/// (see the module notes).
pub(in crate::intersect::surface_drop_lib) fn fix_boundary_curves(
    ctrl_poly: &mut [Point3],
    uv_domain: &Extent2d,
    uv_tol_x: f64,
    uv_tol_y: f64,
) -> Result<bool> {
    let num_pts = ctrl_poly.len();

    // curve is expected to have at least one piecewise cubic segment
    if num_pts < 4 {
        return Ok(false);
    }

    // span count
    let num_spans = num_pts / 3;
    if 3 * num_spans >= num_pts {
        return Err(SolidError::invalid_input(
            OP_FIX_CURVES,
            "control polygon of 3k points reads past its end",
        ));
    }

    let u0 = uv_domain.min().x;
    let v0 = uv_domain.min().y;
    let u1 = uv_domain.max().x;
    let v1 = uv_domain.max().y;
    let u_ivl = uv_domain.u_interval();
    let v_ivl = uv_domain.v_interval();

    let bad = || SolidError::invalid_input(OP_FIX_CURVES, "control point index");
    let mut changed = false;

    // for every curve knot
    for ii in 0..=num_spans {
        let this_pt = 3 * ii;
        let mut knot = *ctrl_poly.get(this_pt).ok_or_else(bad)?;

        // snap KnotPts outside of domain to domain boundary
        if knot.x < u0 {
            knot.x = u0;
        }
        if knot.x > u1 {
            knot.x = u1;
        }
        if knot.y < v0 {
            knot.y = v0;
        }
        if knot.y > v1 {
            knot.y = v1;
        }
        *ctrl_poly.get_mut(this_pt).ok_or_else(bad)? = knot;

        // when interior KnotPoint is on (or within tolerance of) a boundary and the
        // curve runs along it - move adjacent points to the bdry. A curve that
        // passes mostly across the boundary keeps its tangent there: flattening
        // it would turn the curve back on itself in a cusp.
        if ii > 0 && ii < num_spans {
            let (prev, next) = (this_pt - 1, this_pt + 1);
            let (p, n) = (
                *ctrl_poly.get(prev).ok_or_else(bad)?,
                *ctrl_poly.get(next).ok_or_else(bad)?,
            );
            // How far a neighbour lies across the boundary compared with along it.
            let slope = |across: f64, along: f64| across.abs() <= RUNS_ALONG * along.abs();
            let along_u = slope(p.x - knot.x, p.y - knot.y) && slope(n.x - knot.x, n.y - knot.y);
            let along_v = slope(p.y - knot.y, p.x - knot.x) && slope(n.y - knot.y, n.x - knot.x);
            // Only a knot inside the tolerance band is considered, as upstream: with a
            // zero or negative tolerance nothing is moved.
            if (knot.x < u0 + uv_tol_x || knot.x > u1 - uv_tol_x)
                && ((knot.x == u0 || knot.x == u1) || along_u)
            {
                ctrl_poly.get_mut(prev).ok_or_else(bad)?.x = knot.x;
                ctrl_poly.get_mut(next).ok_or_else(bad)?.x = knot.x;
                changed = true;
            }
            if (knot.y < v0 + uv_tol_y || knot.y > v1 - uv_tol_y)
                && ((knot.y == v0 || knot.y == v1) || along_v)
            {
                ctrl_poly.get_mut(prev).ok_or_else(bad)?.y = knot.y;
                ctrl_poly.get_mut(next).ok_or_else(bad)?.y = knot.y;
                changed = true;
            }
        }

        if ii == 0 {
            // make sure its neighbour is in/on the boundary so the start 1stDeriv
            // does not go out of the domain
            let next = ctrl_poly.get_mut(this_pt + 1).ok_or_else(bad)?;
            if knot.x < u0 + uv_tol_x || knot.x > u1 - uv_tol_x {
                next.x = u_ivl.clamp_value(next.x);
                changed = true;
            }
            if knot.y < v0 + uv_tol_y || knot.y > v1 - uv_tol_y {
                next.y = v_ivl.clamp_value(next.y);
                changed = true;
            }
        } else if ii == num_spans {
            // make sure its neighbour is in/on the boundary so the end -1stDeriv
            // does not go out of the domain
            let prev = ctrl_poly.get_mut(this_pt - 1).ok_or_else(bad)?;
            if knot.x < u0 + uv_tol_x || knot.x > u1 - uv_tol_x {
                prev.x = u_ivl.clamp_value(prev.x);
                changed = true;
            }
            if knot.y < v0 + uv_tol_y || knot.y > v1 - uv_tol_y {
                prev.y = v_ivl.clamp_value(prev.y);
                changed = true;
            }
        }
    }

    Ok(changed)
}

/// [`super::p1::fix_boundary_curves`] with every move bounded as the module docs say;
/// `knots` are the breakpoints (one per knot point of the polygon). Returns whether a
/// boundary adjustment was made (set where upstream sets it).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a polygon of `3k` points (as
/// [`super::p1::fix_boundary_curves`]) or a breakpoint count other than its knot points';
/// an intersection failure where the curve is refused (a number not finite, or a span's
/// move not proved within the budget; [`MoveBound::refused`] is then set);
/// [`SolidError::Cancelled`] when the kernel's cancel token fires (polled between spans and
/// before each enclosure).
pub(in crate::intersect::surface_drop_lib) fn fix_boundary_curves_bounded(
    k: &Kernel,
    ctrl_poly: &mut [Point3],
    knots: &[f64],
    uv_domain: &Extent2d,
    uv_tol_x: f64,
    uv_tol_y: f64,
    bound: &MoveBound,
) -> Result<bool> {
    let num_pts = ctrl_poly.len();
    if num_pts < 4 {
        return Ok(false);
    }
    let num_spans = num_pts / 3;
    if 3 * num_spans >= num_pts {
        return Err(SolidError::invalid_input(
            OP,
            "control polygon of 3k points reads past its end",
        ));
    }
    if knots.len() != num_spans + 1 {
        return Err(SolidError::invalid_input(
            OP,
            "a breakpoint count other than the polygon's knot points",
        ));
    }
    let refuse = |cause: IntersectFailure| {
        bound.refused.set(true);
        SolidError::intersect(OP, cause)
    };
    let (dlo, dhi) = (uv_domain.min(), uv_domain.max());
    if !(dlo.x <= dhi.x && dlo.y <= dhi.y) {
        // the caller's domain (rule 9)
        return Err(refuse(IntersectFailure::EmptyDomain));
    }
    if ctrl_poly
        .iter()
        .any(|p| !(p.x.is_finite() && p.y.is_finite()))
    {
        // the caller's polygon (rule 9)
        return Err(refuse(IntersectFailure::NotFinite));
    }
    let bad = || SolidError::invalid_input(OP, "control point index");
    let (lo, hi) = (uv_domain.min(), uv_domain.max());
    let traced = ctrl_poly.to_vec();

    // 0. upstream's fix-up, kept where every span it moved is proved within the budget, or
    // proved at all where the trace already left the tolerance (a negative budget), and it
    // does not flatten a strictly monotone in-domain crossing at an interior knot into an
    // S-bend; the largest of those bounds is counted (module docs)
    let mut upstream = traced.clone();
    let upstream_changed = fix_boundary_curves(&mut upstream, uv_domain, uv_tol_x, uv_tol_y)?;
    let limit = if bound.proved_span.get() {
        bound.budget.max(0.0)
    } else if bound.budget < 0.0 {
        f64::INFINITY
    } else {
        bound.budget
    };
    if !flattens_monotone_crossing(&traced, &upstream, uv_domain, (uv_tol_x, uv_tol_y)) {
        if let Some(spent) = polygon_bound(k, bound, &traced, &upstream, uv_domain, limit)? {
            for (p, q) in ctrl_poly.iter_mut().zip(upstream) {
                *p = q;
            }
            bound.spent.set(bound.spent.get().max(spent));
            return Ok(upstream_changed);
        }
    }

    let mut changed = false;

    // 1. upstream's knot snaps and end clamps
    for ii in 0..=num_spans {
        let this_pt = 3 * ii;
        let knot = {
            let k = ctrl_poly.get_mut(this_pt).ok_or_else(bad)?;
            k.x = uv_domain.u_interval().clamp_value(k.x);
            k.y = uv_domain.v_interval().clamp_value(k.y);
            *k
        };
        if ii == 0 || ii == num_spans {
            let n = if ii == 0 { this_pt + 1 } else { this_pt - 1 };
            let next = ctrl_poly.get_mut(n).ok_or_else(bad)?;
            if knot.x < lo.x + uv_tol_x || knot.x > hi.x - uv_tol_x {
                next.x = uv_domain.u_interval().clamp_value(next.x);
                changed = true;
            }
            if knot.y < lo.y + uv_tol_y || knot.y > hi.y - uv_tol_y {
                next.y = uv_domain.v_interval().clamp_value(next.y);
                changed = true;
            }
        }
    }

    // 2.-4. the interior knot points on a boundary
    for ii in 1..num_spans {
        let knot = *ctrl_poly.get(3 * ii).ok_or_else(bad)?;
        let (h_prev, h_next) = match (knots.get(ii - 1), knots.get(ii), knots.get(ii + 1)) {
            (Some(a), Some(b), Some(c)) => (b - a, c - b),
            _ => return Err(bad()),
        };
        for (axis, l, h, tol) in [
            (Axis::U, lo.x, hi.x, uv_tol_x),
            (Axis::V, lo.y, hi.y, uv_tol_y),
        ] {
            let kc = coord(knot, axis);
            if !(kc < l + tol || kc > h - tol) {
                continue;
            }
            // upstream sets the flag whenever the knot is on a boundary
            changed = true;
            fix_interior(
                k,
                ctrl_poly,
                &traced,
                ii,
                axis,
                (l, h),
                (h_prev, h_next),
                uv_domain,
                (uv_tol_x, uv_tol_y),
                bound,
            )?;
        }
    }

    // 5. every control point into the domain
    for p in ctrl_poly.iter_mut() {
        let (x, y) = (
            uv_domain.u_interval().clamp_value(p.x),
            uv_domain.v_interval().clamp_value(p.y),
        );
        if x != p.x || y != p.y {
            p.x = x;
            p.y = y;
            changed = true;
        }
    }

    // 6. the total move of every span, against the traced polygon
    let Some(spent) = polygon_bound(k, bound, &traced, ctrl_poly, uv_domain, bound.budget)? else {
        // a measured refusal: the move does not fit what is left of the tolerance
        return Err(refuse(IntersectFailure::MoveNotProved {
            budget: bound.budget,
        }));
    };
    bound.spent.set(bound.spent.get().max(spent));
    Ok(changed)
}

/// Whether flattening both neighbours of interior knot `k_pt` (`prev_span = [_, _, a_pt, k_pt]`,
/// `next_span = [k_pt, b_pt, _, _]`) onto `k_pt`'s coordinate along `axis` would bend a strictly
/// monotone in-domain crossing into a cusp-scale curve.
///
/// Moving `a_pt` onto `k_pt` across `axis` adds `6 * |kc - a|` to the previous cubic span's
/// second derivative at the knot, inducing a curvature radius of `3 * da_along^2 / (2 * |kc - a|)`
/// (and symmetrically `3 * db_along^2 / (2 * |b - kc|)` on the next span). A crossing whose
/// induced radius falls below `1e-4` of the along-axis domain extent (Test #13's cusp scale)
/// is kept from flattening; gentle isolines and sub-tolerance numerical drift are not.
///
/// Test #13 measures that radius on the surface, not in (u, v): a move across of `c` is
/// `L_across c` there and a step along of `d` is `L_along d` (`L` the parameter's speed), so
/// the induced radius is `L_along^2 / L_across` times the one in (u, v) and the cusp scale
/// `L_along` times. Where the surface is faster across the knot's coordinate than along it the
/// (u, v) estimate overstates the radius by `L_across / L_along`, which the drop's UV
/// tolerances give: `uv_tol = approx_tol_3d / (L + 1)` per parameter, so `ratio` is
/// `uv_tol_along / uv_tol_across`. The cusp scale is widened by that ratio only on a strongly
/// uneven surface ([`uneven_widening`]); everywhere else the (u, v) estimate stands as upstream.
///
/// On such a surface a knot where one side already lies on the knot's coordinate (`a == kc` or
/// `b == kc`: a span that arrives along the boundary, its tangent across zeroed by
/// [`super::p1::DropPt::fix_boundary_tangents`]) and the other side crosses away from it does
/// not turn back either: that is the corner the drop puts on a C0 knot line of the surface,
/// where the span leaving the line takes the other side's tangent. Only the crossing side can
/// then induce the radius.
fn flattening_would_cusp(
    prev_span: [Point3; 4],
    next_span: [Point3; 4],
    axis: Axis,
    dom: &Extent2d,
    (uv_tol_x, uv_tol_y): (f64, f64),
) -> bool {
    let (lo, hi) = (dom.min(), dom.max());
    let (l, h, along_axis, along_dom) = match axis {
        Axis::U => (lo.x, hi.x, Axis::V, hi.y - lo.y),
        Axis::V => (lo.y, hi.y, Axis::U, hi.x - lo.x),
    };
    if !(along_dom.is_finite() && along_dom > 0.0) {
        return false;
    }
    let [_, _, a_pt, k_pt] = prev_span;
    let [_, b_pt, _, _] = next_span;
    let (a, kc, b) = (coord(a_pt, axis), coord(k_pt, axis), coord(b_pt, axis));
    let widen = match axis {
        Axis::U => uneven_widening(uv_tol_y, uv_tol_x),
        Axis::V => uneven_widening(uv_tol_x, uv_tol_y),
    };
    // A flat side (`a == kc` or `b == kc`) counts as not turning back only on a strongly
    // uneven surface (the corner below); elsewhere the crossing must be strict, as upstream.
    let turn = (kc - a) * (b - kc);
    let not_turning_back = if widen.is_some() {
        turn >= 0.0
    } else {
        turn > 0.0
    };
    let monotone_in_domain =
        l < kc && kc < h && l <= a && a <= h && l <= b && b <= h && not_turning_back;
    if !monotone_in_domain {
        return false;
    }
    let cusp_scale = along_dom * 1e-4 * widen.unwrap_or(1.0);
    let da_along = (coord(k_pt, along_axis) - coord(a_pt, along_axis)).abs();
    let db_along = (coord(b_pt, along_axis) - coord(k_pt, along_axis)).abs();
    let a_move = (kc - a).abs();
    let b_move = (b - kc).abs();
    3.0 * da_along * da_along < 2.0 * a_move * cusp_scale
        || 3.0 * db_along * db_along < 2.0 * b_move * cusp_scale
}

/// Whether `moved` flattened at least one interior knot of `traced` where doing so would bend a
/// strictly monotone in-domain crossing into a cusp-scale curve ([`flattening_would_cusp`]).
fn flattens_monotone_crossing(
    traced: &[Point3],
    moved: &[Point3],
    dom: &Extent2d,
    uv_tol: (f64, f64),
) -> bool {
    let num_spans = traced.len() / 3;
    for ii in 1..num_spans {
        let idx = 3 * ii;
        let (Some(prev_span), Some(next_span)) = (span_of(traced, ii - 1), span_of(traced, ii))
        else {
            continue;
        };
        let (Some(&ma), Some(&mk), Some(&mb)) =
            (moved.get(idx - 1), moved.get(idx), moved.get(idx + 1))
        else {
            continue;
        };
        for axis in [Axis::U, Axis::V] {
            if flattening_would_cusp(prev_span, next_span, axis, dom, uv_tol)
                && (coord(ma, axis) == coord(mk, axis) || coord(mb, axis) == coord(mk, axis))
            {
                return true;
            }
        }
    }
    false
}

/// The moves of the neighbours of interior knot point `ii` across one boundary (module
/// docs, steps 2 to 4), each tried against the span as traced (`traced`).
#[allow(clippy::too_many_arguments)] // one knot's geometry, the domain and the bound
fn fix_interior(
    k: &Kernel,
    ctrl_poly: &mut [Point3],
    traced: &[Point3],
    ii: usize,
    axis: Axis,
    (l, h): (f64, f64),
    (h_prev, h_next): (f64, f64),
    dom: &Extent2d,
    uv_tol: (f64, f64),
    bound: &MoveBound,
) -> Result<()> {
    let bad = || SolidError::invalid_input(OP, "control point index");
    let this_pt = 3 * ii;
    let (Some(prev_span), Some(next_span)) = (span_of(ctrl_poly, ii - 1), span_of(ctrl_poly, ii))
    else {
        return Err(bad());
    };
    let (Some(old_prev), Some(old_next)) = (span_of(traced, ii - 1), span_of(traced, ii)) else {
        return Err(bad());
    };
    let [_, _, a_pt, k_pt] = prev_span;
    let [_, b_pt, _, _] = next_span;
    let (kc, a, b) = (coord(k_pt, axis), coord(a_pt, axis), coord(b_pt, axis));
    let set = |poly: &mut [Point3], i: usize, c: f64| -> Result<()> {
        let p = poly.get_mut(i).ok_or_else(bad)?;
        *p = with_coord(*p, axis, c);
        Ok(())
    };
    // the bound of a span moved to `new`, if it fits (the cancel token polled first)
    let fits = |old: [Point3; 4], new: [Point3; 4]| -> Result<Option<f64>> {
        k.check_cancelled(OP)?;
        bound.span_bound_within(k, old, new, dom, bound.budget)
    };
    let with = |span: [Point3; 4], j: usize, c: f64| {
        let mut out = span;
        if let Some(p) = out.get_mut(j) {
            *p = with_coord(*p, axis, c);
        }
        out
    };

    // 2. upstream's move: both neighbours onto the knot's coordinate, except where doing so
    // would bend a strictly monotone in-domain crossing into a cusp-scale curve
    let cusp = flattening_would_cusp(prev_span, next_span, axis, dom, uv_tol);
    if !cusp {
        let flat_a = fits(old_prev, with(prev_span, 2, kc))?;
        let flat_b = fits(old_next, with(next_span, 1, kc))?;
        if flat_a.is_some() && flat_b.is_some() {
            set(ctrl_poly, this_pt - 1, kc)?;
            set(ctrl_poly, this_pt + 1, kc)?;
            return Ok(());
        }
    }

    // A cusp with one side on the knot's coordinate is a corner: a span along the boundary
    // meets one crossing away from it. Collinear through the knot would put the crossing side
    // on the coordinate (step 2's flattening) or tilt the side along the boundary onto the
    // crossing's slope, so the corner stays as traced.
    let uneven = match axis {
        Axis::U => uneven_widening(uv_tol.1, uv_tol.0),
        Axis::V => uneven_widening(uv_tol.0, uv_tol.1),
    }
    .is_some();
    if cusp && uneven && (a == kc || b == kc) {
        return Ok(());
    }

    // 3. collinear through the knot again, C1 with the knots' spacing
    if !(h_prev > 0.0 && h_next > 0.0 && h_prev.is_finite() && h_next.is_finite()) {
        return Ok(());
    }
    let inside = |c: f64| c.is_finite() && l <= c && c <= h;
    let new_b = kc + (kc - a) * (h_next / h_prev);
    let new_a = kc - (b - kc) * (h_prev / h_next);
    // the spacing is the polygon's own only where it is C1 at the knot: a move that would
    // make it turn more through the knot than it does is not one towards collinearity
    let now = turn_through(a_pt, k_pt, b_pt);
    let move_b = if inside(new_b)
        && inside(a)
        && !turns_more(turn_through(a_pt, k_pt, with_coord(b_pt, axis, new_b)), now)
    {
        fits(old_next, with(next_span, 1, new_b))?
    } else {
        None
    };
    let move_a = if inside(new_a)
        && inside(b)
        && !turns_more(turn_through(with_coord(a_pt, axis, new_a), k_pt, b_pt), now)
    {
        fits(old_prev, with(prev_span, 2, new_a))?
    } else {
        None
    };
    match (move_a, move_b) {
        (Some(ca), Some(cb)) if ca < cb => {
            set(ctrl_poly, this_pt - 1, new_a)?;
        }
        (_, Some(_)) => set(ctrl_poly, this_pt + 1, new_b)?,
        (Some(_), None) => set(ctrl_poly, this_pt - 1, new_a)?,
        // 4. nothing fits: no move for the collinearity
        (None, None) => {}
    }
    Ok(())
}

/// At how many interior knots a dropped curve turns by more than the kernel's check of a trim
/// allows, and at how many it bends tighter than the cusp scale of the fix-ups (Test #13).
pub(in crate::intersect::surface_drop_lib) fn bad_bends(
    curve: &BSplineCurve,
    dom: &Extent2d,
) -> (usize, usize) {
    let Ok((polygon, _)) = curve.control_polygon() else {
        return (0, 0);
    };
    let tight = |end: [Point3; 3]| end_bend(end, dom, (1.0, 1.0)) > 1.0;
    let (mut kinks, mut bends) = (0, 0);
    for w in polygon.windows(5).skip(1).step_by(3) {
        let &[prev, a, k, b, next] = w else {
            continue;
        };
        let (sin, cos) = turn_through(a, k, b);
        kinks += usize::from(cos < COSINE_TOL * (sin * sin + cos * cos).sqrt());
        bends += usize::from(tight([k, a, prev]) || tight([k, b, next]));
    }
    (kinks, bends)
}
