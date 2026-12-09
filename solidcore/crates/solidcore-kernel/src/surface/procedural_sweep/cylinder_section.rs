//! A screw-swept wall cut by a cylinder on the screw's axis (not upstream;
//! docs/design/screw-surface-record.md, the addendum): the exact intersection, in closed form.
//!
//! The wall's net turns every profile control point on an exact rational quadratic arc, and at
//! one net parameter across the turns every row turns by the same angle and lifts by the same
//! amount ([`super`]'s module docs: `B - S` is the same for every profile point). So the net's
//! point at `(w, t)` lies exactly as far from the axis as the profile's point `P(w)`. A cylinder of
//! radius `R` on the axis therefore meets the wall where `|P(w)|_axis = R`: at each such `w₀`, the
//! net's whole iso curve `B(w₀, ·)` lies on the cylinder, to the root's accuracy and rounding. The
//! intersection is those iso curves, clipped to the cylinder face's heights; on the wall each is a
//! straight line of its parameters.
//!
//! The cases taken: a screw sweep (live, or its label) of at least a whole turn with no radial
//! law (a law moves the profile off its radius as it turns), a cylinder whose axis is the
//! screw's within a thousandth of `tolerance` over the wall's reach, whose face and surface go
//! round the whole turn, and a profile of straight spans that either crosses the radius inside
//! them or stays strictly away from it (certified on the net's own control grid, not on the
//! label's profile). Anything else is `None`, and the general intersection runs as before.
//!
//! Deviations: none (no upstream counterpart). No recursion; the work is bounded: the roots in
//! closed form per profile span, [`SAMPLES`] evaluations and [`BISECTIONS`] steps per clip, and
//! the seam's samples and bisections per crossing; a miss reads each control point of the net
//! once (rows times spans), with a cancellation check per span.

use super::section_order::{Affine, Flank};
use super::{Motion, ProceduralSweep};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::cone::Cone;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::Surface;

/// Samples along a helix to check that its height runs one way.
const SAMPLES: usize = 256;

/// Bisection steps per crossing: enough to reach the last bit of a parameter.
const BISECTIONS: usize = 128;

/// How far, relative to the radius, a span may be from the conditions of an exact arc
/// ([`on_cylinder`]): rounding of the net's construction and of extracting the iso curve.
const ARC_SLACK: f64 = 1e-11;

/// The most crossings taken; a profile that crosses the radius more often goes the general way.
const MAX_ROOTS: usize = 8;

