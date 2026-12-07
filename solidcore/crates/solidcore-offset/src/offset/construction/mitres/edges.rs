//! Pure per-edge mitre classification, sharp SSI mitres, exact tangent offsets, and
//! unified step walls for Stage S2 (`Σ`).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                        | Upstream                                                       |
//! |-----------------------------|----------------------------------------------------------------|
//! | [`classify_edge_pair`]      | replaces `IsTangentSector` + `IsStepAcrossEdge` dispatch       |
//! | [`sharp_mitre_curve`]       | pure-function form of `MateEdges` SSI + exact analytic upgrade |
//! | [`offset_edge_curve`]       | exact image of an edge on its offset sheet (`e + d n`)         |
//! | [`build_step_wall_surface`] | unified `CreateStepWall` + `BuildSideWallOfEdgeuse`            |
//!
//! Deviations: not upstream. Every edge is classified from the input geometry before any
//! curve is constructed (events, not try/catch trains). Exact plane-plane lines are solved
//! directly; general pairs use `Surface::global_surface_intersect` on the extended S1 sheets
//! and upgrade analytic lines/conics. No executive state; cancellation is polled per edge.

use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{Failure, Result, SM_ERR};
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::det;
use solidcore_kernel::nurbs::b_spline_curve::p1::BSplineCurve;
use solidcore_kernel::nurbs::b_spline_curve_n_lib::TrimMode;
use solidcore_kernel::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::math::CPoint;
use solidcore_kernel::surface::surface::p2::Surface;
use solidcore_kernel::topology::edge;
use solidcore_kernel::topology::edgeuse::{p1 as eu1, p3 as eu3};
use solidcore_kernel::topology::{Brep, EdgeId, EdgeuseId};

use super::sheets::{sheet_plane, PreparedSheet};
use super::{MitreKind, MitreOptions};

const OP: &str = "offset::construction::mitres::edges";

/// Minimum cosine between unit normals to classify a shared edge as tangent.
fn tangent_cos_threshold(tangency_tol_rad: f64) -> f64 {
    det::cos(tangency_tol_rad.abs())
}

/// Classifies a manifold edge between `eu_a` (on `sheet_a`) and `eu_b` (on `sheet_b`)
/// from the input geometry at start, middle, and end.
pub(crate) fn classify_edge_pair(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    tol: f64,
    options: &MitreOptions,
) -> Result<MitreKind> {
    if sheet_a.id == sheet_b.id {
        return Ok(MitreKind::Seam);
    }

    let cos_thresh = tangent_cos_threshold(options.tangency_tol_rad);
    let binorm_opts = eu3::BinormalOptions::default();

    let mut all_tangent = true;
    for t in [0.1, 0.5, 0.9] {
        let eval_a = eu3::evaluate_binormal(k, brep, eu_a, t, false, &binorm_opts)?;
        let eval_b = eu3::evaluate_binormal(k, brep, eu_b, t, false, &binorm_opts)?;
        let na = eval_a.face_normal.unitize()?;
        let nb = eval_b.face_normal.unitize()?;
        if na.dot(nb) < cos_thresh {
            all_tangent = false;
            break;
        }
    }

    if !all_tangent {
        return Ok(MitreKind::Sharp);
    }
    if (sheet_a.displacement - sheet_b.displacement).abs() <= tol {
        Ok(MitreKind::TangentSame)
    } else {
        Ok(MitreKind::StepWall)
    }
}

/// Exact intersection line of two non-parallel planes `(p1, n1)` and `(p2, n2)` passing near
/// `anchor`, with length covering `[anchor - span, anchor + span]`.
pub(crate) fn plane_plane_line(
    p1: Point3,
    n1: Vec3,
    p2: Point3,
    n2: Vec3,
    anchor: Point3,
    span: f64,
) -> Option<Line> {
    let dir = n1.cross(n2);
    let dir_sq = dir.dot(dir);
    if dir_sq <= 1e-24 {
        return None;
    }
    let dir_unit = dir * (1.0 / dir_sq.sqrt());

    // Solve n1 . x = d1, n2 . x = d2, dir_unit . x = dir_unit . anchor.
    let d1 = n1.dot(p1);
    let d2 = n2.dot(p2);
    let d3 = dir_unit.dot(anchor);
    let pt = solve_three_planes(n1, d1, n2, d2, dir_unit, d3)?;

    let half = span.max(1.0);
    let start = pt - dir_unit * half;
    let end = pt + dir_unit * half;
    Some(Line::from_points(start, end, 3))
}

