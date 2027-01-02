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
//! The cases taken: a screw sweep (live, or its label) longer than a half-turn piece with no radial
//! law (a law moves the profile off its radius as it turns), a cylinder whose axis is the
//! screw's within a thousandth of `tolerance` over the wall's reach, whose face and surface go
//! round the whole turn, and a profile that either crosses the radius inside its spans, each
//! crossing simple and at an angle (straight spans in closed form, curved ones isolated in
//! Bernstein form, [`curve_crossings`]), or stays strictly away from it (certified on the net's
//! own control grid, not on the label's profile). Where that fails, and on a shorter wall, a
//! profile that only touches the radius ([`touch`]): the contact is the one iso curve at its
//! farthest or nearest point, a tangent curve. Anything else is `None`, and the general
//! intersection runs as before.
//!
//! Deviations: none (no upstream counterpart). No recursion; the work is bounded: the roots in
//! closed form per straight span or by at most [`ISOLATION_DEPTH`] halvings per curved one, [`SAMPLES`] evaluations and [`BISECTIONS`] steps per clip, and
//! the seam's samples and bisections per crossing; a miss reads each control point of the net
//! once (rows times spans), with a cancellation check per span.

use super::section_order::{Affine, Flank};
use super::{Motion, ProceduralSweep};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::{BoundedLineOptions, Line};
use crate::error::surface::SurfaceFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::cone::Cone;
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::trim_row_gap::affine_row_trim_gap_bound;
use crate::surface::surface::{Surface, SurfaceKind};

/// Samples along a helix to check that its height runs one way.
const SAMPLES: usize = 256;

/// Bisection steps per crossing: enough to reach the last bit of a parameter.
const BISECTIONS: usize = 128;

/// How far, relative to the radius, a span may be from the conditions of an exact arc
/// ([`on_cylinder`]): rounding of the net's construction and of extracting the iso curve.
const ARC_SLACK: f64 = 1e-11;

/// The most a wall laid out in half-turn pieces turns (`Walls::Pieces`: half a turn, the last
/// piece up to an eighth longer), radians, with room for rounding: a wall turning further is a
/// joined one, cut in closed form.
const PIECE_TURN: f64 = 0.5625 * std::f64::consts::TAU + 1e-9;

/// The most crossings taken; a profile that crosses the radius more often goes the general way.
const MAX_ROOTS: usize = 8;

/// A straight iso trim keeps its profile coordinate along its entire interval.
fn wall_profile_coordinate(sweep: &ProceduralSweep, trim: &Curve) -> Option<f64> {
    let CurveKind::Line(line) = trim.kind() else {
        return None;
    };
    let (_, _, swapped) = sweep.definition_map();
    let component = |p: Vec3| if swapped { p.y } else { p.x };
    let coordinate = component(line.line_point());
    (coordinate.is_finite() && component(line.line_vector()) == 0.0).then_some(coordinate)
}

/// Bound B(uv) to S(uv) at the trim's actual fixed profile parameter. The
/// perpendicular rotation preserves the seed difference and the refined net
/// bound includes its axial lift, axis normalization and evaluation rounding.
fn wall_chart_error(sweep: &ProceduralSweep, trim: &Curve) -> Result<f64> {
    let Some(normal) = &sweep.normal else {
        return Ok(sweep.bound());
    };
    let (Some(net_error), Some(profile_coordinate)) = (
        normal.fitted_net_bound,
        wall_profile_coordinate(sweep, trim),
    ) else {
        return Ok(sweep.bound());
    };
    let (origin, rate, _) = sweep.definition_map();
    let w = Ivl::from(origin[0]) + Ivl::from(rate[0]) * Ivl::from(profile_coordinate);
    let Some(local) =
        normal
            .exact
            .profile_error_at(normal.source.parameters, sweep.profile(), w)?
    else {
        return Ok(sweep.bound());
    };
    Ok(sweep
        .bound()
        .min((Ivl::from(net_error) + Ivl::from(local)).hi))
}

/// Check the lift on the written chart with the error still available after
/// the chart is compared to the definition at this very UV. These distances
/// must be added; proximity to a different point on the screw cannot replace it.
fn prove_wall_trim(
    k: &Kernel,
    sweep: &ProceduralSweep,
    chart: &Surface,
    trim: &Curve,
    curve: &Curve,
    tolerance: f64,
) -> Result<Option<f64>> {
    let interval = curve.natural_interval();
    let CurveKind::Line(line) = trim.kind() else {
        return Ok(None);
    };
    let domain = chart.natural_uv_domain_with_nurb(k)?;
    // A straight line lies in the rectangle when its exact endpoints do.
    // The written chart's certificate does not cover end-span extrapolation.
    let range = [interval.min(), interval.max()];
    let [Some(a), Some(b)] = range.map(|t| line.exact_point_at_parameter(t)) else {
        return Ok(None);
    };
    let ends = [a, b].map(|p| Point2::new(p.x, p.y));
    if trim.natural_interval() != interval || !ends.iter().all(|&p| domain.contains_point(p, 0.0)) {
        return Ok(None);
    }
    let wall_error = wall_chart_error(sweep, trim)?;
    let remaining = (Ivl::from(tolerance) - Ivl::from(wall_error)).lo;
    if !(wall_error.is_finite() && wall_error >= 0.0 && remaining > 0.0) {
        return Ok(None);
    }
    // A nondegenerate bounded line is affine on its entire natural interval.
    // The row enclosure compares the same parameters and spends the same tolerance.
    let row_bound = match chart.kind() {
        SurfaceKind::BSpline(net)
            if line.is_bounded() && !crate::geom::tol::is_zero(interval.length()) =>
        {
            ignored(affine_row_trim_gap_bound(k, net, curve, ends, range))?.flatten()
        }
        _ => None,
    };
    let lift = if let Some(bound) = row_bound.filter(|&bound| bound <= remaining) {
        bound
    } else if let Some(bound) = ignored(certified_lift(k, chart, trim, curve, interval, remaining))?
    {
        bound
    } else {
        return Ok(None);
    };
    let physical = Ivl::from(wall_error) + Ivl::from(lift);
    Ok((physical.hi <= tolerance).then_some(physical.hi))
}

