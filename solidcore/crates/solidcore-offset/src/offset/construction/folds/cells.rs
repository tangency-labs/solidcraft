//! S4 distance certificates for cells of one split offset face.
//!
//! Upstream: none (solidcore-native).
//! A retained box is covered by interval enclosures of the offset definition. The
//! distance to any closed set is 1-Lipschitz: a certified lower distance at the
//! centre minus the enclosure radius bounds every point of the box. The original
//! surface's UV box contains its trims, so using it can only lower that distance.
//! Discard witnesses must additionally be classified against both faces' trims by
//! the caller. No sampled distance is ever sufficient to retain a cell.
//!
//! Deviations: at most 2^22 visited boxes and 64 bisections per branch; past either
//! budget, or for unsupported definitions, the cell remains uncertified.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{as_b_spline, offset_taylor, Nurbs};
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::mass::enclosure::partials_over;
use crate::query::api_queries::surface_closest_point;
use crate::query::distance_bound::BezierPatches;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "offset::construction::folds::cells";
const MAX_BOXES: usize = 1 << 22;
const MAX_DEPTH: usize = 64;

/// A whole-cell certificate, a point that disproves the wall, or no proof.
#[derive(Debug, Clone)]
pub enum CellDecision {
    /// Every point of the box is at least the requested wall minus tolerance away.
    Keep,
    /// An upper distance below the threshold; both parameters still need trim tests.
    DiscardWitness {
        /// Parameters of the witness on the offset cell.
        offset_uv: Point2,
        /// Parameters of a point on the original surface.
        original_uv: Point2,
    },
    /// No geometry may be extracted from this decision.
    Uncertified,
}