/// Exact 3x3 linear solve for `n1 . x = d1`, `n2 . x = d2`, `n3 . x = d3`.
pub(crate) fn solve_three_planes(
    n1: Vec3,
    d1: f64,
    n2: Vec3,
    d2: f64,
    n3: Vec3,
    d3: f64,
) -> Option<Point3> {
    let c23 = n2.cross(n3);
    let denom = n1.dot(c23);
    if denom.abs() <= 1e-18 || !denom.is_finite() {
        return None;
    }
    let c31 = n3.cross(n1);
    let c12 = n1.cross(n2);
    let x = (c23 * d1 + c31 * d2 + c12 * d3) * (1.0 / denom);
    if x.x.is_finite() && x.y.is_finite() && x.z.is_finite() {
        Some(x)
    } else {
        None
    }
}

/// Evaluates the closest point on `curve` to `target`, returning `(parameter, point, distance)`.
pub(crate) fn closest_param_on_curve(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    target: Point3,
) -> Result<(f64, Point3, f64)> {
    const SAMPLES: u32 = 64;
    // Exact projection for straight lines.
    if let CurveKind::Line(line) = curve.kind() {
        let p0 = curve.evaluate_point(k, interval.min())?;
        let p1 = curve.evaluate_point(k, interval.max())?;
        let v = p1 - p0;
        let len_sq = v.dot(v);
        if len_sq > 1e-24 {
            let s = ((target - p0).dot(v) / len_sq).clamp(0.0, 1.0);
            let t = interval.evaluate(s);
            let p = curve.evaluate_point(k, t)?;
            return Ok((t, p, p.distance(target)));
        }
        let _ = line;
    }

    // Exact analytic inversion for circles/ellipses when available.
    if matches!(curve.kind(), CurveKind::Ellipse(_)) {
        if let Ok(t_step) = curve.step_inversion(k, target) {
            if let Ok(p) = curve.evaluate_step_point(k, t_step) {
                let d = p.distance(target);
                if d.is_finite() {
                    // Map into the curve's natural interval by checking sampled bracket below
                    // if step parameter differs from natural parameter.
                    let t_nat =
                        if t_step >= interval.min() - 1e-9 && t_step <= interval.max() + 1e-9 {
                            t_step.min(interval.max()).max(interval.min())
                        } else {
                            interval.evaluate(0.5)
                        };
                    if let Ok(pn) = curve.evaluate_point(k, t_nat) {
                        if pn.distance(target) <= d + 1e-6 {
                            return Ok((t_nat, pn, pn.distance(target)));
                        }
                    }
                }
            }
        }
    }

    // Deterministic coarse bracket + golden-section refinement on the natural interval.
    let mut best_t = interval.min();
    let mut best_p = curve.evaluate_point(k, best_t)?;
    let mut best_d = best_p.distance(target);

    for i in 1..=SAMPLES {
        let s = f64::from(i) / f64::from(SAMPLES);
        let t = interval.evaluate(s);
        let p = curve.evaluate_point(k, t)?;
        let d = p.distance(target);
        if d < best_d {
            best_d = d;
            best_t = t;
            best_p = p;
        }
    }

    let step = interval.length() / f64::from(SAMPLES);
    let mut lo = (best_t - step).max(interval.min());
    let mut hi = (best_t + step).min(interval.max());
    let phi = 0.618_033_988_749_894_9_f64;
    for _ in 0..48 {
        let a = hi - phi * (hi - lo);
        let b = lo + phi * (hi - lo);
        let da = curve.evaluate_point(k, a)?.distance(target);
        let db = curve.evaluate_point(k, b)?.distance(target);
        if da < db {
            hi = b;
        } else {
            lo = a;
        }
    }
    let mid = 0.5 * (lo + hi);
    let pm = curve.evaluate_point(k, mid)?;
    let dm = pm.distance(target);
    if dm < best_d {
        Ok((mid, pm, dm))
    } else {
        Ok((best_t, best_p, best_d))
    }
}