/// Keep the angular ends as STEP parameters of an axis line and put its
/// two knots on the space curve's interval. Its UV endpoints are then exact
/// in either orientation, even when adding a rounded difference to one end
/// would put the other just outside the chart.
fn wall_iso_trim(
    swapped: bool,
    profile: f64,
    turn: Extent1d,
    reversed: bool,
    interval: Extent1d,
    matching: Option<&BSplineCurve>,
) -> Result<Curve> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};

    let (origin, direction) = if swapped {
        (Point3::new(0.0, profile, 0.0), Vec3::X)
    } else {
        (Point3::new(profile, 0.0, 0.0), Vec3::Y)
    };
    let ends = if reversed {
        [turn.max(), turn.min()]
    } else {
        [turn.min(), turn.max()]
    };
    let points = ends.map(|angle| origin + direction * angle);
    let net = if let Some(curve) = matching {
        let invalid = || {
            SolidError::surface(
                "surface::cylinder_section::wall_iso_trim",
                SurfaceFailure::WallTrimRailKnotsIncompatible,
            )
        };
        let original = curve.gw_nurb().ok_or_else(invalid)?;
        let degree = original.degree();
        let knots = original.knots();
        let length = interval.length();
        if degree == 0 || !length.is_finite() || length <= 0.0 {
            return Err(invalid());
        }
        let (first, last) = (interval.min(), interval.max());
        if knots.get(degree) != Some(&first) || knots.get(original.n() + 1) != Some(&last) {
            return Err(invalid());
        }
        // A B-spline represents an affine function with its values at the
        // Greville abscissae as controls. Keep the 3D rail's degree, knots and
        // parameter direction. Set the two endpoints directly.
        let mut shape = original.clone();
        let end = original.n();
        let width = f64::from(u32::try_from(degree).map_err(|_| invalid())?);
        for (i, control) in shape.cpts_mut().iter_mut().enumerate() {
            let point = if i == 0 {
                points[0]
            } else if i == end {
                points[1]
            } else {
                let support = knots.get(i + 1..=i + degree).ok_or_else(invalid)?;
                let fraction = support.iter().map(|t| (*t - first) / length).sum::<f64>() / width;
                if !(0.0..=1.0).contains(&fraction) {
                    return Err(invalid());
                }
                (1.0 - fraction) * points[0] + fraction * points[1]
            };
            *control = CPoint::new(point.x, point.y, NOZ, NOW);
        }
        BSplineCurve::from_nurb(shape, 2, true)
    } else {
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 2,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::PolylineForm,
            knot_multiplicities: &[2, 2],
            knots: &[interval.min(), interval.max()],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })?
    };
    Ok(Curve::from(Line::bounded(
        origin,
        direction,
        &turn,
        &BoundedLineOptions {
            dim: 2,
            nurb: Some(&net),
            inside_out: reversed,
            ..Default::default()
        },
    )))
}

type CubicRailBound = fn(&Kernel, &Cone, &BSplineCurve) -> Result<Option<f64>>;

#[derive(Clone, Copy)]
pub(crate) struct SectionOptions {
    pub(crate) wall_first: bool,
    /// Certifies a cubic rail against the cylinder when the caller can provide that proof.
    pub(crate) cubic_rail_bound: Option<CubicRailBound>,
}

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
    options: SectionOptions,
) -> Result<Option<SurfaceIntersection>> {
    let SectionOptions {
        wall_first,
        cubic_rail_bound,
    } = options;
    let (sweep, net) = wall;
    let Motion::Screw(m) = sweep.motion() else {
        return Ok(None);
    };
    if m.law().is_some() || !cylinder.is_cylinder() || !(tolerance > 0.0) {
        return Ok(None);
    }
    let normal = !sweep.is_label() && sweep.normal_offset_source().is_some();
    // A wall of at most a half turn and an eighth is a piece of a thread built in half-turn
    // faces (`Walls::Pieces`, each piece at most 202.5 degrees), the construction designs saved
    // before continuous flanks still name their faces by: it keeps the general intersection, so
    // those faces come out in the order the names were saved for. A longer wall is a joined one.
    let (Some(&first), Some(&last)) = (sweep.stations().first(), sweep.stations().last()) else {
        return Ok(None);
    };
    // (A wall that only touches the cylinder is taken at any length: the general intersection
    // makes hundreds of short curves of it, #36481. Only by `ContactReading::Exact`: a boolean may
    // build from the general intersection's curves and not from the exact one.)
    let piece = !normal && !(last - first > PIECE_TURN);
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
    let ws = if piece {
        None
    } else if normal {
        monotone_crossing(profile, o, k_axis, radius, w_lo, w_hi)?
    } else if profile.canonical()?.degree == 1 {
        line_crossings(profile, o, k_axis, radius, w_lo, w_hi, tolerance)?
    } else {
        curve_crossings(profile, o, k_axis, radius, w_lo, w_hi, tolerance)?
    };
    let (ws, touches) = match ws {
        Some(ws) => (ws, false),
        None if normal || !k.contact_readings().takes_exact() => return Ok(None),
        None => match touch(profile, o, k_axis, radius, w_lo, w_hi, tolerance)? {
            Some(w) => {
                k.contact_readings().note_exact();
                (vec![w], true)
            }
            None => return Ok(None),
        },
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
    let wall_chart = normal.then(|| Surface::from(net.clone_exact_shared()));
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
                    uv_iso_curve: !normal,
                },
            )?;
            // The net's iso curve lies on the net exactly. Certify the rail on the
            // cylinder before using it. The offset carries an additional proof for
            // its cubic chart, and other sections use the quadratic arc proof.
            let cubic_proof = cubic_rail_bound.filter(|_| {
                normal
                    && net
                        .gw_nurb()
                        .is_some_and(|nurb| (if swapped { nurb.p() } else { nurb.q() }) == 3)
            });
            let off_radius = if let Some(prove) = cubic_proof {
                prove(k, cylinder, &iso.curve)?
            } else {
                on_cylinder(&iso.curve, o, k_axis, radius)?
            };
            let Some(off_radius) = off_radius else {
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
            // (where the surfaces touch, the two normals are parallel and give no direction)
            let reversed = !touches && tangent.dot(along) < 0.0;
            if reversed {
                let stretch = curve_3d.natural_interval();
                curve_3d.reverse_parameterization(k, &stretch)?;
                if let Some(line) = uv.as_mut() {
                    let stretch = line.natural_interval();
                    line.reverse_parameterization(k, &stretch)?;
                }
            }
            let deviation =
                residual.max(off_radius) + 2.0 * ARC_SLACK * radius + misaligned + rounding;
            let mut deviation = if normal {
                (Ivl::from(deviation) + Ivl::from(source_error)).hi
            } else {
                deviation
            };
            if let Some(chart) = &wall_chart {
                if !(deviation <= tolerance) {
                    return Ok(None);
                }
                let turn = Extent1d::from_min_max(qa, qb);
                let CurveKind::BSpline(rail) = curve_3d.kind() else {
                    return Ok(None);
                };
                let Some(trim) = ignored(wall_iso_trim(
                    swapped,
                    p0,
                    turn,
                    reversed,
                    curve_3d.natural_interval(),
                    Some(rail),
                ))?
                else {
                    return Ok(None);
                };
                let Some(physical) = prove_wall_trim(k, sweep, chart, &trim, &curve_3d, tolerance)?
                else {
                    return Ok(None);
                };
                uv = Some(trim);
                deviation = deviation.max(physical);
            }
            result.curves_3d.push(curve_3d);
            result.curve_types.push(if touches {
                TsectCurveType::Tangent
            } else {
                TsectCurveType::Crossing
            });
            result.deviations.push(deviation);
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
        slide: None,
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
    // The seed point difference is invariant under the screw's rotation and
    // common axial translation. It already includes the fitted profile's error
    // at this section. The separate net bound covers the lift and evaluation
    // error without also covering the fit of the entire profile.
    let net_bound = sweep
        .normal
        .as_ref()
        .and_then(|normal| normal.fitted_net_bound)
        .unwrap_or_else(|| sweep.bound());
    let gap = (dx * dx + dy * dy + dz * dz).sqrt() + Ivl::from(net_bound);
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
                // at the profile's own end, within the tolerance of the radius: the crossing is
                // that end, whose iso curve is the wall's edge (a vertex on the cylinder);
                // anywhere else a span's end on the radius goes the general way
                let end = if s <= reach { k0 } else { k1 };
                let at = if s <= reach { a } else { a + d };
                let near = |x: f64| (end - x).abs() <= 8.0 * f64::EPSILON * (1.0 + x.abs());
                if (at.length() - radius).abs() <= tolerance && (near(lo) || near(hi)) {
                    roots.push(if near(lo) { lo } else { hi });
                    continue;
                }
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
    roots.dedup();
    Ok(Some(roots))
}