/// Classify a split offset cell, conservatively covering its entire UV bounding box.
/// A discard witness is not a whole-cell distance certificate: the caller may
/// discard the connected cell only after verifying membership of both witnesses.
///
/// # Errors
/// Invalid sizes, cancellation and errors from the existing enclosure/solve code.
/// Unsupported definitions and exhausted proof budgets return `Uncertified`.
pub fn classify_cell(
    kernel: &Kernel,
    original: &Surface,
    original_domain: &Extent2d,
    offset: &Surface,
    cell: &Extent2d,
    thickness: f64,
    tolerance: f64,
) -> Result<CellDecision> {
    if !thickness.is_finite()
        || !tolerance.is_finite()
        || tolerance <= 0.0
        || thickness <= tolerance
    {
        return Err(SolidError::invalid_input(
            OP,
            "cell classification needs a wall greater than its positive tolerance",
        ));
    }
    for domain in [original_domain, cell] {
        if ![domain.min.x, domain.min.y, domain.max.x, domain.max.y]
            .iter()
            .all(|v| v.is_finite())
            || domain.min.x > domain.max.x
            || domain.min.y > domain.max.y
        {
            return Err(SolidError::invalid_input(
                OP,
                "cell classification needs finite ordered parameter domains",
            ));
        }
    }
    let SurfaceKind::OffsetSurface(definition) = offset.kind() else {
        return Ok(CellDecision::Uncertified);
    };
    if !definition.offset_distance().is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "offset distance is not finite",
        ));
    }
    let base = definition.base_surface();
    if base.procedural_definition().is_some() || original.procedural_definition().is_some() {
        return Ok(CellDecision::Uncertified);
    }
    let Some(base) = as_b_spline(kernel, base)? else {
        return Ok(CellDecision::Uncertified);
    };
    let net = Nurbs::of(&base)?;
    let Some(source_spline) = as_b_spline(kernel, original)? else {
        return Ok(CellDecision::Uncertified);
    };
    let source_net = Nurbs::of(&source_spline)?;
    let source = BezierPatches::of(kernel, original)?;
    let target = (Ivl::from(thickness) - Ivl::from(tolerance)).hi;
    let mut middle = cell.mid();
    // An exact Cartesian extrusion is a product with a straight interval. Its
    // perpendicular offset and its distance to the infinite product are invariant
    // along that axis. A section at an original-domain v is therefore a lower bound
    // for every translated cell point, even where the original face ends or is cut.
    let extrusion = cartesian_extrusion(&net)
        && net.pw == source_net.pw
        && net.u == source_net.u
        && net.v == source_net.v
        && net.p == source_net.p
        && net.q == source_net.q
        && net.nu == source_net.nu
        && net.nv == source_net.nv;
    if extrusion {
        middle.y = original_domain.mid().y;
    }
    let Some((&umin, &umax)) = net.u.get(net.p).zip(net.u.get(net.nu)) else {
        return Ok(CellDecision::Uncertified);
    };
    if cell.min.x < umin
        || cell.max.x > umax
        || original_domain.min.x < umin
        || original_domain.max.x > umax
    {
        return Ok(CellDecision::Uncertified);
    }
    // The proof below encloses the stored base definition, not a lazy
    // extrapolation selected outside its natural domain. Even a product sheet
    // must stay on that definition throughout the classified cell.
    let Some((&vmin, &vmax)) = net.v.get(net.q).zip(net.v.get(net.nv)) else {
        return Ok(CellDecision::Uncertified);
    };
    if cell.min.y < vmin
        || cell.max.y > vmax
        || original_domain.min.y < vmin
        || original_domain.max.y > vmax
    {
        return Ok(CellDecision::Uncertified);
    }
    let point = offset.evaluate_point(kernel, middle)?;
    let near = surface_closest_point(kernel, original, point)?;
    let upper = length(V3 {
        x: Ivl::from(point.x) - Ivl::from(near.closest.point.x),
        y: Ivl::from(point.y) - Ivl::from(near.closest.point.y),
        z: Ivl::from(point.z) - Ivl::from(near.closest.point.z),
    })
    .hi;
    // Re-evaluate the candidate in interval arithmetic. The projection's reported
    // residual is not a certificate; only an enclosed point of the source is.
    if upper < target {
        if let Some(&found) = near.uvs.first() {
            let witness = cell.mid();
            let uv = if extrusion {
                Point2::new(found.x, found.y + (witness.y - middle.y))
            } else {
                found
            };
            if uv.x < original_domain.min.x
                || uv.x > original_domain.max.x
                || uv.y < original_domain.min.y
                || uv.y > original_domain.max.y
            {
                return Ok(CellDecision::Uncertified);
            }
            if let Some(pf) = partials_over(&source_net, Ivl::from(uv.x), Ivl::from(uv.y), 0)? {
                let p = pf.at(0, 0);
                let Some(qf) = partials_over(&net, Ivl::from(witness.x), Ivl::from(witness.y), 1)?
                else {
                    return Ok(CellDecision::Uncertified);
                };
                let values = offset_taylor(&qf, Ivl::from(definition.offset_distance()), 0)?;
                let Some(q) = values.first() else {
                    return Ok(CellDecision::Uncertified);
                };
                let bound = length(V3 {
                    x: q.x - p.x,
                    y: q.y - p.y,
                    z: q.z - p.z,
                })
                .hi;
                if bound < (Ivl::from(thickness) - Ivl::from(tolerance)).lo {
                    return Ok(CellDecision::DiscardWitness {
                        offset_uv: witness,
                        original_uv: uv,
                    });
                }
            }
        }
    }
    if extrusion {
        return Ok(
            if certify_extrusion(
                kernel,
                &net,
                cell,
                original_domain,
                definition.offset_distance(),
                target,
            )? {
                CellDecision::Keep
            } else {
                CellDecision::Uncertified
            },
        );
    }
    let mut stack = vec![(cell.min.x, cell.max.x, cell.min.y, cell.max.y, 0)];
    let mut visited = 0;
    while let Some((ua, ub, va, vb, depth)) = stack.pop() {
        kernel.check_cancelled(OP)?;
        visited += 1;
        if visited > MAX_BOXES || depth > MAX_DEPTH {
            return Ok(CellDecision::Uncertified);
        }
        let vm = va + (vb - va) * 0.5;
        let uv = Point2::new(ua + (ub - ua) * 0.5, vm);
        let v = Ivl::new(va, vb);
        let centre = offset.evaluate_point(kernel, uv)?;
        let radius = match partials_over(&net, Ivl::new(ua, ub), v, 1)? {
            Some(pf) => match offset_taylor(&pf, Ivl::from(definition.offset_distance()), 0) {
                Ok(values) => values.first().map_or(f64::INFINITY, |p| {
                    length(V3 {
                        x: p.x - Ivl::from(centre.x),
                        y: p.y - Ivl::from(centre.y),
                        z: p.z - Ivl::from(centre.z),
                    })
                    .hi
                }),
                Err(error) if error.is_unported_or_cancelled() || error.is_defect() => {
                    return Err(error)
                }
                Err(_) => f64::INFINITY,
            },
            None => f64::INFINITY,
        };
        if radius.is_finite() && radius < tolerance * 0.5 {
            let wanted = (Ivl::from(target) + Ivl::from(radius)).hi;
            // One box can split thousands of patches: each counts as work.
            let lower = source.distance_lower_bound_with_poll(
                Some(original_domain),
                centre,
                wanted,
                || kernel.check_cancelled(OP),
            )?;
            if (Ivl::from(lower) - Ivl::from(radius)).lo >= target {
                continue;
            }
        }
        if depth == MAX_DEPTH {
            return Ok(CellDecision::Uncertified);
        }
        // Deterministic longest-side bisection of the general surface box.
        if ub - ua >= vb - va {
            let mid = ua + (ub - ua) * 0.5;
            if mid <= ua || mid >= ub {
                return Ok(CellDecision::Uncertified);
            }
            stack.push((mid, ub, va, vb, depth + 1));
            stack.push((ua, mid, va, vb, depth + 1));
        } else {
            let mid = va + (vb - va) * 0.5;
            if mid <= va || mid >= vb {
                return Ok(CellDecision::Uncertified);
            }
            stack.push((ua, ub, mid, vb, depth + 1));
            stack.push((ua, ub, va, mid, depth + 1));
        }
    }
    Ok(CellDecision::Keep)
}