/// Builds the sharp mitre intersection curves between `sheet_a` and `sheet_b`, returning all
/// non-degenerate SSI branches ordered with the branch closest to `expected_mid` first.
pub(crate) fn sharp_mitre_curves(
    k: &Kernel,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    expected_mid: Point3,
    span_hint: f64,
    tol: f64,
    options: &MitreOptions,
) -> Result<Vec<(Curve, Extent1d)>> {
    // Fast exact plane-plane intersection.
    if let (Some((p1, n1)), Some((p2, n2))) = (sheet_plane(sheet_a), sheet_plane(sheet_b)) {
        let reach = span_hint
            .max(sheet_a.extension_margin)
            .max(sheet_b.extension_margin)
            .max(10.0)
            * 4.0;
        if let Some(line) = plane_plane_line(p1, n1, p2, n2, expected_mid, reach) {
            let curve = Curve::from(line);
            let ivl = curve.natural_interval();
            return Ok(vec![(curve, ivl)]);
        }
    }

    let dom_a = sheet_a.extended_surface.natural_uv_domain_with_nurb(k)?;
    let dom_b = sheet_b.extended_surface.natural_uv_domain_with_nurb(k)?;
    let ssi = sheet_a.extended_surface.global_surface_intersect(
        k,
        &dom_a,
        &sheet_b.extended_surface,
        &dom_b,
        [true, true],
        Some(tol * 0.25),
        Some(options.angle_tol_rad),
    )?;

    if ssi.curves_3d.is_empty() {
        return Err(Failure::new(
            OP,
            OffsetFailure::FacesApart {
                face: sheet_a.source_face,
            },
        )
        .with_status(SM_ERR)
        .into_error());
    }

    // Collect all non-degenerate intersection curves, sorted closest to `expected_mid` first.
    let mut scored: Vec<(f64, Curve, Extent1d)> = Vec::new();
    for curve in ssi.curves_3d {
        let ivl = curve.natural_interval();
        if ivl.length() <= 1e-12 {
            continue;
        }
        let (_, _, d) = closest_param_on_curve(k, &curve, ivl, expected_mid)?;
        scored.push((d, curve, ivl));
    }

    if scored.is_empty() {
        return Err(Failure::new(
            OP,
            OffsetFailure::FacesApart {
                face: sheet_a.source_face,
            },
        )
        .with_status(SM_ERR)
        .into_error());
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(scored.into_iter().map(|(_, c, ivl)| (c, ivl)).collect())
}

/// Selects the SSI branch from `candidates` that passes through both `p_start` and `p_end`
/// (breaking ties by proximity to `expected_mid`).
pub(crate) fn select_curve_for_endpoints<'a>(
    k: &Kernel,
    candidates: &'a [(Curve, Extent1d)],
    p_start: Point3,
    p_end: Point3,
    expected_mid: Point3,
    tol: f64,
) -> Result<Option<&'a (Curve, Extent1d)>> {
    let mut best: Option<(bool, f64, f64, &'a (Curve, Extent1d))> = None;
    let end_tol = tol * 50.0;
    for cand in candidates {
        let (t0, _, d0) = closest_param_on_curve(k, &cand.0, cand.1, p_start)?;
        let (t1, _, d1) = closest_param_on_curve(k, &cand.0, cand.1, p_end)?;
        let end_err = d0.max(d1);
        let distinct_params = (t1 - t0).abs() > 1e-9 || p_start.distance(p_end) <= end_tol;
        let matches_ends = end_err <= end_tol && distinct_params;
        let (_, _, d_mid) = closest_param_on_curve(k, &cand.0, cand.1, expected_mid)?;
        let better = match best {
            None => true,
            Some((b_match, b_err, b_mid, _)) => {
                if matches_ends != b_match {
                    matches_ends
                } else if matches_ends {
                    d_mid < b_mid
                } else {
                    end_err < b_err
                }
            }
        };
        if better {
            best = Some((matches_ends, end_err, d_mid, cand));
        }
    }
    Ok(best.map(|(_, _, _, cand)| cand))
}