/// Whether a screw-swept wall `wall` over `domain` and a cylinder `cylinder` over
/// `cylinder_domain` meet in closed form ([`intersect`] gives a section at `tolerance`, as the
/// face intersection asks it, `wall_first` or not alike: it only swaps the UV curves): the Boolean's
/// backstop for a joined wall read as coincident (`boolean::screw_edge_run`) passes such a pair,
/// whose section is the exact one, and refuses the rest, whose section the general intersection
/// traced.
///
/// # Errors
///
/// Those of [`intersect`].
pub(crate) fn takes_closed_form(
    k: &Kernel,
    wall: &Surface,
    domain: &Extent2d,
    cylinder: &Surface,
    cylinder_domain: &Extent2d,
    tolerance: f64,
) -> Result<bool> {
    let (Some(sweep), SurfaceKind::BSpline(net), SurfaceKind::Cone(cone)) =
        (wall.kept_sweep(), wall.kind(), cylinder.kind())
    else {
        return Ok(false);
    };
    Ok(intersect(
        k,
        (sweep, net),
        domain,
        (cone, cylinder),
        cylinder_domain,
        tolerance,
        SectionOptions {
            wall_first: true,
            cubic_rail_bound: None,
        },
    )?
    .is_some())
}

/// Subdivisions of a Bézier piece's `[0, 1]` before a crossing that is not yet isolated is taken
/// for a touch: a span `2^-48` of the piece, far below any profile the radius crosses at an angle.
const ISOLATION_DEPTH: u32 = 48;

/// One Bézier piece of a profile, over its parameters `[k0, k1]`: the Bernstein coefficients over
/// `[0, 1]` of `f(s) = |X⊥(s) - W(s) o⊥|² - R² W(s)²` ([`curve_crossings`]) and of `W`.
struct RadiusPiece {
    k0: f64,
    k1: f64,
    coefficients: Vec<Ivl>,
    weights: Vec<Ivl>,
}

/// The pieces of `profile` over `range` ([`RadiusPiece`]); `None` where it has none to read.
///
/// # Errors
///
/// Those of reading the profile.
fn radius_pieces(
    profile: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    [lo, hi]: [f64; 2],
) -> Result<Option<Vec<RadiusPiece>>> {
    let c = profile.canonical()?;
    if !(lo < hi) || c.knots.len() != c.knot_multiplicities.len() {
        return Ok(None);
    }
    let mut knots = Vec::new();
    for (&u, &m) in c.knots.iter().zip(&c.knot_multiplicities) {
        knots.extend(std::iter::repeat_n(u, m));
    }
    let mut ctrl = Vec::new();
    for (i, q) in c.control_points.iter().enumerate() {
        let w = c.weights.get(i).copied().unwrap_or(1.0);
        ctrl.push([q.x * w, q.y * w, q.z * w, w]);
    }
    let Some(spans) = crate::eval::query::bezier_spans(&knots, &ctrl, [lo, hi]) else {
        return Ok(None);
    };
    let (ax, ox) = (
        [Ivl::from(axis.x), Ivl::from(axis.y), Ivl::from(axis.z)],
        [
            Ivl::from(origin.x),
            Ivl::from(origin.y),
            Ivl::from(origin.z),
        ],
    );
    let r2 = Ivl::from(radius) * Ivl::from(radius);
    let mut pieces = Vec::new();
    for ([k0, k1], piece) in spans {
        let degree = piece.len().saturating_sub(1);
        if degree == 0 || !(k0 < k1) {
            return Ok(None);
        }
        // each control point's radial part, relative to the axis, homogeneous: X - W o, less its
        // part along the axis
        let radial: Vec<([Ivl; 3], Ivl)> = piece
            .iter()
            .map(|h| {
                let w = Ivl::from(h[3]);
                let v = [
                    Ivl::from(h[0]) - w * ox[0],
                    Ivl::from(h[1]) - w * ox[1],
                    Ivl::from(h[2]) - w * ox[2],
                ];
                let along = v[0] * ax[0] + v[1] * ax[1] + v[2] * ax[2];
                (
                    [
                        v[0] - along * ax[0],
                        v[1] - along * ax[1],
                        v[2] - along * ax[2],
                    ],
                    w,
                )
            })
            .collect();
        // f's Bernstein coefficients, degree 2p: c_k = sum_{i+j=k} C(p,i) C(p,j) / C(2p,k) a_i.b_j
        let binomial = |n: usize, k: usize| -> f64 {
            (0..k).fold(1.0, |acc, j| acc * (n - j) as f64 / (j + 1) as f64)
        };
        let mut coefficients = vec![Ivl::from(0.0); 2 * degree + 1];
        for (i, (vi, wi)) in radial.iter().enumerate() {
            for (j, (vj, wj)) in radial.iter().enumerate() {
                let scale = Ivl::from(binomial(degree, i)) * Ivl::from(binomial(degree, j))
                    / Ivl::from(binomial(2 * degree, i + j));
                let term = vi[0] * vj[0] + vi[1] * vj[1] + vi[2] * vj[2] - r2 * *wi * *wj;
                if let Some(slot) = coefficients.get_mut(i + j) {
                    *slot = *slot + scale * term;
                }
            }
        }
        // the weight's Bernstein coefficients, degree p, for [`within_radius`]
        let weights: Vec<Ivl> = radial.iter().map(|(_, w)| *w).collect();
        pieces.push(RadiusPiece {
            k0,
            k1,
            coefficients,
            weights,
        });
    }
    Ok(Some(pieces))
}

/// The sign every coefficient of `v` has, 0 where they have not one strict sign.
fn strict(v: &[Ivl]) -> f64 {
    if v.iter().all(|x| x.lo > 0.0) {
        1.0
    } else if v.iter().all(|x| x.hi < 0.0) {
        -1.0
    } else {
        0.0
    }
}