/// The wall `wall` (its face's parameters `domain`) cut by the cylinder `cylinder` (the surface
/// `other`, its face's parameters `other_domain`), when the module's cases hold; `None` otherwise.
///
/// # Errors
///
/// Those of evaluating the surfaces and of extracting an iso curve.
pub(crate) fn intersect(
    k: &Kernel,
    wall: (&ProceduralSweep, &BSplineSurface),
    domain: &Extent2d,
    (cylinder, other): (&Cone, &Surface),
    other_domain: &Extent2d,
    tolerance: f64,
    wall_first: bool,
) -> Result<Option<SurfaceIntersection>> {
    let (sweep, net) = wall;
    let Motion::Screw(m) = sweep.motion() else {
        return Ok(None);
    };
    if m.law().is_some() || !cylinder.is_cylinder() || !(tolerance > 0.0) {
        return Ok(None);
    }
    let normal = !sweep.is_label() && sweep.normal_offset_source().is_some();
    // A wall that turns less than a whole turn is a piece of a thread built in half-turn faces,
    // the construction designs saved before continuous flanks still name their faces by: it keeps
    // the general intersection, so those faces come out in the order the names were saved for.
    let (Some(&first), Some(&last)) = (sweep.stations().first(), sweep.stations().last()) else {
        return Ok(None);
    };
    if !normal && !(last - first >= std::f64::consts::TAU) {
        return Ok(None);
    }
    let natural = net.natural_uv_domain();
    if !(natural.contains_point(domain.min(), 0.0) && natural.contains_point(domain.max(), 0.0)) {
        return Ok(None);
    }
    // The cylinder's axis, its radius, and the heights and turn its face covers.
    let canonical = cylinder.canonical();
    let (c_origin, c_axis) = (canonical.origin.origin(), canonical.origin.z_axis());
    let radius = canonical.radius;
    let (k_axis, o) = (m.axis(), m.origin());
    let reach = radius + (o - c_origin).length();
    let off = (o - c_origin) - c_axis * (o - c_origin).dot(c_axis);
    let tilt = c_axis.cross(k_axis).length();
    if !(radius > 0.0 && tilt * reach <= 1e-3 * tolerance && off.length() <= 1e-3 * tolerance) {
        return Ok(None);
    }
    // How far the cylinder's axis may be from the screw's over the wall's reach: added to each
    // edge's deviation.
    let misaligned = off.length() + tilt * reach;
    let (h_lo, h_hi, sector) =
        if let Some((lo, hi)) = face_heights(k, other, other_domain, c_origin, c_axis, cylinder)? {
            (lo, hi, None)
        } else if normal {
            let Some((heights, sector)) =
                partial_cylinder_face(k, other, other_domain, c_origin, c_axis, cylinder)?
            else {
                return Ok(None);
            };
            (heights.0, heights.1, Some(sector))
        } else {
            return Ok(None);
        };
    // Which of the face's parameters is the profile's: (w, t) is (u, v), or (v, u) swapped.
    let (a, b, swapped) = sweep.definition_map();
    let (w_dir, p_ivl, q_ivl) = if swapped {
        (SurfParamType::V, domain.v_interval(), domain.u_interval())
    } else {
        (SurfParamType::U, domain.u_interval(), domain.v_interval())
    };
    let to_w = |p: f64| a[0] + b[0] * p;
    // The profile's distance from the axis less the radius, at the face's profile parameter.
    let profile = sweep.profile();
    let gap = |p: f64| -> Result<f64> {
        let q = profile.evaluate_point(to_w(p))? - o;
        Ok((q - k_axis * q.dot(k_axis)).length() - radius)
    };
    let w_lo = to_w(p_ivl.min()).min(to_w(p_ivl.max()));
    let w_hi = to_w(p_ivl.min()).max(to_w(p_ivl.max()));
    let ws = if normal {
        monotone_crossing(profile, o, k_axis, radius, w_lo, w_hi)?
    } else {
        line_crossings(profile, o, k_axis, radius, w_lo, w_hi, tolerance)?
    };
    let Some(ws) = ws else {
        return Ok(None);
    };
    let roots: Vec<f64> = ws.iter().map(|&w| (w - a[0]) / b[0]).collect();
    // No crossing found: certify directly on the NURBS net's control grid that every point of the
    // wall over `p_ivl` stays strictly away from the cylinder's radius, and return empty without
    // invoking general SSI.
    if roots.is_empty() {
        let h_abs = h_lo.abs().max(h_hi.abs());
        let off_len = off.length();
        let origin_shift = (o - c_origin).length();
        if net_strictly_off_cylinder(
            k,
            net,
            sweep,
            o,
            k_axis,
            radius,
            (p_ivl.min(), p_ivl.max()),
            (tolerance, off_len, tilt, origin_shift, h_abs),
        )? {
            return Ok(Some(SurfaceIntersection::default()));
        }
        return Ok(None);
    }
    // The side the cylinder's natural normal faces: out of the axis (+1) or into it (-1).
    let cylinder_side = {
        let d = other.evaluate(k, other_domain.min(), 1, 1, EvaluateFlags::default())?;
        let (Some(p), Some(du), Some(dv)) = (
            d.first().and_then(|r| r.first()).copied(),
            d.get(1).and_then(|r| r.first()).copied(),
            d.first().and_then(|r| r.get(1)).copied(),
        ) else {
            return Ok(None);
        };
        let r = (p - c_origin) - c_axis * (p - c_origin).dot(c_axis);
        let side = du.cross(dv).dot(r);
        if !(side.abs() > 0.0) {
            return Ok(None);
        }
        side.signum()
    };
    let mut result = SurfaceIntersection::default();
    for p0 in roots {
        let residual = gap(p0)?.abs();
        let source_error = if normal {
            let Some(bound) = exact_section_rail_error(k, sweep, radius, [w_lo, w_hi], to_w(p0))?
            else {
                return Ok(None);
            };
            bound
        } else {
            0.0
        };
        // Along the iso curve the height above the cylinder's origin; its stretch within the
        // face's heights is the intersection.
        let point = |q: f64| {
            let uv = if swapped {
                Point2::new(q, p0)
            } else {
                Point2::new(p0, q)
            };
            net.evaluate_point(uv)
        };
        let height = |q: f64| -> Result<f64> { Ok((point(q)? - c_origin).dot(c_axis)) };
        let Some((q0, q1)) = clip(&height, q_ivl.min(), q_ivl.max(), h_lo, h_hi)? else {
            continue;
        };
        // The cylinder's face is one period of its angle, its seam at the angle of its
        // domain's first corner: the helix is cut there, each piece within the face. The
        // angle is measured from opposite the seam, so the seam is where it wraps.
        let seam = {
            let q = other.evaluate_point(k, other_domain.min())? - c_origin;
            q - c_axis * q.dot(c_axis)
        };
        let Some(x_axis) = (seam.length() > 0.0).then(|| seam * (-1.0 / seam.length())) else {
            return Ok(None);
        };
        let y_axis = c_axis.cross(x_axis);
        let angle = |q: f64| -> Result<f64> {
            let r = point(q)? - c_origin;
            Ok(crate::math::det::atan2(r.dot(y_axis), r.dot(x_axis)))
        };
        let samples = 8 * sweep.stations().len() + 64;
        let Some(mut cuts) = seam_cuts(&angle, q0, q1, samples)? else {
            return Ok(None);
        };
        if let Some(sector) = &sector {
            let y = c_axis.cross(sector.opposite_end);
            let end_angle = |q: f64| -> Result<f64> {
                let r = point(q)? - c_origin;
                Ok(crate::math::det::atan2(
                    r.dot(y),
                    r.dot(sector.opposite_end),
                ))
            };
            let Some(end_cuts) = seam_cuts(&end_angle, q0, q1, samples)? else {
                return Ok(None);
            };
            cuts.extend(end_cuts);
            cuts.sort_by(f64::total_cmp);
        }
        // A cut at an end, or within rounding of one, is the end itself (a helix that starts or
        // stops on the seam).
        let lead = m.pitch() / std::f64::consts::TAU;
        // a tolerance's length along the helix, in the face's parameter (t = a + b q)
        let near = tolerance / ((radius * radius + lead * lead).sqrt() * b[1].abs());
        let mut ends = vec![q0];
        for c in cuts {
            if c - ends.last().copied().unwrap_or(q0) > near && q1 - c > near {
                ends.push(c);
            }
        }
        ends.push(q1);
        for piece in ends.windows(2) {
            let [qa, qb] = *piece else {
                continue;
            };
            if !(qa < qb) {
                continue;
            }
            let mid = 0.5 * qa + 0.5 * qb;
            if let Some(sector) = &sector {
                let across = (sector.sense * (angle(mid)? + std::f64::consts::PI))
                    .rem_euclid(std::f64::consts::TAU);
                if !(across < sector.width) {
                    continue;
                }
            }
            let iso_domain = if swapped {
                Extent2d::from_bounds(qa, p_ivl.min(), qb, p_ivl.max())
            } else {
                Extent2d::from_bounds(p_ivl.min(), qa, p_ivl.max(), qb)
            };
            let iso = net.create_iso_parametric_curve(
                k,
                w_dir,
                p0,
                IsoCurveOptions {
                    domain: Some(iso_domain),
                    uv_iso_curve: true,
                },
            )?;
            // The net's iso curve is on the net exactly. That it is on the cylinder is checked
            // on the curve itself, span by span (`on_cylinder`): a net that is not the
            // definition's construction fails it, and the general intersection runs.
            let Some(off_radius) = on_cylinder(&iso.curve, o, k_axis, radius)? else {
                return Ok(None);
            };
            let rounding = 64.0 * f64::EPSILON * (reach + h_hi.abs().max(h_lo.abs()));
            // Each curve runs along the cross product of the first surface's normal and the
            // second's, as the general intersection's do: the boolean reads its sides from that.
            let uv_mid = if swapped {
                Point2::new(mid, p0)
            } else {
                Point2::new(p0, mid)
            };
            let d = net.evaluate(uv_mid, 1, 1, EvaluateFlags::default())?;
            let (Some(du), Some(dv)) = (
                d.get(1).and_then(|r| r.first()).copied(),
                d.first().and_then(|r| r.get(1)).copied(),
            ) else {
                return Ok(None);
            };
            let tangent = if swapped { du } else { dv };
            let at = net.evaluate_point(uv_mid)? - c_origin;
            let out = at - c_axis * at.dot(c_axis);
            let n_cyl = out * (cylinder_side / out.length());
            let n_wall = du.cross(dv);
            let along = if wall_first {
                n_wall.cross(n_cyl)
            } else {
                n_cyl.cross(n_wall)
            };
            let mut curve_3d = Curve::from(iso.curve);
            // The wall's line, on the piece's own stretch, as the 3D curve is.
            let mut uv = match iso.uv_iso_curve {
                Some(mut line) => {
                    let mut stretch = curve_3d.natural_interval();
                    line.trim(k, &mut stretch, TrimMode::Notify)?;
                    Some(line)
                }
                None => None,
            };
            if tangent.dot(along) < 0.0 {
                let stretch = curve_3d.natural_interval();
                curve_3d.reverse_parameterization(k, &stretch)?;
                if let Some(line) = uv.as_mut() {
                    let stretch = line.natural_interval();
                    line.reverse_parameterization(k, &stretch)?;
                }
            }
            result.curves_3d.push(curve_3d);
            result.curve_types.push(TsectCurveType::Crossing);
            let deviation =
                residual.max(off_radius) + 2.0 * ARC_SLACK * radius + misaligned + rounding;
            if normal && deviation + source_error > tolerance {
                return Ok(None);
            }
            result.deviations.push(deviation + source_error);
            result.surface1_uv_curves.push(uv);
            result.surface2_uv_curves.push(None);
        }
    }
    // Nothing within the faces: the general intersection decides.
    if result.curves_3d.is_empty() {
        return Ok(None);
    }
    Ok(Some(result))
}