fn length(p: V3<Ivl>) -> Ivl {
    (p.x.square() + p.y.square() + p.z.square()).sqrt()
}

fn cartesian_extrusion(net: &Nurbs) -> bool {
    if net.q != 1 || net.nv != 2 {
        return false;
    }
    for axis in 0..3 {
        let mut ends = None;
        let mut valid = true;
        for row in net.pw.chunks_exact(8) {
            let [x, y, z, w, xx, yy, zz, ww] = row else {
                return false;
            };
            if *w != 1.0 || *ww != 1.0 {
                return false;
            }
            for (coordinate, (a, b)) in [(x, xx), (y, yy), (z, zz)].into_iter().enumerate() {
                if coordinate == axis {
                    match ends {
                        None => ends = Some((*a, *b)),
                        Some((c, d)) if *a == c && *b == d => {}
                        _ => valid = false,
                    }
                } else if a != b {
                    valid = false;
                }
            }
        }
        if valid && ends.is_some_and(|(a, b)| a != b) {
            return true;
        }
    }
    false
}

/// Certify the Cartesian product of a retained profile interval and all source
/// intervals. Away from a matching foot, interval boxes bound the squared distance.
/// Near a foot, cancellation is proved rather than lost to independent boxes:
///
/// With fixed tangent T, a = inf T.S', b = sup |S''|, and h=t-u,
/// |S(t)-S(u)|² >= a²/|T|² h² and |n(u).(S(t)-S(u))| <= b h²/2.
/// Hence |O(u)-S(t)|²-d² >= (a²/|T|²-|d|b) h². This holds on a C1 interval,
/// with its piecewise second derivatives bounded, for either offset sign. Every
/// other pair is subdivided, never classified from its Jacobian or a sample.
fn certify_extrusion(
    kernel: &Kernel,
    net: &Nurbs,
    cell: &Extent2d,
    source: &Extent2d,
    distance: f64,
    target: f64,
) -> Result<bool> {
    let v = Ivl::from(source.mid().y);
    let mut stack = vec![(cell.min.x, cell.max.x, source.min.x, source.max.x, 0)];
    let target_squared = Ivl::from(target).square().hi;
    if !target_squared.is_finite() {
        return Ok(false);
    }
    let nonsmooth = nonsmooth_knots(kernel, &net.u, net.p)?;
    let mut count = 0;
    while let Some((ua, ub, ta, tb, depth)) = stack.pop() {
        kernel.check_cancelled(OP)?;
        count += 1;
        if count > MAX_BOXES || depth > MAX_DEPTH {
            return Ok(false);
        }
        let combined = Ivl::new(ua.min(ta), ub.max(tb));
        let smooth = nonsmooth
            .iter()
            .all(|&knot| !(combined.lo < knot && knot < combined.hi));
        if smooth && distance.abs() >= target {
            if let Some(pf) = partials_over(net, combined, v, 2)? {
                let derivative = pf.at(1, 0);
                let tangent = V3 {
                    x: Ivl::from(derivative.x.mid()),
                    y: Ivl::from(derivative.y.mid()),
                    z: Ivl::from(derivative.z.mid()),
                };
                let slope =
                    tangent.x * derivative.x + tangent.y * derivative.y + tangent.z * derivative.z;
                let norm = tangent.x.square() + tangent.y.square() + tangent.z.square();
                if slope.lo > 0.0 && norm.lo > 0.0 {
                    let curvature = length(pf.at(2, 0));
                    let coefficient = Ivl::from(slope.lo).square() / Ivl::from(norm.hi)
                        - Ivl::from(distance.abs()) * Ivl::from(curvature.hi);
                    if coefficient.is_finite() && coefficient.lo > 0.0 {
                        continue;
                    }
                }
            }
        }
        let mut separated = false;
        if let (Some(qf), Some(sf)) = (
            partials_over(net, Ivl::new(ua, ub), v, 1)?,
            partials_over(net, Ivl::new(ta, tb), v, 0)?,
        ) {
            match offset_taylor(&qf, Ivl::from(distance), 0) {
                Ok(qs) => {
                    if let Some(q) = qs.first() {
                        let p = sf.at(0, 0);
                        let gap =
                            (q.x - p.x).square() + (q.y - p.y).square() + (q.z - p.z).square();
                        separated = gap.is_finite() && gap.lo >= target_squared;
                    }
                }
                Err(error) if error.is_unported_or_cancelled() || error.is_defect() => {
                    return Err(error)
                }
                Err(_) => {}
            }
        }
        // O is continuous only where the profile has no corner inside the box.
        if !separated && nonsmooth.iter().all(|&knot| !(ua < knot && knot < ub)) {
            separated =
                separated_about_centre(net, [ua, ub], [ta, tb], v, distance, target_squared)?;
        }
        if separated {
            continue;
        }
        if depth == MAX_DEPTH {
            return Ok(false);
        }
        if ub - ua >= tb - ta {
            let mid = ua + (ub - ua) * 0.5;
            if mid <= ua || mid >= ub {
                return Ok(false);
            }
            stack.push((mid, ub, ta, tb, depth + 1));
            stack.push((ua, mid, ta, tb, depth + 1));
        } else {
            let mid = ta + (tb - ta) * 0.5;
            if mid <= ta || mid >= tb {
                return Ok(false);
            }
            stack.push((ua, ub, mid, tb, depth + 1));
            stack.push((ua, ub, ta, mid, depth + 1));
        }
    }
    Ok(true)
}