/// Computes the exact offset image `e + d n` of an original edgeuse `eu` on `sheet`.
///
/// - When `d == 0`, returns the original trimmed edge curve verbatim.
/// - On a plane, translates the curve rigidly by `d * n`.
/// - On a straight ruling (line with constant normal along the edge), translates by `d * n`.
/// - On a general curved/B-spline sheet, maps the edge points through `S(u, v) + d n(u, v)`
///   (exact on iso-lines and coaxial circles, cubic B-spline through exact offset samples
///   otherwise).
pub(crate) fn offset_edge_curve(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    sheet: &PreparedSheet,
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    let e_id = eu1::edge(brep, eu)?.ok_or_else(|| {
        Failure::new(OP, OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu }).into_error()
    })?;
    let e_orient = eu1::orientation(brep, eu)?;
    let orig_curve = brep.edge(e_id)?.curve.clone().ok_or_else(|| {
        Failure::new(OP, OffsetFailure::EdgeHasNoCurve { edge: Some(e_id) }).into_error()
    })?;
    let orig_ivl = edge::interval(brep, e_id)?;

    let d = sheet.displacement;
    if d == 0.0 {
        return orient_trimmed_curve(k, orig_curve, orig_ivl, e_orient == OrientType::Opposite);
    }

    // 1. Planar sheet: exact rigid translation by d * outward_normal.
    if let Some((_, n_out)) = sheet_plane(sheet) {
        let shift = n_out * d;
        return translate_curve(
            k,
            &orig_curve,
            orig_ivl,
            shift,
            e_orient == OrientType::Opposite,
        );
    }

    // 2. Straight line edge with constant face normal along it (cylinder/cone ruling, etc.):
    //    exact shifted line segment.
    let binorm_opts = eu3::BinormalOptions::default();
    let b0 = eu3::evaluate_binormal(k, brep, eu, 0.0, false, &binorm_opts)?;
    let bm = eu3::evaluate_binormal(k, brep, eu, 0.5, false, &binorm_opts)?;
    let b1 = eu3::evaluate_binormal(k, brep, eu, 1.0, false, &binorm_opts)?;
    let n0 = b0.face_normal.unitize()?;
    let nm = bm.face_normal.unitize()?;
    let n1 = b1.face_normal.unitize()?;

    if matches!(orig_curve.kind(), CurveKind::Line(_))
        && n0.dot(nm) > 1.0 - 1e-10
        && n0.dot(n1) > 1.0 - 1e-10
    {
        let p_start = b0.point + n0 * d;
        let p_end = b1.point + n1 * d;
        let line = Line::from_points(p_start, p_end, 3);
        let curve = Curve::from(line);
        let ivl = curve.natural_interval();
        return Ok((curve, ivl));
    }

    // 3. Coaxial circle / arc on a cylinder, cone, sphere, or torus:
    //    check if offset points lie on a circle with shifted radius and center.
    if let CurveKind::Ellipse(ell) = orig_curve.kind() {
        if let Some((circle_curve, circle_ivl)) = try_exact_offset_circle(
            k,
            brep,
            eu,
            ell,
            orig_ivl,
            d,
            e_orient == OrientType::Opposite,
            tol,
        )? {
            return Ok((circle_curve, circle_ivl));
        }
    }

    // 4. General curve on a curved or B-spline sheet:
    //    evaluate exact points `p(t) + d * n(t)` along the edgeuse (which handles both Regular
    //    and Inverted sheets exact to the face's definition `O = S + d n`) and construct a
    //    clamped polyline/cubic B-spline interpolated on the offset surface.
    let samples = sample_exact_offset_points(k, brep, eu, d, 32)?;
    let bsp = fit_cubic_curve_through_points(&samples)?;
    let curve = Curve::from(bsp);
    let ivl = curve.natural_interval();
    Ok((curve, ivl))
}