struct AngularSector {
    opposite_end: Vec3,
    sense: f64,
    width: f64,
}

/// The sector cut from a full cylindrical chart. Require both angular bounds
/// on the proved polar conversion and keep the original axial interval.
fn partial_cylinder_face(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    origin: Point3,
    axis: Vec3,
    cylinder: &Cone,
) -> Result<Option<((f64, f64), AngularSector)>> {
    let Some(polar) = cylinder.rev().polar_curve() else {
        return Ok(None);
    };
    let angular = polar.canonical().domain;
    if angular.max() - angular.min() != 360.0 {
        return Ok(None);
    }
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    if !(natural.contains_point(domain.min(), 0.0) && natural.contains_point(domain.max(), 0.0)) {
        return Ok(None);
    }
    let mut whole = *domain;
    let line_is_u = cylinder.canonical().swap_uv;
    let end = if line_is_u {
        whole.min.y = natural.min.y;
        whole.max.y = natural.max.y;
        Point2::new(domain.min.x, domain.max.y)
    } else {
        whole.min.x = natural.min.x;
        whole.max.x = natural.max.x;
        Point2::new(domain.max.x, domain.min.y)
    };
    let Some(heights) = face_heights(k, surface, &whole, origin, axis, cylinder)? else {
        return Ok(None);
    };
    let (a, exact_a) = cylinder.convert_uv_from_nurbs_to_step_exact(k, domain.min())?;
    let (b, exact_b) = cylinder.convert_uv_from_nurbs_to_step_exact(k, end)?;
    let turn = (b.x - a.x).to_radians();
    if !(exact_a && exact_b && turn.abs() > 0.0 && turn.abs() < std::f64::consts::TAU) {
        return Ok(None);
    }
    let q = surface.evaluate_point(k, end)? - origin;
    let r = q - axis * q.dot(axis);
    let length = r.length();
    if !(length.is_finite() && length > 0.0) {
        return Ok(None);
    }
    Ok(Some((
        heights,
        AngularSector {
            opposite_end: r * (-1.0 / length),
            sense: turn.signum(),
            width: turn.abs(),
        },
    )))
}