/// The mean value form of the plain separation test. The squared gap at the box centre,
/// less each derivative's bound over the box times its half width, bounds every pair.
/// Its excess falls as the square of the box and the plain one's only as the width, which
/// near the seam, where the wall is met exactly, decides thousands of boxes against
/// millions.
fn separated_about_centre(
    net: &Nurbs,
    [ua, ub]: [f64; 2],
    [ta, tb]: [f64; 2],
    v: Ivl,
    distance: f64,
    target_squared: f64,
) -> Result<bool> {
    let um = ua + (ub - ua) * 0.5;
    let tm = ta + (tb - ta) * 0.5;
    let (Some(qc), Some(sc), Some(qf), Some(sf)) = (
        partials_over(net, Ivl::from(um), v, 1)?,
        partials_over(net, Ivl::from(tm), v, 0)?,
        partials_over(net, Ivl::new(ua, ub), v, 2)?,
        partials_over(net, Ivl::new(ta, tb), v, 1)?,
    ) else {
        return Ok(false);
    };
    let distance = Ivl::from(distance);
    let (centre, over) = match (
        offset_taylor(&qc, distance, 0),
        offset_taylor(&qf, distance, 1),
    ) {
        (Ok(centre), Ok(over)) => (centre, over),
        (Err(error), _) | (_, Err(error))
            if error.is_unported_or_cancelled() || error.is_defect() =>
        {
            return Err(error)
        }
        _ => return Ok(false),
    };
    // Order (0, 0), (0, 1), (1, 0), (1, 1): the third is the derivative in u.
    let (Some(qm), Some(q), Some(qu)) = (centre.first(), over.first(), over.get(2)) else {
        return Ok(false);
    };
    let (pm, p, pt) = (sc.at(0, 0), sf.at(0, 0), sf.at(1, 0));
    let gap = (qm.x - pm.x).square() + (qm.y - pm.y).square() + (qm.z - pm.z).square();
    let e = V3 {
        x: q.x - p.x,
        y: q.y - p.y,
        z: q.z - p.z,
    };
    // Each derivative's size: twice the offset from S(t) to O(u), dotted with O' or S'.
    let slope = |d: V3<Ivl>| {
        let dot = e.x * d.x + e.y * d.y + e.z * d.z;
        Ivl::from(2.0) * Ivl::from(dot.lo.abs().max(dot.hi.abs()))
    };
    let half = |a: f64, m: f64, b: f64| {
        Ivl::from(
            (Ivl::from(b) - Ivl::from(m))
                .hi
                .max((Ivl::from(m) - Ivl::from(a)).hi),
        )
    };
    let lower = Ivl::from(gap.lo) - slope(*qu) * half(ua, um, ub) - slope(pt) * half(ta, tm, tb);
    Ok(lower.is_finite() && lower.lo >= target_squared)
}