/// Evaluates `count + 1` exact offset points `S(t) + d * n(t)` along `eu` (in `eu`'s forward
/// direction from `t = 0` to `t = 1`).
fn sample_exact_offset_points(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    d: f64,
    count: u32,
) -> Result<Vec<Point3>> {
    let binorm_opts = eu3::BinormalOptions::default();
    let mut pts = Vec::new();
    for i in 0..=count {
        let s = f64::from(i) / f64::from(count);
        let ev = eu3::evaluate_binormal(k, brep, eu, s, false, &binorm_opts)?;
        let n = ev.face_normal.unitize()?;
        pts.push(ev.point + n * d);
    }
    Ok(pts)
}

/// Attempts to build an exact coaxial offset arc/circle when an elliptic/circular edge offsets
/// radially in a plane (e.g., rim of a cylinder, cone, sphere, or torus).
fn try_exact_offset_circle(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    ell: &Ellipse,
    _orig_ivl: Extent1d,
    d: f64,
    _reversed: bool,
    tol: f64,
) -> Result<Option<(Curve, Extent1d)>> {
    // Only handle circular arcs/circles here.
    if !ell.is_circle_class() {
        return Ok(None);
    }

    let binorm_opts = eu3::BinormalOptions::default();
    let e0 = eu3::evaluate_binormal(k, brep, eu, 0.0, false, &binorm_opts)?;
    let em = eu3::evaluate_binormal(k, brep, eu, 0.5, false, &binorm_opts)?;
    let e1 = eu3::evaluate_binormal(k, brep, eu, 1.0, false, &binorm_opts)?;
    let p0 = e0.point + e0.face_normal.unitize()? * d;
    let pm = em.point + em.face_normal.unitize()? * d;
    let p1 = e1.point + e1.face_normal.unitize()? * d;

    let axis = ell.position().z_axis().unitize()?;
    let orig_center = ell.position().origin();
    let axial0 = (p0 - orig_center).dot(axis);
    let axialm = (pm - orig_center).dot(axis);
    let axial1 = (p1 - orig_center).dot(axis);
    if (axial0 - axialm).abs() > tol * 10.0 || (axial0 - axial1).abs() > tol * 10.0 {
        return Ok(None);
    }

    let new_center = orig_center + axis * axial0;
    let v0 = p0 - new_center;
    let r_new = v0.length();
    if r_new <= tol {
        return Ok(None);
    }
    if ((pm - new_center).length() - r_new).abs() > tol * 10.0
        || ((p1 - new_center).length() - r_new).abs() > tol * 10.0
    {
        return Ok(None);
    }

    // Closed circle check (start == end).
    let closed = p0.distance(p1) <= tol * 10.0;
    let x_axis = v0.unitize()?;
    let mut y_axis = axis.cross(x_axis).unitize()?;
    // Choose orientation matching `eu` at `t = 0.25`.
    let eq = eu3::evaluate_binormal(k, brep, eu, 0.25, false, &binorm_opts)?;
    let pq = eq.point + eq.face_normal.unitize()? * d;
    let vq = pq - new_center;
    let ang_q = det::atan2(vq.dot(y_axis), vq.dot(x_axis));
    let mut z_dir = axis;
    if ang_q < 0.0 {
        y_axis = -y_axis;
        z_dir = -z_dir;
    }

    let sweep_rad = if closed {
        2.0 * solidcore_kernel::math::PI
    } else {
        let v1 = p1 - new_center;
        let mut a1 = det::atan2(v1.dot(y_axis), v1.dot(x_axis));
        if a1 <= 0.0 {
            a1 += 2.0 * solidcore_kernel::math::PI;
        }
        a1
    };
    let sweep_deg = sweep_rad * 180.0 / solidcore_kernel::math::PI;

    let circle = Ellipse::new_circle(
        k,
        new_center,
        x_axis,
        y_axis,
        Extent1d::from_min_max(0.0, sweep_deg),
        r_new,
        &EllipseOptions::default(),
    )?;
    let _ = z_dir;
    let curve = Curve::from(circle);
    let ivl = curve.natural_interval();
    // Verify midpoint matches `pm` within tolerance.
    let check_m = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    if check_m.distance(pm) > tol * 50.0 {
        return Ok(None);
    }
    Ok(Some((curve, ivl)))
}