/// The heights above `origin` along `axis` the cylinder's face `domain` spans, when the face goes
/// round the whole turn (its angular range is its surface's natural one); `None` otherwise.
fn face_heights(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    origin: Point3,
    axis: Vec3,
    cylinder: &Cone,
) -> Result<Option<(f64, f64)>> {
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let linear_is_u = cylinder.canonical().swap_uv;
    let (turn, whole) = if linear_is_u {
        (domain.v_interval(), natural.v_interval())
    } else {
        (domain.u_interval(), natural.u_interval())
    };
    let span = (whole.max() - whole.min()).abs();
    // The surface itself goes round the whole turn: its natural angular ends are one seam.
    let (lin_lo, lin_hi) = if linear_is_u {
        (domain.u_interval().min(), domain.u_interval().max())
    } else {
        (domain.v_interval().min(), domain.v_interval().max())
    };
    let lin = 0.5 * (lin_lo + lin_hi);
    let corner = |t: f64| {
        if linear_is_u {
            Point2::new(lin, t)
        } else {
            Point2::new(t, lin)
        }
    };
    let gap = (surface.evaluate_point(k, corner(whole.min()))?
        - surface.evaluate_point(k, corner(whole.max()))?)
    .length();
    let scale = 1.0 + (surface.evaluate_point(k, corner(whole.min()))? - origin).length();
    if !(gap <= 1e-12 * scale) {
        return Ok(None);
    }
    let slack = 1e-12 * (1.0 + whole.max().abs().max(whole.min().abs()));
    let whole_turn = (turn.min() - whole.min()).abs() <= slack
        && (turn.max() - whole.max()).abs() <= slack
        && span > 0.0;
    if !whole_turn {
        return Ok(None);
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for uv in [domain.min(), domain.max()] {
        let h = (surface.evaluate_point(k, uv)? - origin).dot(axis);
        lo = lo.min(h);
        hi = hi.max(h);
    }
    Ok((lo.is_finite() && hi.is_finite() && lo < hi).then_some((lo, hi)))
}

/// Compare the represented rail with the screw image of the unique crossing
/// of the true normal-offset section. The two images use the same turn chart.
fn exact_section_rail_error(
    k: &Kernel,
    sweep: &ProceduralSweep,
    radius: f64,
    [w0, w1]: [f64; 2],
    fitted: f64,
) -> Result<Option<f64>> {
    let (Some(source), Some(motion)) = (sweep.normal_offset_source(), sweep.screw()) else {
        return Ok(None);
    };
    let [p0, p1] = source.points;
    let arm = p0 - motion.origin();
    let axis = motion.axis();
    let radial = arm - axis * arm.dot(axis);
    let length = radial.length();
    if !(length.is_finite() && length > 0.0) {
        return Ok(None);
    }
    let radial = radial / length;
    let component = |v: Point3, direction: Vec3| {
        Ivl::from(v.x) * Ivl::from(direction.x)
            + Ivl::from(v.y) * Ivl::from(direction.y)
            + Ivl::from(v.z) * Ivl::from(direction.z)
    };
    let flank = Flank {
        section: source.section(motion)?,
        radius: Affine {
            origin: component(p0, radial) - component(motion.origin(), radial),
            rate: component(p1, radial) - component(p0, radial),
        },
        distance: Affine {
            origin: Ivl::from(source.distance),
            rate: Ivl::from(0.0),
        },
        radial,
        cancel: k.cancel_token().cloned(),
    };
    let [lo, hi] = source.parameters;
    let domain = (Ivl::new(w0, w1) - Ivl::from(lo)) / (Ivl::from(hi) - Ivl::from(lo));
    let radius = Affine {
        origin: Ivl::from(radius),
        rate: Ivl::from(0.0),
    };
    let root = flank.inverse(domain, radius, Ivl::from(0.0))?;
    let [x, y, z] = flank.section.point_enclosure(root.parameter())?;
    let net = sweep.profile().evaluate_point(fitted)?;
    let [dx, dy, dz] = [
        x - Ivl::from(net.x),
        y - Ivl::from(net.y),
        z - Ivl::from(net.z),
    ]
    .map(|v| Ivl::from(v.mag()));
    // The seed point difference is invariant under a unit-axis screw. The
    // sweep certificate adds the fit, lift and surface-evaluation allowance.
    let gap = (dx * dx + dy * dy + dz * dz).sqrt() + Ivl::from(sweep.bound());
    Ok(gap.is_finite().then_some(gap.hi))
}

/// A certified normal-offset wall has a fitted linear profile whose radius
/// is strictly monotone in this class. Prove it on the written controls.
/// A root coincident with an internal knot is still the one crossing: both
/// linear spans agree there. The constructed iso curve is checked separately.
fn monotone_crossing(
    profile: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    lo: f64,
    hi: f64,
) -> Result<Option<Vec<f64>>> {
    type Box3 = [Ivl; 3];
    let c = profile.canonical()?;
    if c.degree != 1
        || c.control_points.len() != c.knots.len()
        || !c.weights.is_empty()
        || !(lo < hi)
    {
        return Ok(None);
    }
    let box_point = |p: Vec3| [Ivl::from(p.x), Ivl::from(p.y), Ivl::from(p.z)];
    let subtract = |[a, b, c]: Box3, [x, y, z]: Box3| [a - x, b - y, c - z];
    let dot = |[a, b, c]: Box3, [x, y, z]: Box3| a * x + b * y + c * z;
    let k = box_point(axis);
    let o = box_point(origin);
    let radial = |p: Point3| {
        let v = subtract(box_point(p), o);
        let height = dot(v, k);
        subtract(v, k.map(|d| d * height))
    };
    let mut sense = 0.0;
    for span in c.control_points.windows(2) {
        let [a, b] = *span else { continue };
        let (a, b) = (radial(a), radial(b));
        let direction = subtract(b, a);
        let derivatives = [dot(a, direction), dot(b, direction)];
        let sign = if derivatives.iter().all(|e| e.lo > 0.0) {
            1.0
        } else if derivatives.iter().all(|e| e.hi < 0.0) {
            -1.0
        } else {
            return Ok(None);
        };
        if sense != 0.0 && sense != sign {
            return Ok(None);
        }
        sense = sign;
    }
    let gap = |w: f64| -> Result<f64> {
        let q = profile.evaluate_point(w)? - origin;
        Ok((q - axis * q.dot(axis)).length() - radius)
    };
    if !(sense * gap(lo)? < 0.0 && sense * gap(hi)? > 0.0) {
        return Ok(None);
    }
    let (mut a, mut b) = (lo, hi);
    for _ in 0..BISECTIONS {
        let mid = 0.5 * a + 0.5 * b;
        if !(a < mid && mid < b) {
            break;
        }
        if sense * gap(mid)? <= 0.0 {
            a = mid;
        } else {
            b = mid;
        }
    }
    let crossing = if gap(a)?.abs() < gap(b)?.abs() { a } else { b };
    Ok((lo < crossing && crossing < hi).then(|| vec![crossing]))
}

/// The profile parameters in `[lo, hi]` where a profile of straight spans (degree 1) crosses
/// the cylinder of `radius` about the axis through `origin` along `axis`, in closed form: on a span
/// from `A` to `B`, with `a`, `d` the radial parts of `A − origin` and `B − A`, the crossings of
/// `|a + d s| = radius` are the roots of `|d|² s² + 2 a·d s + |a|² − radius² = 0` in `s ∈ [0, 1]`.
/// `None` (take the general way) for a profile of another degree; for a root at a span's end or
/// within `tolerance` of the stretch's ends, where a vertex or a face's edge meets the radius; for a
/// double root or one where the profile meets the radius at less than a thousandth of a radian
/// (a tangent or near-tangent contact); or for more than [`MAX_ROOTS`] crossings.
///
/// # Errors
///
/// Those of reading the profile.
fn line_crossings(
    profile: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    lo: f64,
    hi: f64,
    tolerance: f64,
) -> Result<Option<Vec<f64>>> {
    let c = profile.canonical()?;
    // one control point per unique knot: every inner knot single, so span i runs between
    // knots i and i + 1
    if c.degree != 1
        || c.control_points.len() != c.knots.len()
        || !c.weights.iter().all(|&w| w == 1.0)
        || !(lo < hi)
    {
        return Ok(None);
    }
    let radial = |v: Vec3| v - axis * v.dot(axis);
    let mut roots = Vec::new();
    for (i, pair) in c.control_points.windows(2).enumerate() {
        let [pa, pb] = *pair else {
            continue;
        };
        let (Some(&k0), Some(&k1)) = (c.knots.get(i), c.knots.get(i + 1)) else {
            return Ok(None);
        };
        let a = radial(pa - origin);
        let d = radial(pb - pa);
        let (qa, qb, qc) = (d.dot(d), 2.0 * a.dot(d), a.dot(a) - radius * radius);
        let length = d.length();
        if !(qa > 0.0) {
            // a span along the axis: on the radius everywhere or nowhere
            if (a.length() - radius).abs() <= tolerance {
                return Ok(None);
            }
            continue;
        }
        let disc = qb * qb - 4.0 * qa * qc;
        if !disc.is_finite() {
            return Ok(None);
        }
        // tangent or nearly: the radius touches the span (its foot within tolerance of it)
        let closest = (a - d * (a.dot(d) / qa)).length();
        if (closest - radius).abs() <= tolerance {
            return Ok(None);
        }
        if disc <= 0.0 {
            continue;
        }
        let root = disc.sqrt();
        // the two roots without cancellation
        let q = -0.5 * (qb + qb.signum() * root);
        for s in [q / qa, qc / q] {
            if !s.is_finite() {
                continue;
            }
            let reach = tolerance / length;
            if s < -reach || s > 1.0 + reach {
                continue;
            }
            if s <= reach || s >= 1.0 - reach {
                return Ok(None);
            }
            let w = k0 + (k1 - k0) * s;
            if w <= lo + tolerance || w >= hi - tolerance {
                if w > lo - tolerance && w < hi + tolerance {
                    return Ok(None);
                }
                continue;
            }
            // the profile's angle with the radius there: a grazing crossing goes the general way
            let at = a + d * s;
            let sine = (at.dot(d) / (at.length() * length)).abs();
            if !(sine > 1e-3) {
                return Ok(None);
            }
            roots.push(w);
        }
    }
    if roots.len() > MAX_ROOTS {
        return Ok(None);
    }
    roots.sort_by(f64::total_cmp);
    Ok(Some(roots))
}

/// The parameters in `[lo, hi]` where `height` lies within `[h_lo, h_hi]`, when that is one
/// interval and `height` runs one way over `[lo, hi]` (checked at [`SAMPLES`] samples); `None`
/// when no stretch lies within or the height does not run one way.
fn clip(
    height: &dyn Fn(f64) -> Result<f64>,
    lo: f64,
    hi: f64,
    h_lo: f64,
    h_hi: f64,
) -> Result<Option<(f64, f64)>> {
    let at = |i: usize| {
        if i == SAMPLES {
            hi
        } else {
            lo + (hi - lo) * (i as f64) / (SAMPLES as f64)
        }
    };
    let mut values = Vec::new();
    for i in 0..=SAMPLES {
        values.push(height(at(i))?);
    }
    let rising = values.windows(2).all(|w| matches!(w, [a, b] if a < b));
    let falling = values.windows(2).all(|w| matches!(w, [a, b] if a > b));
    if !(rising || falling) {
        return Ok(None);
    }
    // The parameter where the height reaches `h`, by bisection between `a` and `b`.
    let reach = |h: f64| -> Result<f64> {
        let (mut a, mut b) = (lo, hi);
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (a + b);
            if !(a < mid && mid < b) {
                break;
            }
            let below = height(mid)? < h;
            if below == rising {
                a = mid;
            } else {
                b = mid;
            }
        }
        Ok(0.5 * (a + b))
    };
    let (Some(&first), Some(&last)) = (values.first(), values.last()) else {
        return Ok(None);
    };
    let (lowest, highest) = if rising { (first, last) } else { (last, first) };
    if highest <= h_lo || lowest >= h_hi {
        return Ok(None);
    }
    let start = if lowest < h_lo {
        Some(reach(h_lo)?)
    } else {
        None
    };
    let end = if highest > h_hi {
        Some(reach(h_hi)?)
    } else {
        None
    };
    let (q0, q1) = if rising {
        (start.unwrap_or(lo), end.unwrap_or(hi))
    } else {
        (end.unwrap_or(lo), start.unwrap_or(hi))
    };
    Ok((q0 < q1).then_some((q0, q1)))
}