/// The Bernstein coefficients of the two halves of `[0, 1]`.
fn halve(v: &[Ivl]) -> (Vec<Ivl>, Vec<Ivl>) {
    let mut row = v.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let half = Ivl::from(0.5);
    while let (Some(&first), Some(&last)) = (row.first(), row.last()) {
        left.push(first);
        right.push(last);
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| (*a + *b) * half)
            .collect();
    }
    right.reverse();
    (left, right)
}

/// Whether a stretch with coefficients `v` of `f` and `w` of `W` ([`RadiusPiece`]) lies within
/// `tolerance` of the radius: its distance from it is within `|f| / (W² R)`, for
/// `f = W² (d² - R²)` and `d + R >= R`, and Bernstein coefficients enclose `f` and `W`.
fn within_radius(v: &[Ivl], w: &[Ivl], radius: f64, tolerance: f64) -> bool {
    let f = v
        .iter()
        .fold(0.0_f64, |m, x| m.max(x.lo.abs()).max(x.hi.abs()));
    let w_min = w.iter().fold(f64::INFINITY, |m, x| m.min(x.lo));
    w_min > 0.0
        && (Ivl::from(f) / (Ivl::from(w_min) * Ivl::from(w_min) * Ivl::from(radius))).hi
            <= tolerance
}

/// Whether a stretch with coefficients `v` of `f`, all of one strict sign, and `w` of `W`
/// ([`RadiusPiece`]) stays farther than `distance` from the radius: `|d² - R²| = |f| / W²` is over
/// `2 R distance + distance²` there.
fn clear_of_radius(v: &[Ivl], w: &[Ivl], radius: f64, distance: f64) -> bool {
    let f = v
        .iter()
        .fold(f64::INFINITY, |m, x| m.min(x.lo.abs()).min(x.hi.abs()));
    let w_max = w.iter().fold(0.0_f64, |m, x| m.max(x.hi));
    let (r, t, w) = (Ivl::from(radius), Ivl::from(distance), Ivl::from(w_max));
    f > ((Ivl::from(2.0) * r * t + t * t) * w * w).hi
}

/// The profile parameter in `(lo, hi)` where the profile touches the cylinder of `radius` about
/// the axis through `origin` along `axis` and stays on one side of it (a round wire whose outermost
/// point is on a rod's surface, #36481); `None` where it does anything else.
///
/// Every stretch of the profile is shown to be on one side of the radius and clear of it by a
/// quarter of `tolerance` ([`clear_of_radius`]), or within `tolerance` of it ([`within_radius`]):
/// it is halved until it is one of them, so a profile that stops just short of the radius is not
/// passed over. The latter must join to one band
/// inside the profile, no wider than a contact's: the profile is on the same side before it and
/// after it, and its distance from the axis turns once in it, at right angles to the radius
/// (within a thousandth of a radian), and bends away from it on both sides. The touch is that turn,
/// found by bisection.
///
/// # Errors
///
/// Those of reading the profile.
fn touch(
    profile: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    lo: f64,
    hi: f64,
    tolerance: f64,
) -> Result<Option<f64>> {
    let Some(pieces) = radius_pieces(profile, origin, axis, radius, [lo, hi])? else {
        return Ok(None);
    };
    // the band's parameters, and the side of the profile everywhere else
    let mut band: Option<(f64, f64)> = None;
    let mut side = 0.0;
    for piece in pieces {
        let at = |s: f64| {
            if s == 1.0 {
                piece.k1
            } else {
                piece.k0 + (piece.k1 - piece.k0) * s
            }
        };
        let mut stack = vec![(0.0_f64, 1.0_f64, piece.coefficients, piece.weights, 0_u32)];
        // (the first half is taken first, so the stretches come in order)
        while let Some((s0, s1, v, w, depth)) = stack.pop() {
            let sign = strict(&v);
            if within_radius(&v, &w, radius, tolerance) {
                match band.as_mut() {
                    None => band = Some((at(s0), at(s1))),
                    Some(b) if b.1 == at(s0) => b.1 = at(s1),
                    Some(_) => return Ok(None),
                }
                continue;
            }
            if sign != 0.0 && clear_of_radius(&v, &w, radius, 0.25 * tolerance) {
                if side != 0.0 && side != sign {
                    return Ok(None);
                }
                side = sign;
                continue;
            }
            let mid = 0.5 * (s0 + s1);
            if depth >= ISOLATION_DEPTH || !(s0 < mid && mid < s1) {
                return Ok(None);
            }
            let (left, right) = halve(&v);
            let (w_left, w_right) = halve(&w);
            stack.push((mid, s1, right, w_right, depth + 1));
            stack.push((s0, mid, left, w_left, depth + 1));
        }
    }
    let Some((mut a, mut b)) = band else {
        return Ok(None);
    };
    if side == 0.0 || !(a > lo + tolerance && b < hi - tolerance) {
        return Ok(None);
    }
    // the profile's angle with the circle of its radius: the rate its distance grows at
    let rate = |w: f64| -> Result<Option<f64>> {
        let d = profile.evaluate(w, 1, true, false)?;
        let (Some(&p), Some(&t)) = (d.first(), d.get(1)) else {
            return Ok(None);
        };
        let at = (p - origin) - axis * (p - origin).dot(axis);
        // (over the whole tangent: a profile in a plane through the axis runs along it at the touch)
        let sine = at.dot(t) / (at.length() * t.length());
        Ok(sine.is_finite().then_some(sine))
    };
    // outside the radius it comes nearer and leaves; inside it, the other way round
    let (Some(before), Some(after)) = (rate(a)?, rate(b)?) else {
        return Ok(None);
    };
    if !(side * before < 0.0 && side * after > 0.0) {
        return Ok(None);
    }
    let ends = [(a, before), (b, after)];
    for _ in 0..BISECTIONS {
        let mid = 0.5 * a + 0.5 * b;
        if !(a < mid && mid < b) {
            break;
        }
        let Some(at_mid) = rate(mid)? else {
            return Ok(None);
        };
        if side * at_mid < 0.0 {
            a = mid;
        } else {
            b = mid;
        }
    }
    let w = 0.5 * a + 0.5 * b;
    if rate(w)?.is_none_or(|sine| sine.abs() > 1e-3) {
        return Ok(None);
    }
    // half way out the profile has turned from the radius half as far as at the band's end: a
    // stretch that lies along the radius has not, and is a strip the surfaces share, no touch
    for (end, turned) in ends {
        let Some(half) = rate(0.5 * w + 0.5 * end)? else {
            return Ok(None);
        };
        if !(half / turned >= 0.25) {
            return Ok(None);
        }
    }
    Ok(Some(w))
}