fn nonsmooth_knots(kernel: &Kernel, knots: &[f64], degree: usize) -> Result<Vec<f64>> {
    let mut nonsmooth = Vec::new();
    let mut previous = None;
    let mut run = 0;
    for &knot in knots {
        kernel.check_cancelled(OP)?;
        if previous == Some(knot) {
            run += 1;
        } else {
            if let Some(last) = previous.filter(|_| run >= degree) {
                nonsmooth.push(last);
            }
            previous = Some(knot);
            run = 1;
        }
    }
    if let Some(last) = previous.filter(|_| run >= degree) {
        nonsmooth.push(last);
    }
    Ok(nonsmooth)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonsmooth_knots_counts_each_sorted_run_once() {
        let k = Kernel::default();
        assert_eq!(
            nonsmooth_knots(&k, &[0., 0., 0., 0.25, 0.5, 0.5, 1., 1., 1.], 2).unwrap(),
            vec![0., 0.5, 1.],
        );
        let knots = vec![0.; 20_000];
        assert_eq!(nonsmooth_knots(&k, &knots, 2).unwrap(), vec![0.]);
    }

    /// S(u,v) = (u, u²/2, v), offset by 1.1 to its inner side: X(u) = u(1 - 1.1/w),
    /// w = sqrt(1+u²), so the two branches cross where w = 1.1, u = sqrt(0.21) =
    /// 0.458257..., and past it the offset keeps the whole wall. The pairs at the crossing
    /// are exactly the wall apart, so the proof works down to the tolerance there. The
    /// fuel is its budget, one unit a box.
    #[test]
    fn a_cell_up_to_the_seam_is_certified_in_a_few_thousand_boxes() {
        let mut pw = Vec::new();
        for (x, y) in [(-1., 0.5), (0., -0.5), (1., 0.5)] {
            for z in [0., 1.] {
                pw.extend_from_slice(&[x, y, z, 1.]);
            }
        }
        let net = Nurbs {
            p: 2,
            q: 1,
            nu: 3,
            nv: 2,
            u: vec![-1., -1., -1., 1., 1., 1.],
            v: vec![0., 0., 1., 1.],
            pw,
        };
        let mut k = Kernel::default();
        k.set_cancel_token(crate::kernel::CancelToken::with_fuel(20_000));
        let source = Extent2d::from_bounds(-1., 0., 1., 1.);
        let cell = Extent2d::from_bounds(0.45826, 0., 1., 1.);
        assert!(certify_extrusion(&k, &net, &cell, &source, -1.1, 1.1 - 2.5e-6).unwrap());
    }

    #[test]
    fn parabolic_extrusion_at_curvature_radius_is_not_certified() {
        // S(u,v) = (u, u²/2, v). At u=0 its speed and curvature
        // numerator are both 1, hence its curvature radius is exactly 1.
        // Quadratic Bezier controls on [-1,1]: (-1,1/2), (0,-1/2), (1,1/2).
        let mut pw = Vec::new();
        for (x, y) in [(-1., 0.5), (0., -0.5), (1., 0.5)] {
            for z in [0., 1.] {
                pw.extend_from_slice(&[x, y, z, 1.]);
            }
        }
        let net = Nurbs {
            p: 2,
            q: 1,
            nu: 3,
            nv: 2,
            u: vec![-1., -1., -1., 1., 1., 1.],
            v: vec![0., 0., 1., 1.],
            pw,
        };
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(-0.125, 0., 0.125, 1.);
        assert!(!certify_extrusion(&k, &net, &domain, &domain, -1., 1.).unwrap());
        assert!(certify_extrusion(&k, &net, &domain, &domain, -0.5, 0.5).unwrap());
    }
}