/// How far `curve` lies from the cylinder of `radius` about the axis through `origin` along the
/// unit `axis`, when its projection onto the plane square to the axis is a chain of exact circular
/// arcs about the axis: degree 2, each Bézier span `(q0, q1, q2)` with weights `(w0, w1, w2)` having
/// its ends at `radius`, its middle point where the end tangents meet (`q0 · (q1 − q0) = 0`,
/// `q2 · (q1 − q2) = 0`) and `w1² / (w0 w2) = (1 + cos θ) / 2`, `θ` the arc's angle (the conditions of
/// a rational quadratic circle). Each holds to [`ARC_SLACK`] of the radius; the answer is the
/// largest end's distance from the radius. `None` for a curve of another form.
///
/// # Errors
///
/// Those of reading the curve.
fn on_cylinder(
    curve: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
) -> Result<Option<f64>> {
    let c = curve.canonical()?;
    let n = c.control_points.len();
    let inner_double = c
        .knot_multiplicities
        .iter()
        .skip(1)
        .take(c.knot_multiplicities.len().saturating_sub(2))
        .all(|&m| m >= 2);
    if c.degree != 2 || n < 3 || n % 2 == 0 || !inner_double {
        return Ok(None);
    }
    let weight = |i: usize| -> f64 {
        if c.weights.is_empty() {
            1.0
        } else {
            c.weights.get(i).copied().unwrap_or(f64::NAN)
        }
    };
    let radial = |i: usize| -> Option<Vec3> {
        let q = *c.control_points.get(i)? - origin;
        Some(q - axis * q.dot(axis))
    };
    let slack = ARC_SLACK * radius;
    let mut worst = 0.0_f64;
    for s in 0..(n - 1) / 2 {
        let (Some(q0), Some(q1), Some(q2)) = (radial(2 * s), radial(2 * s + 1), radial(2 * s + 2))
        else {
            return Ok(None);
        };
        let (w0, w1, w2) = (weight(2 * s), weight(2 * s + 1), weight(2 * s + 2));
        let ends = (q0.length() - radius)
            .abs()
            .max((q2.length() - radius).abs());
        let tangents = (q0.dot(q1 - q0).abs() / radius).max(q2.dot(q1 - q2).abs() / radius);
        let cos = q0.dot(q2) / (radius * radius);
        let weights = (w1 * w1 / (w0 * w2) - 0.5 * (1.0 + cos)).abs() * radius;
        if !(ends <= slack
            && tangents <= slack
            && weights <= slack
            && w0 > 0.0
            && w1 > 0.0
            && w2 > 0.0
            && cos > 0.0)
        {
            return Ok(None);
        }
        worst = worst.max(ends);
    }
    Ok(Some(worst))
}