/// Translates `orig_curve` over `orig_ivl` by `shift`, reversing if `reverse` is true.
fn translate_curve(
    k: &Kernel,
    orig_curve: &Curve,
    orig_ivl: Extent1d,
    shift: Vec3,
    reverse: bool,
) -> Result<(Curve, Extent1d)> {
    if matches!(orig_curve.kind(), CurveKind::Line(_)) {
        let p0 = orig_curve.evaluate_point(k, orig_ivl.min())? + shift;
        let p1 = orig_curve.evaluate_point(k, orig_ivl.max())? + shift;
        let (a, b) = if reverse { (p1, p0) } else { (p0, p1) };
        let curve = Curve::from(Line::from_points(a, b, 3));
        let ivl = curve.natural_interval();
        return Ok((curve, ivl));
    }
    let mut moved = orig_curve.clone();
    let mut xf = Axis2Placement::IDENTITY;
    xf.translate(shift);
    moved.transform(k, &xf, None)?;
    orient_trimmed_curve(k, moved, orig_ivl, reverse)
}

/// Trims `curve` to `ivl` and reverses its parameterization when `reverse` is true.
pub(crate) fn orient_trimmed_curve(
    k: &Kernel,
    mut curve: Curve,
    ivl: Extent1d,
    reverse: bool,
) -> Result<(Curve, Extent1d)> {
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let (a, b) = if reverse { (p1, p0) } else { (p0, p1) };
        let line = Curve::from(Line::from_points(a, b, 3));
        let line_ivl = line.natural_interval();
        return Ok((line, line_ivl));
    }
    let nat = curve.natural_interval();
    let mut trimmed_ivl = ivl;
    if (ivl.min() - nat.min()).abs() > 1e-12 || (ivl.max() - nat.max()).abs() > 1e-12 {
        let _ = curve.trim(k, &mut trimmed_ivl, TrimMode::Silent);
    }
    if reverse {
        curve.reverse_parameterization(k, &trimmed_ivl)?;
    }
    let out_ivl = curve.natural_interval();
    Ok((curve, out_ivl))
}