/// [`line_crossings`] for a profile of any degree (a fitted flank, an arc): where its distance
/// from the axis is `radius`, each crossing certified simple, or `None` where one is not (a
/// touch, a crossing at a span's end or within `tolerance` of `[lo, hi]`'s ends, or one at a
/// grazing angle), so the general intersection runs.
///
/// On each Bézier piece (homogeneous `X(s)`, weight `W(s)`, `s` in `[0, 1]`) the crossings are
/// the roots of `f(s) = |X⊥(s) - W(s) o⊥|² - R² W(s)²`, a polynomial of twice the degree, formed
/// in Bernstein form with rounded intervals. A stretch of `[0, 1]` whose coefficients hold one
/// strict sign holds no root (Bernstein coefficients enclose the polynomial); one whose
/// derivative's coefficients hold one strict sign and whose end values hold strictly opposite
/// signs holds exactly one, a simple root. Anything else is halved, down to
/// [`ISOLATION_DEPTH`]; a stretch still unresolved there is a touch, and the whole is `None`.
/// Each isolated root is then found to the last bit on the profile's own distance by bisection.
fn curve_crossings(
    profile: &BSplineCurve,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    lo: f64,
    hi: f64,
    tolerance: f64,
) -> Result<Option<Vec<f64>>> {
    let Some(pieces) = radius_pieces(profile, origin, axis, radius, [lo, hi])? else {
        return Ok(None);
    };
    let gap = |w: f64| -> Result<f64> {
        let q = profile.evaluate_point(w)? - origin;
        Ok((q - axis * q.dot(axis)).length() - radius)
    };
    let mut roots = Vec::new();
    for RadiusPiece {
        k0,
        k1,
        coefficients,
        weights,
    } in pieces
    {
        let within_tolerance =
            |v: &[Ivl], w: &[Ivl]| -> bool { within_radius(v, w, radius, tolerance) };
        let first_piece = k0 <= lo;
        let last_piece = k1 >= hi;
        // the stretches of [0, 1], each with its coefficients, its weight's, and its depth
        let mut stack = vec![(0.0_f64, 1.0_f64, coefficients, weights, 0_u32)];
        let mut isolated: Vec<(f64, f64, f64)> = Vec::new();
        let mut bands: Vec<(f64, f64)> = Vec::new();
        while let Some((s0, s1, v, w, depth)) = stack.pop() {
            if strict(&v) != 0.0 {
                continue;
            }
            // a stretch at an end of the profile that lies within the tolerance of the radius: the
            // profile runs along the cylinder there (a vertex on the radius, a flank leaving it
            // square), a band whatever it crosses inside it; a band within the profile counts only
            // where it joins one at an end (below)
            let at_end = (first_piece && s0 == 0.0) || (last_piece && s1 == 1.0);
            if at_end && within_tolerance(&v, &w) {
                bands.push((s0, s1));
                continue;
            }
            let derivative: Vec<Ivl> = v
                .iter()
                .zip(v.iter().skip(1))
                .map(|(a, b)| *b - *a)
                .collect();
            let (Some(&f0), Some(&f1)) = (v.first(), v.last()) else {
                return Ok(None);
            };
            let ends = (strict(&[f0]), strict(&[f1]));
            if strict(&derivative) != 0.0 && ends.0 != 0.0 && ends.1 == -ends.0 {
                isolated.push((s0, s1, ends.0));
                continue;
            }
            if within_tolerance(&v, &w) {
                bands.push((s0, s1));
                continue;
            }
            let mid = 0.5 * (s0 + s1);
            if depth >= ISOLATION_DEPTH || !(s0 < mid && mid < s1) {
                return Ok(None);
            }
            let (left, right) = halve(&v);
            let (w_left, w_right) = halve(&w);
            stack.push((mid, s1, right, w_right, depth + 1));
            stack.push((s0, mid, left, w_left, depth + 1));
        }
        // the bands, joined where they meet: each must reach an end of the profile, where the
        // profile's end is the crossing (its iso curve, the wall's own edge, lies within the
        // tolerance of the cylinder); a band inside the profile is a touch, and the whole goes
        // the general way
        bands.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut joined: Vec<(f64, f64)> = Vec::new();
        for (s0, s1) in bands {
            match joined.last_mut() {
                Some(last) if last.1 == s0 => last.1 = s1,
                _ => joined.push((s0, s1)),
            }
        }
        for (s0, s1) in joined {
            // a band over a whole piece: the profile may lie on the radius (the wall on the
            // cylinder, a coincident region, not a crossing), so the whole goes the general way
            if s0 == 0.0 && s1 == 1.0 {
                return Ok(None);
            }
            if first_piece && s0 == 0.0 {
                roots.push(lo);
            } else if last_piece && s1 == 1.0 {
                roots.push(hi);
            } else {
                return Ok(None);
            }
        }
        for (s0, s1, sign) in isolated {
            let (mut a, mut b) = (k0 + (k1 - k0) * s0, k0 + (k1 - k0) * s1);
            if s0 == 0.0 {
                a = k0;
            }
            if s1 == 1.0 {
                b = k1;
            }
            // `sign` is f's sign at the stretch's start: the distance less the radius has it too
            for _ in 0..BISECTIONS {
                let mid = 0.5 * a + 0.5 * b;
                if !(a < mid && mid < b) {
                    break;
                }
                if sign * gap(mid)? > 0.0 {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            let w = 0.5 * a + 0.5 * b;
            if w <= lo + tolerance || w >= hi - tolerance {
                if w > lo - tolerance && w < hi + tolerance {
                    return Ok(None);
                }
                continue;
            }
            // the profile's angle with the radius there: a grazing crossing goes the general way
            let d = profile.evaluate(w, 1, true, false)?;
            let (Some(&p), Some(&t)) = (d.first(), d.get(1)) else {
                return Ok(None);
            };
            let at = (p - origin) - axis * (p - origin).dot(axis);
            let along = t - axis * t.dot(axis);
            let sine = (at.dot(along) / (at.length() * along.length())).abs();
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
    roots.dedup();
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
    let (tol, off_len, tilt, origin_shift, h_abs) = err_terms;
    if ![radius, tol, off_len, tilt, origin_shift, h_abs]
        .into_iter()
        .all(f64::is_finite)
    {
        return Ok(false);
    }
    net_radial_spans(
        k,
        net,
        sweep,
        origin,
        axis,
        p_bounds,
        |r_min, r_max, arc_margin| {
            let margin = tol
                + off_len
                + tilt * (r_max + origin_shift + h_abs)
                + arc_margin
                + 128.0 * f64::EPSILON * (r_max + radius + h_abs + 1.0);
            margin.is_finite() && (r_max < radius - margin || r_min > radius + margin)
        },
    )
}

/// Bound the radius of a trimmed screw net from its own control grid. A label
/// supplies the chart to verify. It does not supply the radial bound.
pub(crate) fn net_radius_upper(
    k: &Kernel,
    net: &BSplineSurface,
    sweep: &ProceduralSweep,
    domain: &Extent2d,
) -> Result<Option<f64>> {
    let Some(screw) = sweep.screw() else {
        return Ok(None);
    };
    let natural = net.natural_uv_domain();
    if !natural.contains_point(domain.min(), 0.0) || !natural.contains_point(domain.max(), 0.0) {
        return Ok(None);
    }
    let p = if sweep.definition_map().2 {
        domain.v_interval()
    } else {
        domain.u_interval()
    };
    let mut upper: f64 = 0.0;
    let proved = net_radial_spans(
        k,
        net,
        sweep,
        screw.origin(),
        screw.axis(),
        (p.min(), p.max()),
        |_, r_max, arc_margin| {
            upper = upper.max((Ivl::from(r_max) + Ivl::from(arc_margin)).hi);
            upper.is_finite()
        },
    )?;
    Ok(proved.then_some(upper))
}

/// Verify that the net's turn rows have one rigid radial motion throughout.
/// `accept` sees each trimmed span's radial extrema and the allowance for
/// control-point movement, weights, and rounding.
fn net_radial_spans(
    k: &Kernel,
    net: &BSplineSurface,
    sweep: &ProceduralSweep,
    origin: Point3,
    axis: Vec3,
    (p_lo, p_hi): (f64, f64),
    mut accept: impl FnMut(f64, f64, f64) -> bool,
) -> Result<bool> {
    use crate::math::det;
    use crate::nurbs::math::{CPoint, NOW, NOZ};

    if !(p_lo < p_hi) {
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
        // The row check allows ARC_SLACK times the full endpoint radii, even
        // where the trimmed radii nearly cancel. The weight ratios have two
        // factors within ARC_SLACK of one. After normalization the relative
        // change is below 5*ARC_SLACK, applied to arc controls of radius at
        // most R/cos(MAX_HALF_ANGLE). Eight times the slack covers this and
        // the point shifts. Use the same full scale for the rounding allowance.
        let row_radius = safe_len(ra).max(safe_len(rb)).max(1.0);
        let arc_margin =
            8.0 * ARC_SLACK * row_radius + 128.0 * f64::EPSILON * (2.0 * row_radius + 1.0);
        if !accept(r_min, r_max, arc_margin) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::plane::Plane;

    #[test]
    fn a_screw_net_bounds_the_trimmed_radius_independently_of_its_label() {
        use crate::math::det;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::procedural_sweep::ScrewMotion;

        let k = Kernel::default();
        let label_profile = BSplineCurve::create_line_segment(
            3,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Point3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let mut label =
            ProceduralSweep::create(&label_profile, motion, &[0.0, 0.5], &[0.25]).unwrap();
        label.make_label();

        let make_rows = |ends: [(f64, f64); 2]| {
            ends.into_iter()
                .map(|(r, z)| {
                    [0.0, 0.25, 0.5]
                        .into_iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let (sin, cos) = det::sin_cos(a);
                            let weight = if i == 1 { cos } else { 1.0 };
                            let height = z + 1.5 * a / std::f64::consts::TAU;
                            CPoint::new(r * cos, r * sin, weight * height, weight)
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let make_net = |points| {
            BSplineSurface::from_nurb(
                NurbSurface::new(
                    points,
                    1,
                    2,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.5],
                )
                .unwrap(),
                false,
            )
        };
        let mut rows = make_rows([(4.0, 0.0), (6.0, 1.0)]);
        let net = make_net(rows.clone());
        let mut domain = net.natural_uv_domain();
        domain.set_u_interval(&Extent1d::from_min_max(0.25, 0.75));
        // The generating row goes from radius 4 to 6. The trim stops at
        // three quarters along that row, so the farthest point is at 5.5.
        let upper = net_radius_upper(&k, &net, &label, &domain)
            .unwrap()
            .unwrap();
        assert!((5.5..5.5 + 1e-8).contains(&upper), "{upper}");

        rows[0][1].x += 0.1;
        assert!(net_radius_upper(&k, &make_net(rows), &label, &domain)
            .unwrap()
            .is_none());

        // The ideal generating row crosses the axis at u=0.5. Both middle
        // control points can move by this much without exceeding the row
        // check's allowance. At (0.5, 0.25), these moves add rather than cancel.
        let mut crossing = make_rows([(1e8, 0.0), (-1e8, 1.0)]);
        for row in &mut crossing {
            row[1].x += 5e-4;
        }
        domain.set_u_interval(&Extent1d::from_min_max(0.5 - 1e-15, 0.5 + 1e-15));
        let upper = net_radius_upper(&k, &make_net(crossing), &label, &domain)
            .unwrap()
            .unwrap();
        let at_center = 5e-4 / (1.0 + det::cos(0.25));
        assert!(upper >= at_center, "{upper} should enclose {at_center}");
    }

    /// Where a round profile of radius 1 about `(x, 0, 0)`, two half circles, touches the radius 11
    /// about the z axis (#36481): at its outermost point from inside (`x = 10`), at its innermost from
    /// outside (`x = 12`), also a tenth of the tolerance short of it or past it. One that crosses the
    /// radius, stays clear of it or crosses it after touching is no touch, and neither is one that
    /// touches at its own end or runs along the radius for a stretch.
    #[test]
    fn a_round_profile_touches_the_radius_at_its_outermost_or_innermost_point() {
        use crate::math::det;
        use crate::nurbs::b_spline_curve::p1::CanonicalData;
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, KnotType};
        let tolerance = 1e-5;
        // from the angle `from`, twice half a turn, each a quadratic of two quarter arcs
        let round = |x: f64, from: f64| {
            let point = |i: u32| {
                let angle = from + f64::from(i) * std::f64::consts::FRAC_PI_4;
                let r = if i % 2 == 0 {
                    1.0
                } else {
                    std::f64::consts::SQRT_2
                };
                Point3::new(x + r * det::cos(angle), 0.0, r * det::sin(angle))
            };
            let points: Vec<Point3> = (0..9).map(point).collect();
            let weights: Vec<f64> = (0..9)
                .map(|i| {
                    if i % 2 == 0 {
                        1.0
                    } else {
                        std::f64::consts::FRAC_1_SQRT_2
                    }
                })
                .collect();
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 2, 2, 2, 3],
                knots: &[0.0, 0.25, 0.5, 0.75, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                trim: None,
            })
            .unwrap()
        };
        let find = |c: &BSplineCurve| {
            touch(c, Point3::ZERO, Vec3::Z, 11.0, 0.0, 1.0, tolerance)
                .unwrap()
                .map(|w| c.evaluate_point(w).unwrap())
        };
        for from in [-1.0, -std::f64::consts::FRAC_PI_2, 2.0] {
            for off in [0.0, 0.1 * tolerance, -0.1 * tolerance] {
                let p = find(&round(10.0 + off, from))
                    .unwrap_or_else(|| panic!("no touch: {off} off, from {from}"));
                assert!(
                    (p - Point3::new(11.0 + off, 0.0, 0.0)).length() < 1e-7,
                    "{p:?}"
                );
            }
        }
        for from in [0.0, 1.0] {
            let p = find(&round(12.0, from)).unwrap();
            assert!((p - Point3::new(11.0, 0.0, 0.0)).length() < 1e-7, "{p:?}");
        }
        // two quarter arcs with a straight stretch between them, along the radius: a strip
        for land in [0.01, 2.0] {
            let half = 0.5 * land;
            let w = std::f64::consts::FRAC_1_SQRT_2;
            let points = [
                (10.0, -half - 1.0),
                (11.0, -half - 1.0),
                (11.0, -half),
                (11.0, 0.0),
                (11.0, half),
                (11.0, half + 1.0),
                (10.0, half + 1.0),
            ]
            .map(|(x, z)| Point3::new(x, 0.0, z));
            let c = BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 2, 2, 3],
                knots: &[0.0, 0.4, 0.6, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0, w, 1.0, 1.0, 1.0, w, 1.0]),
                trim: None,
            })
            .unwrap();
            assert_eq!(find(&c), None, "a stretch of {land} on the radius");
        }
        for (x, from) in [
            (10.5, 1.0),
            (9.9, 1.0),
            (12.1, 1.0),
            (10.001, 1.0),
            (10.0, 0.0),
        ] {
            assert_eq!(find(&round(x, from)), None, "about {x} from {from}");
        }
    }

    /// A curved profile's crossings with a coaxial radius, against the crossings found apart
    /// from [`curve_crossings`] (its distance sampled densely and each sign change bisected): a
    /// quadratic flank in the plane `y = 0` and a rational quarter circle each crossing radius 5
    /// once; a quarter circle of radius 2 about `x = 5` crossing radius 6 at 60°, where its
    /// point is `(6, 0, √3)` in closed form; a profile wholly on the radius, which is no crossing
    /// (`None`: the general way reads the coincidence); and the flank, wholly outside radius 3,
    /// crossing none.
    #[test]
    fn a_curved_profile_crosses_the_radius_where_its_distance_does() {
        use crate::nurbs::b_spline_curve::p1::CanonicalData;
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, KnotType};
        let curve = |points: &[Point3], weights: Option<&[f64]>, knots: &[f64], mult: &[usize]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: mult,
                knots,
                knot_type: KnotType::Unspecified,
                weights,
                trim: None,
            })
            .unwrap()
        };
        // the distance from the z axis less `radius`, sampled, each sign change bisected
        let apart = |c: &BSplineCurve, radius: f64| -> Vec<f64> {
            let gap = |w: f64| {
                let p = c.evaluate_point(w).unwrap();
                Vec3::new(p.x, p.y, 0.0).length() - radius
            };
            let n = 20_000_i32;
            let mut found = Vec::new();
            for i in 0..n {
                let (mut a, mut b) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
                if gap(a).signum() == gap(b).signum() {
                    continue;
                }
                let start = gap(a).signum();
                for _ in 0..200 {
                    let m = 0.5 * (a + b);
                    if gap(m).signum() == start {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                found.push(0.5 * (a + b));
            }
            found
        };
        let flank = curve(
            &[
                Point3::new(4.0, 0.0, 0.0),
                Point3::new(6.0, 0.0, 0.3),
                Point3::new(6.5, 0.0, 1.0),
            ],
            None,
            &[0.0, 1.0],
            &[3, 3],
        );
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = curve(
            &[
                Point3::new(3.0, 0.0, 0.0),
                Point3::new(7.0, 0.0, 0.0),
                Point3::new(7.0, 0.0, 4.0),
            ],
            Some(&[1.0, w, 1.0]),
            &[0.0, 1.0],
            &[3, 3],
        );
        for (name, c, radius, count) in [("flank", &flank, 5.0, 1), ("arc", &arc, 5.0, 1)] {
            let found = curve_crossings(c, Point3::ZERO, Vec3::Z, radius, 0.0, 1.0, 1e-9)
                .unwrap()
                .unwrap();
            let expected = apart(c, radius);
            assert_eq!(found.len(), count, "{name}: {found:?}");
            assert_eq!(expected.len(), count, "{name}: {expected:?}");
            for (f, e) in found.iter().zip(&expected) {
                assert!((f - e).abs() <= 1e-12, "{name}: {f} against {e}");
                let p = c.evaluate_point(*f).unwrap();
                let off = Vec3::new(p.x, p.y, 0.0).length() - radius;
                assert!(off.abs() <= 1e-12, "{name}: {p:?}");
            }
        }
        // x = 5 + 2 cos θ = 6 at θ = 60°, where z = 2 sin θ = √3
        let ring = curve(
            &[
                Point3::new(7.0, 0.0, 0.0),
                Point3::new(7.0, 0.0, 2.0),
                Point3::new(5.0, 0.0, 2.0),
            ],
            Some(&[1.0, w, 1.0]),
            &[0.0, 1.0],
            &[3, 3],
        );
        let found = curve_crossings(&ring, Point3::ZERO, Vec3::Z, 6.0, 0.0, 1.0, 1e-9)
            .unwrap()
            .unwrap();
        let [one] = found.as_slice() else {
            panic!("{found:?}");
        };
        let p = ring.evaluate_point(*one).unwrap();
        assert!(
            (p.x - 6.0).abs() <= 1e-12 && (p.z - 3f64.sqrt()).abs() <= 1e-12,
            "{p:?}"
        );
        // a profile wholly on radius 5 (a wall on the cylinder) is no crossing: it goes the
        // general way, which reads the coincidence
        let on_radius = curve(
            &[
                Point3::new(5.0, 0.0, 0.0),
                Point3::new(5.0, 0.0, 0.5),
                Point3::new(5.0, 0.0, 1.0),
            ],
            None,
            &[0.0, 1.0],
            &[3, 3],
        );
        assert_eq!(
            curve_crossings(&on_radius, Point3::ZERO, Vec3::Z, 5.0, 0.0, 1.0, 1e-6).unwrap(),
            None
        );
        // the flank's nearest point to the axis is its start, x = 4: radius 3 is never reached
        assert_eq!(
            curve_crossings(&flank, Point3::ZERO, Vec3::Z, 3.0, 0.0, 1.0, 1e-9).unwrap(),
            Some(Vec::new())
        );
    }

    #[test]
    fn reparameterized_wall_trim_is_certified_on_the_whole_section() {
        let k = Kernel::default();
        let wall = Surface::from(Plane::create_canonical(&Axis2Placement::IDENTITY).unwrap());
        let trim = Curve::from(
            Line::create_line_segment(
                2,
                Point3::new(1.0, 0.5, 0.0),
                Point3::new(0.0, 0.5, 0.0),
                None,
            )
            .unwrap(),
        );
        let interval = Extent1d::from_min_max(2.0, 3.0);
        assert_ne!(trim.natural_interval(), interval);
        let section = |height| {
            Curve::from(
                Line::create_line_segment(
                    3,
                    Point3::new(1.0, 0.5, height),
                    Point3::new(0.0, 0.5, height),
                    Some(&interval),
                )
                .unwrap(),
            )
        };
        let tolerance = 1e-6;
        let aligned = wall_iso_trim(
            true,
            0.5,
            Extent1d::from_min_max(0.0, 1.0),
            true,
            interval,
            None,
        )
        .unwrap();
        assert_eq!(aligned.natural_interval(), interval);
        let lift = |height| {
            ignored(certified_lift(
                &k,
                &wall,
                &aligned,
                &section(height),
                interval,
                tolerance,
            ))
            .unwrap()
        };
        assert!((0.5 * tolerance..=tolerance).contains(&lift(0.5 * tolerance).unwrap()));
        assert!(lift(2.0 * tolerance).is_none());
    }

    #[test]
    fn clipped_screw_section_keeps_both_trims_on_the_space_curves_interval() {
        use crate::error::SolidError;
        use crate::surface::extend::Continuity;
        use crate::surface::procedural_sweep::{NormalOffsetSource, ScrewMotion};
        use crate::surface::side::BoxSide;
        use crate::surface::surface::exact_pieces::APPROXIMATE_NET_REASON;

        let k = Kernel::default();
        let tolerance = 2.5e-6;
        let source = NormalOffsetSource {
            points: [Point3::new(4.0, 0.0, -0.5), Point3::new(6.0, 0.0, 0.5)],
            parameters: [0.0, 1.0],
            distance: -0.2,
        };
        let motion = ScrewMotion::new(Point3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let (profile, _) = source
            .section(&motion)
            .unwrap()
            .approximate_profile(source.parameters, source.parameters, tolerance * 0.25)
            .unwrap();
        let start = 0.1;
        let span = 0.7;
        let mut sweep = ProceduralSweep::create_normal_offset(
            &profile,
            motion,
            &[start, start + span],
            &[span / 2.0],
            source,
        )
        .unwrap();
        let net = sweep
            .refined_normal_support(&k, None, tolerance, 128, 8192)
            .unwrap();
        // Clipping the high end of this non-zero turn interval rounds the standalone
        // UV line's end and the rational space curve's end one float apart.
        let mut domain = net.natural_uv_domain();
        domain.max.y -= 0.3;
        let mut wall = Surface::from(net);
        wall.set_sweep_definition(sweep);
        let cylinder = Surface::from(Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, -0.1),
            -Vec3::X,
            -Vec3::Y,
            5.0,
            0.0,
            360.0,
            2.0,
            false,
            false,
            false,
        ));
        let extension = cylinder
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Natural, 0.5)
            .unwrap()
            .surface;
        let cylinder_domain = extension.natural_uv_domain_with_nurb(&k).unwrap();
        for wall_first in [true, false] {
            let section = wall
                .offset_screw_cylinder_section(
                    &k,
                    &domain,
                    &cylinder,
                    &extension,
                    &cylinder_domain,
                    tolerance,
                    wall_first,
                )
                .unwrap()
                .unwrap();
            let [curve] = section.curves_3d.as_slice() else {
                panic!("expected one rail");
            };
            let [deviation] = section.deviations.as_slice() else {
                panic!("expected one certified bound");
            };
            assert!(*deviation <= tolerance);
            let ([Some(first)], [Some(second)]) = (
                section.surface1_uv_curves.as_slice(),
                section.surface2_uv_curves.as_slice(),
            ) else {
                panic!("expected one UV trim on each surface");
            };
            let (on_wall, on_cylinder) = if wall_first {
                (first, second)
            } else {
                (second, first)
            };
            let interval = curve.natural_interval();
            assert_eq!(on_wall.natural_interval(), interval);
            assert_eq!(on_cylinder.natural_interval(), interval);
            let (CurveKind::BSpline(rail), CurveKind::Line(trim)) = (curve.kind(), on_wall.kind())
            else {
                panic!("expected a spline rail and its bounded linear wall trim");
            };
            assert_eq!(
                rail.gw_nurb().unwrap().knots(),
                trim.base().gw_nurb().unwrap().knots(),
            );
            let mismatched_interval =
                Extent1d::from_min_max(interval.min(), interval.evaluate(0.5));
            let error = wall_iso_trim(false, 0.0, interval, false, mismatched_interval, Some(rail))
                .unwrap_err();
            assert_eq!(
                error.surface_failure(),
                Some(&SurfaceFailure::WallTrimRailKnotsIncompatible)
            );
            for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let t = interval.evaluate(fraction);
                let p = curve.evaluate_point(&k, t).unwrap();
                let uv = on_wall.evaluate_point(&k, t).unwrap();
                let mathematical = wall
                    .kept_sweep()
                    .unwrap()
                    .evaluate_definition_point(Point2::new(uv.x, uv.y))
                    .unwrap();
                assert!(p.distance(mathematical) <= *deviation);
                let uv = on_cylinder.evaluate_point(&k, t).unwrap();
                let q = extension
                    .evaluate_point(&k, Point2::new(uv.x, uv.y))
                    .unwrap();
                assert!(p.distance(q) <= *deviation);
            }
            // The net can certify this displaced rail by itself. Reserving the
            // exact wall's share leaves too little room for the same displacement.
            let sweep = wall.kept_sweep().unwrap();
            let SurfaceKind::BSpline(net) = wall.kind() else {
                panic!("expected fitted chart");
            };
            let chart = Surface::from(net.clone_exact_shared());
            let wall_error = wall_chart_error(sweep, on_wall).unwrap();
            let mut displaced = curve.copy(&k).unwrap();
            let mut translation = Axis2Placement::IDENTITY;
            translation.translate(Vec3::Z * (tolerance - 0.5 * wall_error));
            displaced.transform(&k, &translation, None).unwrap();
            assert!(certified_lift(&k, &chart, on_wall, &displaced, interval, tolerance).is_ok());
            assert!(
                prove_wall_trim(&k, sweep, &chart, on_wall, &displaced, tolerance)
                    .unwrap()
                    .is_none()
            );
            // The analytic trim itself must remain on the certified chart, including
            // an end just one float off it even if the space curve still fits.
            let reversed = on_wall.evaluate_point(&k, interval.min()).unwrap().y
                > on_wall.evaluate_point(&k, interval.max()).unwrap().y;
            let outside = wall_iso_trim(
                false,
                wall_profile_coordinate(sweep, on_wall).unwrap(),
                Extent1d::from_min_max(domain.min.y.next_down(), domain.max.y),
                reversed,
                interval,
                None,
            )
            .unwrap();
            assert!(certified_lift(&k, &chart, &outside, curve, interval, tolerance).is_ok());
            assert!(
                prove_wall_trim(&k, sweep, &chart, &outside, curve, tolerance)
                    .unwrap()
                    .is_none()
            );
            assert!(matches!(
                certified_lift(&k, &wall, on_wall, curve, interval, tolerance),
                Err(SolidError::Unsupported {
                    reason: APPROXIMATE_NET_REASON,
                    ..
                })
            ));
        }
    }
}