/// The parameters in `(lo, hi)` where `angle` (in `(-pi, pi]`) wraps through `pi`, the
/// cylinder's seam: found between `samples` samples, where the angle jumps by more than a half
/// turn, by bisection on the side it is continuous with. `None` for a step of more than a
/// quarter turn between samples that is not a wrap (the samples are too few to follow it).
fn seam_cuts(
    angle: &dyn Fn(f64) -> Result<f64>,
    lo: f64,
    hi: f64,
    samples: usize,
) -> Result<Option<Vec<f64>>> {
    use std::f64::consts::{FRAC_PI_2, PI};
    let at = |i: usize| {
        if i == samples {
            hi
        } else {
            lo + (hi - lo) * (i as f64) / (samples as f64)
        }
    };
    let mut cuts = Vec::new();
    let mut previous = angle(lo)?;
    for i in 1..=samples {
        let current = angle(at(i))?;
        let step = current - previous;
        if step.abs() > PI {
            let (mut a, mut b, fa) = (at(i - 1), at(i), previous);
            for _ in 0..BISECTIONS {
                let mid = 0.5 * (a + b);
                if !(a < mid && mid < b) {
                    break;
                }
                if (angle(mid)? - fa).abs() < PI {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            cuts.push(0.5 * (a + b));
        } else if step.abs() > FRAC_PI_2 {
            return Ok(None);
        }
        previous = current;
    }
    Ok(Some(cuts))
}

/// Certifies directly on `net`'s control grid (without trusting the stored profile between knots)
/// that `net` is a degree-1 (profile) by degree-2 (turn) rational quadratic screw net whose rows
/// share uniform arc weights per span and sweep rigidly by `sweep.turn_at` about `(origin, axis)`,
/// and that every active span of the net's own radial polyline over `[p_lo, p_hi]` stays strictly
/// away from `radius` by a margin covering `tolerance`, axis offset/tilt, arc slack and rounding.
#[allow(clippy::too_many_arguments)]
fn net_strictly_off_cylinder(
    k: &Kernel,
    net: &BSplineSurface,
    sweep: &ProceduralSweep,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    p_bounds: (f64, f64),
    err_terms: (f64, f64, f64, f64, f64),
) -> Result<bool> {
    use crate::math::det;
    use crate::nurbs::math::{CPoint, NOW, NOZ};

    let (p_lo, p_hi) = p_bounds;
    let (tol, off_len, tilt, origin_shift, h_abs) = err_terms;
    if !(p_lo < p_hi
        && [radius, tol, off_len, tilt, origin_shift, h_abs]
            .into_iter()
            .all(f64::is_finite))
    {
        return Ok(false);
    }
    let Some(nurb) = net.gw_nurb() else {
        return Ok(false);
    };
    let (a_map, b_map, swapped) = sweep.definition_map();
    let (p_deg, q_deg, n_prof, n_turn, prof_knots, turn_knots) = if swapped {
        (
            nurb.q(),
            nurb.p(),
            nurb.m(),
            nurb.n(),
            nurb.v_knots(),
            nurb.u_knots(),
        )
    } else {
        (
            nurb.p(),
            nurb.q(),
            nurb.n(),
            nurb.m(),
            nurb.u_knots(),
            nurb.v_knots(),
        )
    };
    let (n_prof_pts, n_turn_pts) = (n_prof + 1, n_turn + 1);
    if p_deg != 1
        || q_deg != 2
        || n_prof_pts < 2
        || n_turn_pts < 3
        || n_turn_pts % 2 == 0
        || turn_knots.len() != n_turn_pts + 3
        || prof_knots.len() != n_prof_pts + 2
        || turn_knots.first() != turn_knots.get(2)
        || turn_knots.get(n_turn_pts) != turn_knots.get(n_turn_pts + 2)
        || prof_knots.first() != prof_knots.get(1)
        || prof_knots.get(n_prof_pts) != prof_knots.get(n_prof_pts + 1)
    {
        return Ok(false);
    }
    let n_spans = (n_turn_pts - 1) / 2;
    if (1..n_spans).any(|s| turn_knots.get(2 * s + 1) != turn_knots.get(2 * s + 2)) {
        return Ok(false);
    }

    let get = |i: usize, j: usize| -> Result<Option<(Point3, f64)>> {
        let cp: CPoint = if swapped {
            nurb.cpt(j, i)?
        } else {
            nurb.cpt(i, j)?
        };
        if cp.z == NOZ {
            return Ok(None);
        }
        Ok(if cp.w == NOW {
            Some((Point3::new(cp.x, cp.y, cp.z), 1.0))
        } else if cp.w > 0.0 && cp.w.is_finite() {
            Some((Point3::new(cp.x / cp.w, cp.y / cp.w, cp.z / cp.w), cp.w))
        } else {
            None
        })
    };
    let radial = |pt: Point3| -> Vec3 {
        let q = pt - origin;
        q - axis * q.dot(axis)
    };
    let safe_len = |v: Vec3| -> f64 {
        let s = v.x.abs().max(v.y.abs()).max(v.z.abs());
        if s == 0.0 || !s.is_finite() {
            s
        } else {
            s * (v * (1.0 / s)).length()
        }
    };

    let Some(&k_start) = turn_knots.get(2) else {
        return Ok(false);
    };
    let th0 = sweep.turn_at(a_map[1] + b_map[1] * k_start).0;
    let mut base_radials = Vec::new();
    for i in 0..n_prof_pts {
        let Some((p0, _)) = get(i, 0)? else {
            return Ok(false);
        };
        let r0 = radial(p0);
        if !safe_len(r0).is_finite() {
            return Ok(false);
        }
        base_radials.push(r0);
    }

    // 1. Check active spans of the net's own piecewise-linear radial polyline over `[p_lo, p_hi]`.
    let mut active_span = false;
    for (i, pair) in base_radials.windows(2).enumerate() {
        k.check_cancelled("cylinder_section")?;
        let [ra, rb] = *pair else { continue };
        let (Some(&k0), Some(&k1)) = (prof_knots.get(i + 1), prof_knots.get(i + 2)) else {
            return Ok(false);
        };
        if !(k1 > k0) || k1 < p_lo || k0 > p_hi {
            continue;
        }
        let s_lo = ((p_lo.max(k0) - k0) / (k1 - k0)).clamp(0.0, 1.0);
        let s_hi = ((p_hi.min(k1) - k0) / (k1 - k0)).clamp(0.0, 1.0);
        if !(s_lo < s_hi) {
            continue;
        }
        active_span = true;
        let d = rb - ra;
        let (r_a, r_b) = (safe_len(ra + d * s_lo), safe_len(ra + d * s_hi));
        let (mut r_min, r_max) = (r_a.min(r_b), r_a.max(r_b));
        let scale = r_max.max(safe_len(d));
        if !scale.is_finite() {
            return Ok(false);
        }
        if scale > 0.0 {
            let (a_s, d_s) = (ra * (1.0 / scale), d * (1.0 / scale));
            let dd = d_s.dot(d_s);
            if dd > 0.0 {
                let sf = -a_s.dot(d_s) / dd;
                if sf > s_lo && sf < s_hi {
                    r_min = r_min.min(safe_len(ra + d * sf));
                }
            }
        }
        let margin = tol
            + off_len
            + tilt * (r_max + origin_shift + h_abs)
            + 2.0 * ARC_SLACK * r_max.max(1.0)
            + 128.0 * f64::EPSILON * (r_max + radius + h_abs + 1.0);
        if !(margin.is_finite() && (r_max < radius - margin || r_min > radius + margin)) {
            return Ok(false);
        }
    }
    if !active_span {
        return Ok(false);
    }

    // 2. Certify every turn span rotates every profile row rigidly with uniform row weights.
    let rot = |v: Vec3, sin: f64, cos: f64| v * cos + axis.cross(v) * sin;
    for s in 0..n_spans {
        k.check_cancelled("cylinder_section")?;
        let (Some(&ka), Some(&kb)) = (turn_knots.get(2 * s + 2), turn_knots.get(2 * s + 3)) else {
            return Ok(false);
        };
        let th_a = sweep.turn_at(a_map[1] + b_map[1] * ka).0;
        let th_b = sweep.turn_at(a_map[1] + b_map[1] * kb).0;
        let h = 0.5 * (th_b - th_a);
        let cos_h = det::cos(h);
        if !(h.abs() > 0.0 && h.abs() <= super::MAX_HALF_ANGLE && cos_h > 0.0) {
            return Ok(false);
        }
        let (da, db, inv_cos_h) = (th_a - th0, th_b - th0, 1.0 / cos_h);
        let ((sa, ca), (sb, cb), (sm, cm)) = (
            det::sin_cos(da),
            det::sin_cos(db),
            det::sin_cos(0.5 * (da + db)),
        );
        let mut ref_w0: Option<f64> = None;
        for (i, &r0) in base_radials.iter().enumerate() {
            let (Some((p0, w0)), Some((p1, w1)), Some((p2, w2))) =
                (get(i, 2 * s)?, get(i, 2 * s + 1)?, get(i, 2 * s + 2)?)
            else {
                return Ok(false);
            };
            if !(w0 > 0.0 && w1 > 0.0 && w2 > 0.0) {
                return Ok(false);
            }
            let w_base = *ref_w0.get_or_insert(w0);
            let slack = ARC_SLACK * safe_len(r0).max(1.0);
            let geom_ok = safe_len(radial(p0) - rot(r0, sa, ca)) <= slack
                && safe_len(radial(p1) - rot(r0, sm, cm) * inv_cos_h) <= slack
                && safe_len(radial(p2) - rot(r0, sb, cb)) <= slack;
            let weights_ok = (w0 - w_base).abs() <= ARC_SLACK * w_base
                && (w1 / (w0 * cos_h) - 1.0).abs() <= ARC_SLACK
                && (w2 / w0 - 1.0).abs() <= ARC_SLACK;
            if !(geom_ok && weights_ok) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