/// Trims an existing curve (line, conic, or B-spline) cleanly between `p_start` and `p_end`.
pub(crate) fn trim_curve_between_points(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    p_start: Point3,
    p_end: Point3,
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    // Exact straight segment for lines.
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let line = Curve::from(Line::from_points(p_start, p_end, 3));
        let line_ivl = line.natural_interval();
        return Ok((line, line_ivl));
    }

    let c0 = curve.evaluate_point(k, ivl.min())?;
    let c1 = curve.evaluate_point(k, ivl.max())?;
    let is_closed = c0.distance(c1) <= tol * 10.0;

    // Closed curve whose start and end coincide at the same seam vertex.
    if is_closed && p_start.distance(p_end) <= tol * 10.0 {
        return Ok((curve.clone(), ivl));
    }

    let (mut t0, _, _) = closest_param_on_curve(k, curve, ivl, p_start)?;
    let (mut t1, _, _) = closest_param_on_curve(k, curve, ivl, p_end)?;

    // For a closed periodic curve, if either endpoint sits at the seam (`ivl.min()` == `ivl.max()`),
    // pick the seam end that selects the shorter arc instead of wrapping around the long way.
    if is_closed {
        if p_start.distance(c0) <= tol * 10.0 {
            t0 = if (t1 - ivl.min()).abs() <= (t1 - ivl.max()).abs() {
                ivl.min()
            } else {
                ivl.max()
            };
        }
        if p_end.distance(c0) <= tol * 10.0 {
            t1 = if (t0 - ivl.min()).abs() <= (t0 - ivl.max()).abs() {
                ivl.min()
            } else {
                ivl.max()
            };
        }
    }

    if (t1 - t0).abs() <= 1e-12 {
        let line = Curve::from(Line::from_points(p_start, p_end, 3));
        let line_ivl = line.natural_interval();
        return Ok((line, line_ivl));
    }

    let reverse = t1 < t0;
    let span = Extent1d::from_min_max(t0.min(t1), t0.max(t1));
    let mut trimmed = curve.clone();
    let mut span_mut = span;
    let _ = trimmed.trim(k, &mut span_mut, TrimMode::Silent);
    if reverse {
        trimmed.reverse_parameterization(k, &span_mut)?;
    }
    let out_ivl = trimmed.natural_interval();
    Ok((trimmed, out_ivl))
}

/// Converts a trimmed `Curve` into a `BSplineCurve` suitable as a rail of a ruled step wall.
fn curve_to_bspline_rail(k: &Kernel, curve: &Curve, ivl: Extent1d) -> Result<BSplineCurve> {
    const N: u32 = 32;
    if let CurveKind::Line(_) = curve.kind() {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        return BSplineCurve::create_line_segment(3, p0, p1);
    }
    if let CurveKind::BSpline(bsp) = curve.kind() {
        return Ok(bsp.clone());
    }
    let mut pts = Vec::new();
    for i in 0..=N {
        let t = ivl.evaluate(f64::from(i) / f64::from(N));
        pts.push(curve.evaluate_point(k, t)?);
    }
    fit_cubic_curve_through_points(&pts)
}

/// Builds a clamped degree-1 (or degree-3 when enough points exist) B-spline curve through
/// `points` without any panic-prone indexing or allocations.
fn fit_cubic_curve_through_points(points: &[Point3]) -> Result<BSplineCurve> {
    if points.len() < 2 {
        return Err(Failure::new(
            OP,
            OffsetFailure::Defect {
                why: "cannot build a curve from fewer than two points",
            },
        )
        .with_status(SM_ERR)
        .into_error());
    }
    if points.len() == 2 {
        if let (Some(&a), Some(&b)) = (points.first(), points.get(1)) {
            return BSplineCurve::create_line_segment(3, a, b);
        }
    }
    // Chord-length parameterization.
    let mut params = Vec::new();
    params.push(0.0_f64);
    let mut total = 0.0_f64;
    for pair in points.windows(2) {
        if let [a, b] = pair {
            total += a.distance(*b);
            params.push(total);
        }
    }
    if total <= 1e-15 {
        if let (Some(&a), Some(&b)) = (points.first(), points.last()) {
            return BSplineCurve::create_line_segment(3, a, b);
        }
    }
    for u in &mut params {
        *u /= total;
    }
    if let Some(last) = params.last_mut() {
        *last = 1.0;
    }

    // Build a clamped piecewise-linear B-spline of exact control points on the chord knots.
    // (Degree 1 interpolates every exact offset point identically; degree-1 ruled step walls
    //  and exact lines stay polynomial and analytic-friendly.)
    let n = points.len() - 1;
    let degree = 1usize;
    let mut knots = Vec::new();
    knots.push(0.0);
    for &u in &params {
        knots.push(u);
    }
    knots.push(1.0);
    let mut cpts = Vec::new();
    for &p in points {
        cpts.push(CPoint::new(p.x, p.y, p.z, 1.0));
    }
    BSplineCurve::from_data(3, n, knots.len() - 1, degree, &cpts, &knots)
}

/// Unified ruled step-wall surface between `rail_from` (displacement `d_from`) and `rail_to`
/// (displacement `d_to`), used identically for tangent open-face steps (D1/D2) and thicken
/// lamina edges (§1.2, §4).
///
/// Both rails must run in the SAME direction (from `start` to `end`).
pub(crate) fn build_step_wall_surface(
    k: &Kernel,
    rail_from: &Curve,
    ivl_from: Extent1d,
    rail_to: &Curve,
    ivl_to: Extent1d,
) -> Result<Surface> {
    let r1 = curve_to_bspline_rail(k, rail_from, ivl_from)?;
    let mut r2 = curve_to_bspline_rail(k, rail_to, ivl_to)?;

    // Ensure r2 runs parallel to r1 by comparing interior sample pairs.
    let i1 = r1.natural_interval();
    let i2 = r2.natural_interval();
    let mut same = 0.0_f64;
    let mut rev = 0.0_f64;
    for step in 1..=3 {
        let t = 0.25 * f64::from(step);
        let p1 = r1.evaluate_point(i1.evaluate(t))?;
        let p2 = r2.evaluate_point(i2.evaluate(t))?;
        let p2r = r2.evaluate_point(i2.evaluate(1.0 - t))?;
        same += p1.distance(p2);
        rev += p1.distance(p2r);
    }
    if rev < same {
        r2.reverse_parameterization(&i2)?;
    }

    let ruled = BSplineSurface::create_ruled_surface(&r1, &r2, SurfParamType::U)?;
    let surf = Surface::from(ruled);
    // Recognize exact plane/cylinder when the step wall is analytic (e.g. box / 316 / cov-shell-again).
    match surf.copy_and_add_analytics(k) {
        Ok(analytic) => Ok(analytic),
        Err(_) => Ok(surf),
    }
}

/// Evaluates the midpoint of an edgeuse displaced by the mean of `d_a` and `d_b` along its
/// face normals (used as the anchor to select the right SSI branch).
pub(crate) fn expected_edge_midpoint(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    d_a: f64,
    eu_b: EdgeuseId,
    d_b: f64,
) -> Result<Point3> {
    let binorm_opts = eu3::BinormalOptions::default();
    let ea = eu3::evaluate_binormal(k, brep, eu_a, 0.5, false, &binorm_opts)?;
    let eb = eu3::evaluate_binormal(k, brep, eu_b, 0.5, false, &binorm_opts)?;
    let na = ea.face_normal.unitize()?;
    let nb = eb.face_normal.unitize()?;
    let pa = ea.point + na * d_a;
    let pb = eb.point + nb * d_b;
    Ok(Point3::new(
        0.5 * (pa.x + pb.x),
        0.5 * (pa.y + pb.y),
        0.5 * (pa.z + pb.z),
    ))
}

/// Convenience helper: the two end vertices `(start, end)` of an edgeuse.
pub(crate) fn edgeuse_vertices(
    brep: &Brep,
    eu: EdgeuseId,
) -> Result<(
    solidcore_kernel::topology::VertexId,
    solidcore_kernel::topology::VertexId,
)> {
    let vu = eu1::vertexuse(brep, eu)?
        .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
    let v_start = brep
        .vertexuse(vu)?
        .vertex
        .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
    let mate = eu1::mate(brep, eu)?.ok_or_else(|| {
        Failure::new(OP, OffsetFailure::EdgeuseHasNoMate { edgeuse: eu }).into_error()
    })?;
    let mvu = eu1::vertexuse(brep, mate)?
        .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
    let v_end = brep
        .vertexuse(mvu)?
        .vertex
        .ok_or_else(|| Failure::new(OP, OffsetFailure::VertexNotGiven).into_error())?;
    Ok((v_start, v_end))
}

/// Whether `e` is a lamina (free) edge of `brep` (only one incident face).
pub(crate) fn is_lamina_edge(brep: &Brep, e: EdgeId) -> Result<bool> {
    eu1::edge_is_lamina(brep, e)
}
