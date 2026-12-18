//! Direct exact subtraction of a coaxial external screw-sweep groove tool from a simple analytic
//! cylindrical shaft.
//!
//! When the first operand is a closed 3-face analytic cylinder solid (one full-turn cylindrical
//! wall and two planar circular end caps) and the second operand is a coaxial external screw-sweep
//! groove tool whose end caps lie strictly outside the shaft (two joined constant-radius linear
//! flanks, half-turn root and outer cylinders, and an optional single linear outward runout
//! section), every face, edge, vertex and UV trim curve of `A \ B` is determined directly:
//!
//! - Outer tool faces strictly outside the shaft cylinder are skipped.
//! - Interior root cylinders strictly between the shaft's end caps are kept verbatim with flipped
//!   orientation; root cylinders straddling an end cap are clipped analytically by the cap plane.
//! - Main constant-radius flanks are intersected with the shaft cylinder via their exact iso
//!   curves (`BSplineSurface::create_iso_parametric_curve`), split at the cylinder seam, and
//!   pulled back onto the cylinder via exact rational UV drops (`Surface::drop_curve`).
//! - Cap-plane crossings and optional runout flank crossings use narrow-domain
//!   `Surface::global_surface_intersect`, avoiding full-body topology intersection, 62-edge curve
//!   classification, and repeated face imprinting.
//! - Crest cylinder ribbons (including seam slits and cap-clipped runout corners) are extracted
//!   directly as closed cycles of directed half-edges in the cylinder's unrolled 2D UV rectangle.
//! - Topology is assembled once through [`make_topology_from_data`], preserving all face and edge
//!   attributes (provenance history tags, colors, etc.) and tolerances.
//!
//! Any unsupported geometry, degeneracy, or verification mismatch returns `Ok(None)` without
//! modifying either operand, so the caller falls back cleanly to the general Boolean merge.

// Range guards use NaN-safe negations (`!(x > y)`), matching `surface::procedural_sweep`.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::curve::curve::Curve;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{approx_tol_3d, SmallTopoType, ZONE_TOL_3D};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::procedural_sweep::{Motion, ProceduralSweep};
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as brep_p1;
use crate::topology::brep::p10::{
    make_topology_from_data, MakeTopologyOptions, TopologyEnv, HEALER_VERSION,
};
use crate::topology::brep_data::{
    BrepData, DataSourceType, EdgeData, EuData, FaceData, FaceuseData, Keyed, LoopData, RegionData,
    ShellData, TopologyData, VertexData, NO_OBJECT, UNSURE,
};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse::{self, notify_ref};
use crate::topology::topology::NotifyRecords;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

const OP: &str = "boolean::shaft_cut";

/// Bisection steps for monotonic parameter root finding.
const BISECTIONS: usize = 80;

fn undefined_topo() -> TopologyData {
    TopologyData {
        flags: 0,
        user_index1: 0,
        user_index2: 0,
        ..TopologyData::default()
    }
}

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// 2D straight-line B-spline from `p0` to `p1` parameterized over `ivl`.
fn uv_line(p0: Point2, p1: Point2, ivl: Extent1d) -> Result<Curve> {
    let pts = [Point3::new(p0.x, p0.y, 0.0), Point3::new(p1.x, p1.y, 0.0)];
    let bs = BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 1,
        control_points: &pts,
        form: BSplineCurveForm::PolylineForm,
        knot_multiplicities: &[2, 2],
        knots: &[ivl.min(), ivl.max()],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    Ok(Curve::from(bs))
}

/// Reads whether `face`'s natural (`Same`) normal points outward into the void region of a
/// 2-region closed solid B-rep.
fn face_outward_same(b: &Brep, face: FaceId) -> Result<Option<bool>> {
    let Some(fu_id) = b.face(face)?.faceuse else {
        return Ok(None);
    };
    let Some(shell_id) = b.faceuse(fu_id)?.shell else {
        return Ok(None);
    };
    let Some(region_id) = b.shell(shell_id)?.region else {
        return Ok(None);
    };
    Ok(Some(b.region(region_id)?.is_void == 1))
}

type LoopEdge = (EdgeId, bool, Option<Curve>);

/// Returns the single outer loop's `(edge_id, forward, uv_curve)` list from `face`'s upward
/// (`Same`) faceuse, or `None` if the face does not have exactly one edge loop.
fn single_loop_edgeuses(b: &Brep, face: FaceId) -> Result<Option<Vec<LoopEdge>>> {
    let Some(fu_id) = b.face(face)?.faceuse else {
        return Ok(None);
    };
    let loopuses = &b.faceuse(fu_id)?.loopuses;
    if loopuses.len() != 1 {
        return Ok(None);
    }
    let Some(&lu) = loopuses.first() else {
        return Ok(None);
    };
    if !loopuse::is_edge_loopuse(b, lu)? {
        return Ok(None);
    }
    let eus = loopuse::edgeuses(b, lu, None, None)?;
    if eus.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(eus.len());
    for eu in eus {
        let Some(eid) = eu1::edge(b, eu)? else {
            return Ok(None);
        };
        let fwd = eu1::orientation(b, eu)? == OrientType::Same;
        let (uv, _) = eu1::uv_trim_curve(b, eu)?;
        out.push((eid, fwd, uv.cloned()));
    }
    Ok(Some(out))
}

/// Endpoints of an edge in `b`, along with its vertex IDs `(start_vid, end_vid)`.
fn edge_endpoints(
    k: &Kernel,
    b: &Brep,
    eid: EdgeId,
) -> Result<Option<(VertexId, VertexId, Point3, Point3)>> {
    let e = b.edge(eid)?;
    let Some(curve) = e.curve.as_ref() else {
        return Ok(None);
    };
    let (Some(v0), Some(v1)) = crate::topology::edge::start_end_vertices(b, eid)? else {
        return Ok(None);
    };
    let p0 = curve.evaluate_point(k, e.interval.min())?;
    let p1 = curve.evaluate_point(k, e.interval.max())?;
    Ok(Some((v0, v1, p0, p1)))
}

/// Monotone bisection for `f(t) == target` on `[t_lo, t_hi]`.
fn bisect_monotone(
    mut f: impl FnMut(f64) -> Result<f64>,
    mut a: f64,
    mut b: f64,
    target: f64,
) -> Result<Option<f64>> {
    let fa = f(a)? - target;
    let fb = f(b)? - target;
    if !(fa.is_finite() && fb.is_finite()) {
        return Ok(None);
    }
    if fa == 0.0 {
        return Ok(Some(a));
    }
    if fb == 0.0 {
        return Ok(Some(b));
    }
    if (fa > 0.0) == (fb > 0.0) {
        return Ok(None);
    }
    let mut fa_pos = fa > 0.0;
    for _ in 0..BISECTIONS {
        let mid = 0.5 * a + 0.5 * b;
        if mid == a || mid == b {
            break;
        }
        let fm = f(mid)? - target;
        if !fm.is_finite() {
            return Ok(None);
        }
        if fm == 0.0 {
            return Ok(Some(mid));
        }
        if (fm > 0.0) == fa_pos {
            a = mid;
            fa_pos = fm > 0.0;
        } else {
            b = mid;
        }
    }
    Ok(Some(0.5 * a + 0.5 * b))
}

/// Drops `curve` onto `surface` over `domain`, requiring exactly one resulting UV curve with
/// matching parameter interval.
fn drop_single_uv(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    ivl: Extent1d,
    tol: f64,
) -> Result<Option<Curve>> {
    // Solve on standalone supports over the supplied domains. Borrowing the
    // face-owned originals here would require the original face cache.
    let Some(res) = ignored(
        surface
            .clone()
            .drop_curve::<NoObject>(k, domain, curve, &ivl, tol, false, None, false),
    )?
    else {
        return Ok(None);
    };
    let mut dropped = res.uv_curves;
    if dropped.len() != 1 {
        return Ok(None);
    }
    let Some(uv) = dropped.pop() else {
        return Ok(None);
    };
    let uv_ivl = uv.natural_interval();
    let scale = 1.0 + ivl.min().abs().max(ivl.max().abs());
    if (uv_ivl.min() - ivl.min()).abs() > 1e-8 * scale
        || (uv_ivl.max() - ivl.max()).abs() > 1e-8 * scale
    {
        return Ok(None);
    }
    Ok(Some(uv))
}

/// Trims a 3D curve and optional companion UV curve to `[t0, t1]` with matching intervals.
fn trim_curve_pair(
    k: &Kernel,
    curve: &Curve,
    uv: Option<&Curve>,
    t0: f64,
    t1: f64,
) -> Result<Option<(Curve, Extent1d, Option<Curve>)>> {
    if !(t0 < t1 && t0.is_finite() && t1.is_finite()) {
        return Ok(None);
    }
    let mut c = curve.copy(k)?;
    let mut ivl = Extent1d::from_min_max(t0, t1);
    if ignored(c.trim(k, &mut ivl, TrimMode::Silent))?.is_none() {
        return Ok(None);
    }
    let scale = 1.0 + t0.abs().max(t1.abs());
    if (ivl.min() - t0).abs() > 1e-7 * scale || (ivl.max() - t1).abs() > 1e-7 * scale {
        return Ok(None);
    }
    let c_ivl = c.natural_interval();
    let trimmed_uv = if let Some(u) = uv {
        let mut uc = u.copy(k)?;
        let mut u_ivl = c_ivl;
        if ignored(uc.trim(k, &mut u_ivl, TrimMode::Silent))?.is_none() {
            return Ok(None);
        }
        let actual = uc.natural_interval();
        if (actual.min() - c_ivl.min()).abs() > 1e-7 * scale
            || (actual.max() - c_ivl.max()).abs() > 1e-7 * scale
        {
            return Ok(None);
        }
        Some(uc)
    } else {
        None
    };
    Ok(Some((c, c_ivl, trimmed_uv)))
}

/// A proved bound on how far the trim `uv` on `surface` lies from `curve` at equal parameters
/// over `ivl`, `sup |S(uv(t)) - curve(t)|` for the surface S the face stands for, enclosed with
/// its rounding ([`trim_same_parameter_gap_bound_within`]), never sampled. A wall kept as a
/// definition's net (a screw sweep's) is enclosed on its net, within `limit` of it, and the
/// net's certified distance from the definition is added, as the B-rep's trim cover adds it
/// (`topology::brep::p2::kept_trim_gap`); a net kept as a label only is its own surface. Any
/// other surface's trim is enclosed within `limit`. `None` where that is not proved: the direct
/// cut then declines.
///
/// # Errors
///
/// The enclosure's: cancellation and the kernel's unported statuses.
fn proved_trim_gap(
    k: &Kernel,
    surface: &Surface,
    uv: &Curve,
    curve: &Curve,
    ivl: Extent1d,
    limit: f64,
) -> Result<Option<f64>> {
    let net_chart;
    let (chart, net_bound) = match (surface.procedural_definition(), surface.kind()) {
        (None, _) => (surface, 0.0),
        (Some(definition), SurfaceKind::BSpline(net)) => {
            net_chart = Surface::from(net.clone_exact());
            (&net_chart, definition.bound())
        }
        (Some(_), _) => return Ok(None),
    };
    if !(limit > 0.0 && net_bound.is_finite() && net_bound >= 0.0) {
        return Ok(None);
    }
    let Some(gap) = trim_same_parameter_gap_bound_within(
        k,
        chart,
        curve,
        uv,
        [ivl.min(), ivl.max()],
        1e-3 * limit,
        [limit, limit],
        None,
    )?
    else {
        return Ok(None);
    };
    if !(gap <= limit) {
        return Ok(None);
    }
    if net_bound == 0.0 {
        return Ok(Some(gap));
    }
    // (the sum's rounding, covered)
    let bound = (gap + net_bound) * (1.0 + 4.0 * f64::EPSILON);
    Ok(bound.is_finite().then_some(bound))
}

/// Checks whether a lifted UV curve agrees with a 3D curve at start, quarter, middle, three-quarter
/// and end parameters, returning the maximum deviation observed. A quick choice between
/// candidate trims only: no trim is accepted on it ([`proved_trim_gap`]).
fn sample_uv_gap(
    k: &Kernel,
    surface: &Surface,
    uv: &Curve,
    curve: &Curve,
    ivl: Extent1d,
) -> Result<f64> {
    let mut max_gap = 0.0_f64;
    for frac in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let t = ivl.min() + frac * (ivl.max() - ivl.min());
        let p3 = curve.evaluate_point(k, t)?;
        let p2 = uv.evaluate_point(k, t)?;
        let s3 = surface.evaluate_point(k, Point2::new(p2.x, p2.y))?;
        let d = p3.distance(s3);
        if !d.is_finite() {
            return Ok(f64::INFINITY);
        }
        max_gap = max_gap.max(d);
    }
    Ok(max_gap)
}

/// Signed 2D area of a closed UV loop sampled along its trim curves (positive = CCW).
fn sampled_uv_loop_area(
    k: &Kernel,
    edges: &[(usize, bool, Option<Curve>)],
    edge_ivls: &[Extent1d],
) -> Result<f64> {
    let mut pts = Vec::new();
    for &(eid, fwd, ref uv_opt) in edges {
        let Some(uv) = uv_opt.as_ref() else {
            return Ok(0.0);
        };
        let Some(&ivl) = edge_ivls.get(eid) else {
            return Ok(0.0);
        };
        let steps = 8_usize;
        for s in 0..steps {
            let frac = s as f64 / steps as f64;
            let t = if fwd {
                ivl.min() + frac * (ivl.max() - ivl.min())
            } else {
                ivl.max() - frac * (ivl.max() - ivl.min())
            };
            let p = uv.evaluate_point(k, t)?;
            pts.push(Point2::new(p.x, p.y));
        }
    }
    if pts.len() < 3 {
        return Ok(0.0);
    }
    let mut twice = 0.0_f64;
    for i in 0..pts.len() {
        let Some(&a) = pts.get(i) else {
            continue;
        };
        let Some(&b) = pts.get((i + 1) % pts.len()) else {
            continue;
        };
        twice += a.x * b.y - b.x * a.y;
    }
    Ok(0.5 * twice)
}

// ---- Shaft recognition ------------------------------------------------------------------

struct CapInfo {
    face: FaceId,
    edge: EdgeId,
    surface: Surface,
    dom: Extent2d,
    outward_same: bool,
    edge_fwd: bool,
}

struct ShaftInfo {
    f_cyl: FaceId,
    e_seam: EdgeId,
    cyl_surface: Surface,
    cyl_dom: Extent2d,
    cyl_outward_same: bool,
    bot: CapInfo,
    top: CapInfo,
    c_origin: Point3,
    c_x: Vec3,
    c_y: Vec3,
    c_axis: Vec3,
    radius: f64,
    z_lo: f64,
    z_hi: f64,
    u_min: f64,
    u_max: f64,
    v_min: f64,
    v_max: f64,
}

impl ShaftInfo {
    fn z_of(&self, p: Point3) -> f64 {
        (p - self.c_origin).dot(self.c_axis)
    }

    fn r_of(&self, p: Point3) -> f64 {
        let w = p - self.c_origin;
        (w - self.c_axis * w.dot(self.c_axis)).length()
    }

    fn v_of_z(&self, z: f64) -> f64 {
        self.v_min + (z - self.z_lo) * (self.v_max - self.v_min) / (self.z_hi - self.z_lo)
    }

    fn angle_from_seam(&self, p: Point3) -> f64 {
        let w = p - self.c_origin;
        det::atan2(w.dot(self.c_y), w.dot(self.c_x)).rem_euclid(TAU)
    }

    fn angle_opposite_seam(&self, p: Point3) -> f64 {
        let w = p - self.c_origin;
        // Opposite seam is -c_x; angle wraps from -pi to +pi right at the seam (+c_x).
        det::atan2(w.dot(-self.c_y), w.dot(-self.c_x))
    }

    fn u_of_point(&self, k: &Kernel, p: Point3) -> Result<Option<f64>> {
        let SurfaceKind::Cone(cyl) = self.cyl_surface.kind() else {
            return Ok(None);
        };
        let deg = self.angle_from_seam(p).to_degrees();
        let h = self.z_of(p);
        let uv = cyl.convert_uv_from_step_to_nurbs(k, Point2::new(deg, h))?;
        Ok(uv.x.is_finite().then_some(uv.x))
    }

    fn analyze(k: &Kernel, b: &Brep) -> Result<Option<Self>> {
        if b.face_list().len() != 3 || b.edge_list().len() != 3 || b.vertex_list().len() != 2 {
            return Ok(None);
        }
        let regions = brep_p1::regions(b, None)?;
        if regions.len() != 2 {
            return Ok(None);
        }
        let mut f_cyl = None;
        let mut planes = Vec::new();
        for &f in b.face_list() {
            let Some(surf) = face2::surface(b, f)? else {
                return Ok(None);
            };
            match surf.kind() {
                SurfaceKind::Cone(c) if c.is_cylinder() => {
                    if f_cyl.is_some() {
                        return Ok(None);
                    }
                    f_cyl = Some(f);
                }
                SurfaceKind::Plane(_) => planes.push(f),
                _ => return Ok(None),
            }
        }
        let (Some(f_cyl), [p_a, p_b]) = (f_cyl, planes.as_slice()) else {
            return Ok(None);
        };
        let Some(cyl_outward_same) = face_outward_same(b, f_cyl)? else {
            return Ok(None);
        };
        if !cyl_outward_same {
            return Ok(None);
        }
        let Some(cyl_surf_ref) = face2::surface(b, f_cyl)? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cone) = cyl_surf_ref.kind() else {
            return Ok(None);
        };
        let canonical = cone.canonical();
        if canonical.swap_uv || canonical.inside_out || !(canonical.radius > 0.0) {
            return Ok(None);
        }
        let c_origin = canonical.origin.origin();
        let c_x = canonical.origin.x_axis();
        let c_y = canonical.origin.y_axis();
        let c_axis = canonical.origin.z_axis();
        if (c_x.cross(c_y) - c_axis).length() > 1e-9 {
            return Ok(None);
        }
        let radius = canonical.radius;
        let cyl_dom = face2::uv_domain(b, f_cyl)?;
        let (u_min, u_max) = (cyl_dom.u_interval().min(), cyl_dom.u_interval().max());
        let (v_min, v_max) = (cyl_dom.v_interval().min(), cyl_dom.v_interval().max());
        if !(u_max > u_min && v_max > v_min) {
            return Ok(None);
        }
        let cyl_surface = cyl_surf_ref.copy(k)?;
        let natural = cyl_surface.natural_uv_domain_with_nurb(k)?;
        let slack = 1e-10 * (1.0 + u_max.abs().max(u_min.abs()));
        if (u_min - natural.u_interval().min()).abs() > slack
            || (u_max - natural.u_interval().max()).abs() > slack
        {
            return Ok(None);
        }
        // Verify full-turn closure at the seam and right-handed angular + axial orientation.
        let p_u0 = cyl_surface.evaluate_point(k, Point2::new(u_min, v_min))?;
        let p_u1 = cyl_surface.evaluate_point(k, Point2::new(u_max, v_min))?;
        let p_uq =
            cyl_surface.evaluate_point(k, Point2::new(u_min + 0.25 * (u_max - u_min), v_min))?;
        let p_hi = cyl_surface.evaluate_point(k, Point2::new(u_min, v_max))?;
        let p_mid = cyl_surface.evaluate_point(k, Point2::new(u_min, 0.5 * (v_min + v_max)))?;
        let scale = 1.0 + radius + p_u0.length() + p_hi.length();
        if p_u0.distance(p_u1) > 1e-10 * scale {
            return Ok(None);
        }
        let r0 = (p_u0 - c_origin) - c_axis * (p_u0 - c_origin).dot(c_axis);
        let rq = (p_uq - c_origin) - c_axis * (p_uq - c_origin).dot(c_axis);
        if (r0 - c_x * radius).length() > 1e-9 * scale || rq.dot(c_y) <= 0.0 {
            return Ok(None);
        }
        let z_lo = (p_u0 - c_origin).dot(c_axis);
        let z_hi = (p_hi - c_origin).dot(c_axis);
        let z_mid = (p_mid - c_origin).dot(c_axis);
        if !(z_hi > z_lo + 1e-6) || (z_mid - 0.5 * (z_lo + z_hi)).abs() > 1e-9 * scale {
            return Ok(None);
        }

        // Check cylinder loop has 4 edgeuses (seam used twice + two cap circles).
        let Some(cyl_eus) = single_loop_edgeuses(b, f_cyl)? else {
            return Ok(None);
        };
        if cyl_eus.len() != 4 {
            return Ok(None);
        }
        let mut edge_counts: BTreeMap<EdgeId, usize> = BTreeMap::new();
        for &(eid, _, _) in &cyl_eus {
            *edge_counts.entry(eid).or_default() += 1;
        }
        let mut e_seam = None;
        for (&eid, &cnt) in &edge_counts {
            if cnt == 2 {
                if e_seam.is_some() {
                    return Ok(None);
                }
                e_seam = Some(eid);
            }
        }
        let Some(e_seam) = e_seam else {
            return Ok(None);
        };

        // Identify bottom and top planar caps.
        let mut bot_cap = None;
        let mut top_cap = None;
        for pf in [*p_a, *p_b] {
            let Some(psurf) = face2::surface(b, pf)? else {
                return Ok(None);
            };
            let SurfaceKind::Plane(plane) = psurf.kind() else {
                return Ok(None);
            };
            let (porig, pnorm, _) = plane.is_planar();
            if pnorm.cross(c_axis).length() > 1e-9 {
                return Ok(None);
            }
            let Some(out_same) = face_outward_same(b, pf)? else {
                return Ok(None);
            };
            let Some(peus) = single_loop_edgeuses(b, pf)? else {
                return Ok(None);
            };
            let &[(cap_eid, cap_fwd, _)] = peus.as_slice() else {
                return Ok(None);
            };
            let z_plane = (porig - c_origin).dot(c_axis);
            let outward_n = if out_same { pnorm } else { -pnorm };
            if (z_plane - z_lo).abs() <= 1e-9 * scale && outward_n.dot(c_axis) < -0.999 {
                bot_cap = Some(CapInfo {
                    face: pf,
                    edge: cap_eid,
                    surface: psurf.copy(k)?,
                    dom: face2::uv_domain(b, pf)?,
                    outward_same: out_same,
                    edge_fwd: cap_fwd,
                });
            } else if (z_plane - z_hi).abs() <= 1e-9 * scale && outward_n.dot(c_axis) > 0.999 {
                top_cap = Some(CapInfo {
                    face: pf,
                    edge: cap_eid,
                    surface: psurf.copy(k)?,
                    dom: face2::uv_domain(b, pf)?,
                    outward_same: out_same,
                    edge_fwd: cap_fwd,
                });
            } else {
                return Ok(None);
            }
        }
        let (Some(bot), Some(top)) = (bot_cap, top_cap) else {
            return Ok(None);
        };
        let Some((vs_b, ve_b, _, _)) = edge_endpoints(k, b, bot.edge)? else {
            return Ok(None);
        };
        let Some((vs_t, ve_t, _, _)) = edge_endpoints(k, b, top.edge)? else {
            return Ok(None);
        };
        if vs_b != ve_b || vs_t != ve_t || vs_b == vs_t {
            return Ok(None);
        }

        Ok(Some(Self {
            f_cyl,
            e_seam,
            cyl_surface,
            cyl_dom,
            cyl_outward_same,
            bot,
            top,
            c_origin,
            c_x,
            c_y,
            c_axis,
            radius,
            z_lo,
            z_hi,
            u_min,
            u_max,
            v_min,
            v_max,
        }))
    }
}

// ---- Tool recognition -------------------------------------------------------------------

struct FlankFaceInfo {
    face: FaceId,
    outward_same: bool,
    /// `0.0` if root is at `u = 0` (`u` runs inward -> outward), `1.0` if root is at `u = 1`.
    u_root: f64,
    /// Exact `u` parameter where constant-radius flank crosses shaft radius `R`.
    u_at_r: f64,
    v_lo: f64,
    v_hi: f64,
}

struct RunoutInfo {
    flank_lo: FlankFaceInfo,
    flank_hi: FlankFaceInfo,
    root_face: FaceId,
    root_outward_same: bool,
    v_lo: f64,
    v_hi: f64,
}

struct ToolInfo {
    axial_pitch: f64,
    r_root: f64,
    main_lo: FlankFaceInfo,
    main_hi: FlankFaceInfo,
    root_cyls: Vec<FaceId>,
    runout: Option<RunoutInfo>,
}

/// Checks if a `ProceduralSweep` has zero radial displacement on `[v_lo, v_hi]`.
fn law_is_zero_on(sweep: &ProceduralSweep, v_lo: f64, v_hi: f64) -> bool {
    let Motion::Screw(m) = sweep.motion() else {
        return false;
    };
    let Some(law) = m.law() else {
        return true;
    };
    if law.offset(v_lo) != 0.0 || law.offset(v_hi) != 0.0 {
        return false;
    }
    !law.angles()
        .iter()
        .zip(law.offsets())
        .any(|(&a, &d)| v_lo < a && a < v_hi && d != 0.0)
}

/// Checks if a `ProceduralSweep` has a single strictly increasing outward linear radial law on
/// `[v_lo, v_hi]` starting at `0` and reaching at least `needed_offset`.
fn law_is_outward_runout(
    sweep: &ProceduralSweep,
    v_lo: f64,
    v_hi: f64,
    needed_offset: f64,
) -> bool {
    let Motion::Screw(m) = sweep.motion() else {
        return false;
    };
    let Some(law) = m.law() else {
        return false;
    };
    let d0 = law.offset(v_lo);
    let d1 = law.offset(v_hi);
    if d0.abs() > 1e-12 || !(d1 > needed_offset) {
        return false;
    }
    // Single linear segment: no interior break strictly inside (v_lo, v_hi).
    !law.angles()
        .iter()
        .any(|&a| a > v_lo + 1e-9 && a < v_hi - 1e-9)
}

/// Checks whether a sweep profile is a linear segment over `[0, 1]` and returns its endpoints.
fn linear_profile_ends(profile: &BSplineCurve) -> Result<Option<(Point3, Point3)>> {
    let ivl = profile.natural_interval();
    // Two controls with equal weights are affine. Endpoint and midpoint
    // agreement alone cannot establish that for a higher-order profile.
    if ivl.min() != 0.0
        || ivl.max() != 1.0
        || profile.degree()? != 1
        || profile.control_points()?.len() != 2
        || profile.is_rational()?
    {
        return Ok(None);
    }
    Ok(Some((
        profile.evaluate_point(0.0)?,
        profile.evaluate_point(1.0)?,
    )))
}

impl ToolInfo {
    fn analyze(k: &Kernel, b: &Brep, shaft: &ShaftInfo, zone: f64) -> Result<Option<Self>> {
        let regions = brep_p1::regions(b, None)?;
        if regions.len() != 2 {
            return Ok(None);
        }
        let margin = 20.0 * zone;
        let axis_tol = 1e-3 * zone;

        let mut radial_dir: Option<Vec3> = None;
        let mut motion_ref: Option<(Point3, Vec3, f64)> = None;
        let mut main_sweeps: Vec<(FaceId, bool, Point3, Point3, f64, f64)> = Vec::new();
        let mut runout_sweeps: Vec<(FaceId, bool, Point3, Point3, f64, f64)> = Vec::new();
        let mut cyl_faces: Vec<(FaceId, f64)> = Vec::new();
        let mut cap_planes: Vec<FaceId> = Vec::new();

        for &f in b.face_list() {
            k.check_cancelled(OP)?;
            let Some(surf) = face2::surface(b, f)? else {
                return Ok(None);
            };
            if let (Some(sweep), SurfaceKind::BSpline(net)) = (surf.kept_sweep(), surf.kind()) {
                let Motion::Screw(m) = sweep.motion() else {
                    return Ok(None);
                };
                if sweep.normal_offset_source().is_some()
                    || sweep.definition_map() != ([0.0, 0.0], [1.0, 1.0], false)
                {
                    return Ok(None);
                }
                let Some((p0, p1)) = linear_profile_ends(sweep.profile())? else {
                    return Ok(None);
                };
                // Radius is affine along the line only for a meridional
                // section. All four walls and their runout must use one ray.
                for point in [p0, p1] {
                    let delta = point - m.origin();
                    let radial = delta - m.axis() * delta.dot(m.axis());
                    let radius = radial.length();
                    if !(radius > margin) {
                        return Ok(None);
                    }
                    let dir = radial / radius;
                    let reference = *radial_dir.get_or_insert(dir);
                    if !((dir - reference).length() * radius <= axis_tol)
                        || m.law().is_some_and(|law| {
                            !((law.direction() - reference).length() * radius <= axis_tol)
                        })
                    {
                        return Ok(None);
                    }
                }
                let reach = shaft.radius
                    + shaft.r_of(p0).max(shaft.r_of(p1))
                    + (m.origin() - shaft.c_origin).length();
                let off = (m.origin() - shaft.c_origin)
                    - shaft.c_axis * (m.origin() - shaft.c_origin).dot(shaft.c_axis);
                let tilt = shaft.c_axis.cross(m.axis()).length();
                if off.length() > axis_tol || tilt * reach > axis_tol {
                    return Ok(None);
                }
                if let Some((mo, ma, mp)) = motion_ref {
                    if mo.distance(m.origin()) > 1e-9 * (1.0 + reach)
                        || ma.distance(m.axis()) > 1e-9
                        || (mp - m.pitch()).abs() > 1e-9 * (1.0 + mp.abs())
                    {
                        return Ok(None);
                    }
                } else {
                    motion_ref = Some((m.origin(), m.axis(), m.pitch()));
                }
                let dom = face2::uv_domain(b, f)?;
                let nat = net.natural_uv_domain();
                if (dom.u_interval().min() - 0.0).abs() > 1e-9
                    || (dom.u_interval().max() - 1.0).abs() > 1e-9
                    || !nat.contains_point(dom.min(), 1e-9)
                    || !nat.contains_point(dom.max(), 1e-9)
                {
                    return Ok(None);
                }
                let (v_lo, v_hi) = (dom.v_interval().min(), dom.v_interval().max());
                if !(v_hi > v_lo) {
                    return Ok(None);
                }
                let Some(out_same) = face_outward_same(b, f)? else {
                    return Ok(None);
                };
                if law_is_zero_on(sweep, v_lo, v_hi) {
                    main_sweeps.push((f, out_same, p0, p1, v_lo, v_hi));
                } else {
                    runout_sweeps.push((f, out_same, p0, p1, v_lo, v_hi));
                }
            } else if let SurfaceKind::Cone(cone) = surf.kind() {
                if !cone.is_cylinder() {
                    return Ok(None);
                }
                let can = cone.canonical();
                if can.swap_uv || can.inside_out {
                    return Ok(None);
                }
                let co = can.origin.origin();
                let ca = can.origin.z_axis();
                let reach = shaft.radius.max(can.radius) + (co - shaft.c_origin).length();
                let off =
                    (co - shaft.c_origin) - shaft.c_axis * (co - shaft.c_origin).dot(shaft.c_axis);
                let tilt = shaft.c_axis.cross(ca).length();
                if off.length() > axis_tol || tilt * reach > axis_tol {
                    return Ok(None);
                }
                cyl_faces.push((f, can.radius));
            } else if matches!(surf.kind(), SurfaceKind::Plane(_)) {
                cap_planes.push(f);
            } else {
                return Ok(None);
            }
        }

        let Some((_, m_axis, m_pitch)) = motion_ref else {
            return Ok(None);
        };
        let axis_sign = m_axis.dot(shaft.c_axis).signum();
        let axial_pitch = m_pitch * axis_sign;
        if !(axial_pitch > margin) {
            return Ok(None);
        }
        if main_sweeps.len() != 2 || cap_planes.len() != 2 {
            return Ok(None);
        }

        // Verify both end cap planes lie completely outside the shaft.
        for &cf in &cap_planes {
            let Some(eus) = single_loop_edgeuses(b, cf)? else {
                return Ok(None);
            };
            let mut all_below = true;
            let mut all_above = true;
            let mut all_outside_r = true;
            for &(eid, _, _) in &eus {
                let Some((_, _, p0, p1)) = edge_endpoints(k, b, eid)? else {
                    return Ok(None);
                };
                for p in [p0, p1] {
                    if shaft.z_of(p) >= shaft.z_lo - margin {
                        all_below = false;
                    }
                    if shaft.z_of(p) <= shaft.z_hi + margin {
                        all_above = false;
                    }
                    if shaft.r_of(p) <= shaft.radius + margin {
                        all_outside_r = false;
                    }
                }
            }
            if !(all_below || all_above || all_outside_r) {
                return Ok(None);
            }
        }

        // Identify the 2 main flanks, `r_root`, `r_out`, and `u_at_r`.
        let [s0, s1] = main_sweeps.as_slice() else {
            return Ok(None);
        };
        let (v_main_lo, v_main_hi) = (s0.4, s0.5);
        if (s1.4 - v_main_lo).abs() > 1e-9 || (s1.5 - v_main_hi).abs() > 1e-9 {
            return Ok(None);
        }
        if v_main_hi - v_main_lo < TAU {
            return Ok(None);
        }

        let classify_flank = |item: &(FaceId, bool, Point3, Point3, f64, f64)| -> Option<(FlankFaceInfo, f64, f64, f64)> {
            let &(face, outward_same, p0, p1, v_lo, v_hi) = item;
            let r0 = shaft.r_of(p0);
            let r1 = shaft.r_of(p1);
            let (u_root, r_root, r_out) = if r0 < shaft.radius - margin && r1 > shaft.radius + margin {
                (0.0, r0, r1)
            } else if r1 < shaft.radius - margin && r0 > shaft.radius + margin {
                (1.0, r1, r0)
            } else {
                return None;
            };
            let u_at_r = (shaft.radius - r0) / (r1 - r0);
            if !(u_at_r > 1e-6 && u_at_r < 1.0 - 1e-6) {
                return None;
            }
            let z_at_r = shaft.z_of(p0) + u_at_r * (shaft.z_of(p1) - shaft.z_of(p0));
            Some((
                FlankFaceInfo {
                    face,
                    outward_same,
                    u_root,
                    u_at_r,
                    v_lo,
                    v_hi,
                },
                r_root,
                r_out,
                z_at_r,
            ))
        };
        let (Some((f0, rr0, ro0, z0)), Some((f1, rr1, ro1, z1))) =
            (classify_flank(s0), classify_flank(s1))
        else {
            return Ok(None);
        };
        if (rr0 - rr1).abs() > 1e-6 * (1.0 + rr0) || (ro0 - ro1).abs() > 1e-6 * (1.0 + ro0) {
            return Ok(None);
        }
        let (r_root, r_out) = (rr0, ro0);
        let (main_lo, main_hi, groove_w) = if z0 < z1 {
            (f0, f1, z1 - z0)
        } else {
            (f1, f0, z0 - z1)
        };
        // Non-overlapping consecutive turns with positive crest width.
        if !(groove_w > margin && groove_w < axial_pitch - margin) {
            return Ok(None);
        }

        // Partition tool cylinders into root (`r_root`) and outer (`r_out`).
        let mut root_cyls = Vec::new();
        for (cf, r) in cyl_faces {
            if (r - r_root).abs() <= 1e-6 * (1.0 + r_root) {
                let Some(eus) = single_loop_edgeuses(b, cf)? else {
                    return Ok(None);
                };
                if eus.len() != 4 {
                    return Ok(None);
                }
                root_cyls.push(cf);
            } else if (r - r_out).abs() <= 1e-6 * (1.0 + r_out) {
                // Strictly outside shaft; dropped.
            } else {
                return Ok(None);
            }
        }
        if root_cyls.is_empty() {
            return Ok(None);
        }

        // Analyze optional runout section (must be 0 faces or 4 faces at `[v_main_hi, v_run_hi]`).
        let runout = if runout_sweeps.is_empty() {
            None
        } else if runout_sweeps.len() == 4 {
            let Some(first) = runout_sweeps.first() else {
                return Ok(None);
            };
            let (v_rlo, v_rhi) = (first.4, first.5);
            if (v_rlo - v_main_hi).abs() > 1e-9 || !(v_rhi > v_rlo + 1e-6) {
                return Ok(None);
            }
            let needed = shaft.radius - r_root + margin;
            let mut r_flanks = Vec::new();
            let mut r_root_face = None;
            let mut r_outer_seen = false;
            for item in &runout_sweeps {
                if (item.4 - v_rlo).abs() > 1e-9 || (item.5 - v_rhi).abs() > 1e-9 {
                    return Ok(None);
                }
                let Some(surf) = face2::surface(b, item.0)? else {
                    return Ok(None);
                };
                let Some(sw) = surf.kept_sweep() else {
                    return Ok(None);
                };
                if !law_is_outward_runout(sw, v_rlo, v_rhi, needed) {
                    return Ok(None);
                }
                let r0 = shaft.r_of(item.2);
                let r1 = shaft.r_of(item.3);
                if (r0 - r_root).abs() <= 1e-6 * (1.0 + r_root)
                    && (r1 - r_root).abs() <= 1e-6 * (1.0 + r_root)
                {
                    if r_root_face.is_some() {
                        return Ok(None);
                    }
                    r_root_face = Some((item.0, item.1));
                } else if (r0 - r_out).abs() <= 1e-6 * (1.0 + r_out)
                    && (r1 - r_out).abs() <= 1e-6 * (1.0 + r_out)
                {
                    if r_outer_seen {
                        return Ok(None);
                    }
                    r_outer_seen = true;
                } else if let Some((fi, _, _, z_r)) = classify_flank(item) {
                    r_flanks.push((fi, z_r));
                } else {
                    return Ok(None);
                }
            }
            if !r_outer_seen || r_flanks.len() != 2 {
                return Ok(None);
            }
            let Some((root_face, root_outward_same)) = r_root_face else {
                return Ok(None);
            };
            let Some((rf0, rz0)) = r_flanks.pop() else {
                return Ok(None);
            };
            let Some((rf1, rz1)) = r_flanks.pop() else {
                return Ok(None);
            };
            let (flank_lo, flank_hi) = if rz0 < rz1 { (rf0, rf1) } else { (rf1, rf0) };
            Some(RunoutInfo {
                flank_lo,
                flank_hi,
                root_face,
                root_outward_same,
                v_lo: v_rlo,
                v_hi: v_rhi,
            })
        } else {
            return Ok(None);
        };

        Ok(Some(Self {
            axial_pitch,
            r_root,
            main_lo,
            main_hi,
            root_cyls,
            runout,
        }))
    }
}

// ---- Shared topology builder ------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum VKey {
    Tool(VertexId),
    ShaftCapSeam(bool),
    RootCapEdge(EdgeId, bool),
    MainFlankSeam(bool, usize),
    MainFlankCapCyl(bool, bool),
    FlankJoinCyl(bool),
    RunoutRootExit(bool),
    RunoutRootClip(EdgeId),
    RunoutFlankSeam(bool, usize),
    RunoutCapCyl(bool),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EKey {
    Tool(EdgeId),
    ToolClippedCap(EdgeId, bool),
    ToolTrimmedAtR(EdgeId),
    ToolRunoutClip(EdgeId),
}

#[derive(Clone, Copy)]
enum EdgeOrigin {
    New,
    FromA(EdgeId, bool),
    FromB(EdgeId, bool),
}

#[derive(Clone, Copy)]
enum FaceOrigin {
    FromA(FaceId, bool),
    FromB(FaceId, bool),
}

struct CutEdge {
    start_v: usize,
    end_v: usize,
    curve: Curve,
    interval: Extent1d,
    tolerance: f64,
    origin: EdgeOrigin,
}

struct CutFace {
    surface: Surface,
    uv_domain: Extent2d,
    outward_same: bool,
    loop_edges: Vec<(usize, bool, Option<Curve>)>,
    origin: FaceOrigin,
}

/// Directed half-edge on a cap plane or on the shaft cylinder.
struct DirectedHalfEdge {
    eid: usize,
    fwd: bool,
    v_start: usize,
    v_end: usize,
    uv: Curve,
    uv_start: Point2,
    uv_end: Point2,
}

/// Kept parameter sub-interval of a tool root-helix edge clipped by a shaft end cap.
struct RootClipRecord {
    new_eid: usize,
    kept_t0: f64,
    kept_t1: f64,
}

/// Trimmed profile edge joining a main constant-radius flank to its runout continuation.
struct JoinInfo {
    tool_eid: EdgeId,
    eid: usize,
    v_cyl: usize,
    p_cyl: Point3,
    /// `true` if `eid` runs from `v_root` to `v_cyl`, `false` if `v_cyl` to `v_root`.
    root_to_cyl: bool,
}

/// Kept parameter sub-interval of a tool runout-root side helix clipped at `v_exit` or `z_hi`.
struct RunoutHelixClip {
    new_eid: usize,
    kept_t0: f64,
    kept_t1: f64,
}

/// One seam-split intersection piece between a runout flank and the shaft cylinder.
struct RunoutPiece {
    v_start: f64,
    v_end: f64,
    c3d: Curve,
    ivl: Extent1d,
    uv_flank: Curve,
    uv_cyl: Curve,
    dev: f64,
}

/// Vertex identity in the unrolled cylinder UV rectangle, distinguishing left/right seam sides.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum UvNode {
    Interior(usize),
    LeftSeam(usize),
    RightSeam(usize),
}

struct CutBuilder {
    zone: f64,
    v_map: BTreeMap<VKey, usize>,
    vertices: Vec<(Point3, f64)>,
    e_map: BTreeMap<EKey, usize>,
    edges: Vec<CutEdge>,
    faces: Vec<CutFace>,
}

impl CutBuilder {
    fn new(zone: f64) -> Self {
        Self {
            zone,
            v_map: BTreeMap::new(),
            vertices: Vec::new(),
            e_map: BTreeMap::new(),
            edges: Vec::new(),
            faces: Vec::new(),
        }
    }

    fn vertex(&mut self, key: VKey, pt: Point3) -> Option<usize> {
        if let Some(&id) = self.v_map.get(&key) {
            let slot = self.vertices.get_mut(id)?;
            let d = slot.0.distance(pt);
            if !d.is_finite() || d > self.zone {
                return None;
            }
            return Some(id);
        }
        let id = self.vertices.len();
        self.vertices.push((pt, self.zone));
        self.v_map.insert(key, id);
        Some(id)
    }

    fn vertex_point(&self, id: usize) -> Option<Point3> {
        self.vertices.get(id).map(|v| v.0)
    }

    /// Registers a new edge, checking endpoint distances to `start_v` and `end_v`.
    fn push_edge(
        &mut self,
        k: &Kernel,
        start_v: usize,
        end_v: usize,
        curve: Curve,
        interval: Extent1d,
        tolerance: f64,
        origin: EdgeOrigin,
    ) -> Result<Option<usize>> {
        let p0 = curve.evaluate_point(k, interval.min())?;
        let p1 = curve.evaluate_point(k, interval.max())?;
        let (Some(v0), Some(v1)) = (self.vertex_point(start_v), self.vertex_point(end_v)) else {
            return Ok(None);
        };
        let d0 = p0.distance(v0);
        let d1 = p1.distance(v1);
        let limit = self.zone;
        if !d0.is_finite() || !d1.is_finite() || d0 > limit || d1 > limit {
            return Ok(None);
        }
        let id = self.edges.len();
        let tolerance = tolerance.max(self.zone);
        // A vertex's tolerance covers each edge it bounds (`τ_v ≥ τ_e`): a retained or
        // trimmed operand edge can keep a local tolerance above the zone.
        self.raise_vertex_tolerance(start_v, tolerance);
        self.raise_vertex_tolerance(end_v, tolerance);
        self.edges.push(CutEdge {
            start_v,
            end_v,
            curve,
            interval,
            tolerance,
            origin,
        });
        Ok(Some(id))
    }

    /// Raises vertex `id`'s tolerance to at least `tolerance` (a NaN leaves it as it is).
    fn raise_vertex_tolerance(&mut self, id: usize, tolerance: f64) {
        if let Some(slot) = self.vertices.get_mut(id) {
            slot.1 = slot.1.max(tolerance);
        }
    }

    /// Reuses or imports a verbatim edge from `brep2`.
    fn tool_edge(&mut self, k: &Kernel, b2: &Brep, tool_eid: EdgeId) -> Result<Option<usize>> {
        let key = EKey::Tool(tool_eid);
        if let Some(&id) = self.e_map.get(&key) {
            return Ok(Some(id));
        }
        let Some((v0, v1, p0, p1)) = edge_endpoints(k, b2, tool_eid)? else {
            return Ok(None);
        };
        let e = b2.edge(tool_eid)?;
        let Some(curve) = e.curve.as_ref() else {
            return Ok(None);
        };
        let (Some(sv), Some(ev)) = (
            self.vertex(VKey::Tool(v0), p0),
            self.vertex(VKey::Tool(v1), p1),
        ) else {
            return Ok(None);
        };
        let copy = curve.copy(k)?;
        let Some(id) = self.push_edge(
            k,
            sv,
            ev,
            copy,
            e.interval,
            e.tolerance,
            EdgeOrigin::FromB(tool_eid, false),
        )?
        else {
            return Ok(None);
        };
        self.e_map.insert(key, id);
        Ok(Some(id))
    }

    /// Reuses or creates a keyed trimmed edge from `brep2`.
    fn keyed_edge(
        &mut self,
        k: &Kernel,
        key: EKey,
        start_v: usize,
        end_v: usize,
        curve: Curve,
        interval: Extent1d,
        tolerance: f64,
        origin: EdgeOrigin,
    ) -> Result<Option<usize>> {
        if let Some(&id) = self.e_map.get(&key) {
            let Some(existing) = self.edges.get(id) else {
                return Ok(None);
            };
            if existing.start_v != start_v || existing.end_v != end_v {
                return Ok(None);
            }
            return Ok(Some(id));
        }
        let Some(id) = self.push_edge(k, start_v, end_v, curve, interval, tolerance, origin)?
        else {
            return Ok(None);
        };
        self.e_map.insert(key, id);
        Ok(Some(id))
    }
}

/// Computes the exact required `fwd` flag on a neighbour face with `neighbour_out` sharing an edge
/// already used on a face with `(existing_out, existing_fwd)` so that the two outer-shell
/// directions are strictly opposite.
const fn opposite_fwd(existing_out: bool, existing_fwd: bool, neighbour_out: bool) -> bool {
    let existing_outer = existing_out == existing_fwd;
    if existing_outer {
        !neighbour_out
    } else {
        neighbour_out
    }
}

/// Builds a [`DirectedHalfEdge`] for an edge `eid` traversed with direction `fwd` and UV trim `uv`.
fn make_directed_half_edge(
    k: &Kernel,
    builder: &CutBuilder,
    eid: usize,
    fwd: bool,
    uv: Curve,
) -> Result<Option<DirectedHalfEdge>> {
    let Some(e) = builder.edges.get(eid) else {
        return Ok(None);
    };
    let ivl = e.interval;
    let p0 = uv.evaluate_point(k, ivl.min())?;
    let p1 = uv.evaluate_point(k, ivl.max())?;
    let u0 = Point2::new(p0.x, p0.y);
    let u1 = Point2::new(p1.x, p1.y);
    let (v_start, v_end, uv_start, uv_end) = if fwd {
        (e.start_v, e.end_v, u0, u1)
    } else {
        (e.end_v, e.start_v, u1, u0)
    };
    Ok(Some(DirectedHalfEdge {
        eid,
        fwd,
        v_start,
        v_end,
        uv,
        uv_start,
        uv_end,
    }))
}

/// Finds all seam crossings of `angle(t)` on `(t0, t1)` where `angle` wraps across `+-pi`.
fn find_seam_cuts(
    angle: &dyn Fn(f64) -> Result<f64>,
    t0: f64,
    t1: f64,
    samples: usize,
) -> Result<Option<Vec<f64>>> {
    let mut cuts = Vec::new();
    let mut prev_t = t0;
    let mut prev_a = angle(t0)?;
    if !prev_a.is_finite() {
        return Ok(None);
    }
    for i in 1..=samples {
        let t = t0 + (t1 - t0) * (i as f64 / samples as f64);
        let a = angle(t)?;
        if !a.is_finite() {
            return Ok(None);
        }
        if (a - prev_a).abs() > PI {
            let mut lo = prev_t;
            let mut hi = t;
            let a_lo = prev_a;
            for _ in 0..BISECTIONS {
                let mid = 0.5 * lo + 0.5 * hi;
                if mid == lo || mid == hi {
                    break;
                }
                let am = angle(mid)?;
                if !am.is_finite() {
                    return Ok(None);
                }
                if (am - a_lo).abs() > PI {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            cuts.push(0.5 * lo + 0.5 * hi);
        }
        prev_t = t;
        prev_a = a;
    }
    Ok(Some(cuts))
}

type CapCrossing = (Curve, Extent1d, Curve, Curve, f64);

/// Intersects a sweep surface (restricted to `sub_dom`) with a cap plane (`cap_surface`),
/// returning the single crossing curve connecting `p_a` and `p_b`, oriented from `p_a` to `p_b`,
/// together with its UV curves on both surfaces and its deviation.
fn intersect_sweep_with_cap(
    k: &Kernel,
    sweep_surface: &Surface,
    sub_dom: &Extent2d,
    cap_surface: &Surface,
    cap_dom: &Extent2d,
    p_a: Point3,
    p_b: Point3,
    ssi_tol: f64,
    zone: f64,
) -> Result<Option<CapCrossing>> {
    let Some(ssi) = ignored(sweep_surface.clone().global_surface_intersect(
        k,
        sub_dom,
        &cap_surface.clone(),
        cap_dom,
        [true, true],
        Some(ssi_tol),
        None,
    ))?
    else {
        return Ok(None);
    };
    let end_tol = 4.0 * zone;
    for (idx, c3d) in ssi.curves_3d.iter().enumerate() {
        if ssi.curve_types.get(idx) == Some(&TsectCurveType::Touching) {
            continue;
        }
        let ivl = c3d.natural_interval();
        let s_pt = c3d.evaluate_point(k, ivl.min())?;
        let e_pt = c3d.evaluate_point(k, ivl.max())?;
        let forward_match = s_pt.distance(p_a) <= end_tol && e_pt.distance(p_b) <= end_tol;
        let reverse_match = s_pt.distance(p_b) <= end_tol && e_pt.distance(p_a) <= end_tol;
        if !forward_match && !reverse_match {
            continue;
        }
        let mut curve = c3d.copy(k)?;
        let mut uv1 = if let Some(u) = ssi.surface1_uv_curves.get(idx).and_then(Option::as_ref) {
            u.copy(k)?
        } else {
            let Some(u) = drop_single_uv(k, sweep_surface, sub_dom, &curve, ivl, ssi_tol)? else {
                return Ok(None);
            };
            u
        };
        let mut uv2 = if let Some(u) = ssi.surface2_uv_curves.get(idx).and_then(Option::as_ref) {
            u.copy(k)?
        } else {
            let Some(u) = drop_single_uv(k, cap_surface, cap_dom, &curve, ivl, ssi_tol)? else {
                return Ok(None);
            };
            u
        };
        if reverse_match {
            let new_ivl = curve.reverse_parameterization(k, &ivl)?;
            let uv1_ivl = uv1.reverse_parameterization(k, &ivl)?;
            let uv2_ivl = uv2.reverse_parameterization(k, &ivl)?;
            let scale = 1.0 + new_ivl.min().abs().max(new_ivl.max().abs());
            if (uv1_ivl.min() - new_ivl.min()).abs() > 1e-8 * scale
                || (uv1_ivl.max() - new_ivl.max()).abs() > 1e-8 * scale
                || (uv2_ivl.min() - new_ivl.min()).abs() > 1e-8 * scale
                || (uv2_ivl.max() - new_ivl.max()).abs() > 1e-8 * scale
            {
                return Ok(None);
            }
        }
        let final_ivl = curve.natural_interval();
        // Both trims, the intersection's own or dropped here, are proved on their surfaces
        // over the whole curve; the intersection's deviation is kept where it is larger.
        let (Some(g1), Some(g2)) = (
            proved_trim_gap(k, sweep_surface, &uv1, &curve, final_ivl, zone)?,
            proved_trim_gap(k, cap_surface, &uv2, &curve, final_ivl, zone)?,
        ) else {
            return Ok(None);
        };
        // (the edge covers the wall's net bound beside the zone: `proved_trim_gap`)
        let ssi_dev = ssi.deviations.get(idx).copied().unwrap_or(0.0);
        if !(ssi_dev <= zone) {
            return Ok(None);
        }
        let dev = ssi_dev.max(g1).max(g2);
        return Ok(Some((curve, final_ivl, uv1, uv2, dev)));
    }
    Ok(None)
}

/// Computes the exact parameter `t` of point `p` on a closed circle curve `circle` (`[t_min, t_max]`)
/// around `(center, axis)`.
fn circle_parameter_of(
    k: &Kernel,
    circle: &Curve,
    ivl: Extent1d,
    center: Point3,
    axis: Vec3,
    p: Point3,
) -> Result<Option<f64>> {
    let p0 = circle.evaluate_point(k, ivl.min())?;
    let pq = circle.evaluate_point(k, ivl.min() + 0.25 * (ivl.max() - ivl.min()))?;
    let r0 = (p0 - center) - axis * (p0 - center).dot(axis);
    let len0 = r0.length();
    if !(len0 > 1e-9) {
        return Ok(None);
    }
    let ex = r0 * (1.0 / len0);
    let rq = (pq - center) - axis * (pq - center).dot(axis);
    let sense = if ex.cross(rq).dot(axis) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let ey = axis.cross(ex) * sense;

    let angle_of = |pt: Point3| -> f64 {
        let w = pt - center;
        det::atan2(w.dot(ey), w.dot(ex)).rem_euclid(TAU)
    };
    let target = angle_of(p);
    // Bisect monotone angle on `(t_min, t_max)` avoiding the wrap jump at `0 / TAU`.
    if target < 1e-12 || (TAU - target) < 1e-12 {
        return Ok(Some(ivl.min()));
    }
    let eps = 1e-12 * (ivl.max() - ivl.min());
    let mut lo = ivl.min() + eps;
    let mut hi = ivl.max() - eps;
    for _ in 0..BISECTIONS {
        let mid = 0.5 * lo + 0.5 * hi;
        if mid == lo || mid == hi {
            break;
        }
        let a = angle_of(circle.evaluate_point(k, mid)?);
        if a < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let t = 0.5 * lo + 0.5 * hi;
    let check = circle.evaluate_point(k, t)?;
    if check.distance(p) > 1e-4 * (1.0 + len0) {
        return Ok(None);
    }
    Ok(Some(t))
}

/// Builds the UV curve of a trimmed shaft circle arc `[t_a, t_b]` on the shaft cylinder surface,
/// a straight line where the circle parameterization matches `u` and a dropped curve
/// elsewhere, with its proved distance from the arc, at most `zone` ([`proved_trim_gap`]).
fn shaft_circle_cyl_uv(
    k: &Kernel,
    shaft: &ShaftInfo,
    arc_curve: &Curve,
    arc_ivl: Extent1d,
    v_cap: f64,
    tol: f64,
    zone: f64,
) -> Result<Option<(Curve, f64)>> {
    let p_a = arc_curve.evaluate_point(k, arc_ivl.min())?;
    let p_b = arc_curve.evaluate_point(k, arc_ivl.max())?;
    let u_per = shaft.u_max - shaft.u_min;
    let (u_a, u_b) = if p_a.distance(p_b) <= 1e-9 * (1.0 + shaft.radius) {
        // Full closed circle starting and ending on the cylinder seam.
        let p_q =
            arc_curve.evaluate_point(k, arc_ivl.min() + 0.25 * (arc_ivl.max() - arc_ivl.min()))?;
        let w_q = p_q - shaft.c_origin;
        if w_q.dot(shaft.c_y) >= 0.0 {
            (shaft.u_min, shaft.u_max)
        } else {
            (shaft.u_max, shaft.u_min)
        }
    } else {
        let p_m = arc_curve.evaluate_point(k, 0.5 * (arc_ivl.min() + arc_ivl.max()))?;
        let (Some(mut ua), Some(mut ub)) = (shaft.u_of_point(k, p_a)?, shaft.u_of_point(k, p_b)?)
        else {
            return Ok(None);
        };
        let Some(u_m) = shaft.u_of_point(k, p_m)? else {
            return Ok(None);
        };
        // Resolve seam endpoints: an arc lying inside `(u_min, u_max)` that starts/ends on the
        // seam takes `u_min` or `u_max` according to which half its midpoint lies in.
        let u_mid = 0.5 * (shaft.u_min + shaft.u_max);
        if (ua - shaft.u_min).abs() <= 1e-7 * u_per && u_m > u_mid {
            ua = shaft.u_max;
        } else if (ua - shaft.u_max).abs() <= 1e-7 * u_per && u_m < u_mid {
            ua = shaft.u_min;
        }
        if (ub - shaft.u_min).abs() <= 1e-7 * u_per && u_m > u_mid {
            ub = shaft.u_max;
        } else if (ub - shaft.u_max).abs() <= 1e-7 * u_per && u_m < u_mid {
            ub = shaft.u_min;
        }
        (ua, ub)
    };
    let candidate = uv_line(Point2::new(u_a, v_cap), Point2::new(u_b, v_cap), arc_ivl)?;
    // (the samples only choose the line or a dropped curve; either is proved below)
    let gap = sample_uv_gap(k, &shaft.cyl_surface, &candidate, arc_curve, arc_ivl)?;
    let uv = if gap <= 1e-9 * (1.0 + shaft.radius) {
        candidate
    } else {
        let Some(dropped) = drop_single_uv(
            k,
            &shaft.cyl_surface,
            &shaft.cyl_dom,
            arc_curve,
            arc_ivl,
            tol,
        )?
        else {
            return Ok(None);
        };
        dropped
    };
    let Some(proved) = proved_trim_gap(k, &shaft.cyl_surface, &uv, arc_curve, arc_ivl, zone)?
    else {
        return Ok(None);
    };
    Ok(Some((uv, proved)))
}

// ---- Main entry point -------------------------------------------------------------------

/// Attempts to cut simple external cylindrical shaft `brep1` by coaxial external screw-sweep
/// groove tool `brep2` directly via exact trimmed surfaces and [`make_topology_from_data`].
///
/// Returns `Ok(Some((result, new_intersection_edges)))` when the inputs qualify and every
/// geometric and topological check passes; returns `Ok(None)` leaving both operands untouched on
/// any unsupported case so the caller falls back to the general Boolean merge.
pub(crate) fn try_cut_cylindrical_shaft(
    k: &mut Kernel,
    brep1: &mut Brep,
    brep2: &mut Brep,
) -> Result<Option<(Brep, Vec<EdgeId>)>> {
    k.check_cancelled(OP)?;
    if brep1.face_list().len() != 3 {
        return Ok(None);
    }
    // Only face and edge ancestry is reconstructed. Defer to the
    // general merge if a caller has tagged other topology as well.
    for operand in [&*brep1, &*brep2] {
        let objects = operand.attribute_store().attributed_objects();
        if !objects.is_empty() {
            let supported = operand
                .face_list()
                .iter()
                .map(|&f| EntityRef::Face(f))
                .chain(operand.edge_list().iter().map(|&e| EntityRef::Edge(e)))
                .map(|r| notify_ref(r).key)
                .collect::<std::collections::BTreeSet<_>>();
            if objects.iter().any(|key| !supported.contains(key)) {
                return Ok(None);
            }
        }
    }
    let Some(mut cut) = ignored(build_cut(k, brep1, brep2))?.flatten() else {
        return Ok(None);
    };
    // Only transfer ownership after every geometric refusal point. Otherwise a
    // fallback could lose the history tags of the operands it must still merge.
    propagate_attributes(
        brep1,
        brep2,
        &mut cut.brep,
        &cut.face_origins,
        &cut.edge_origins,
    )?;
    Ok(Some((cut.brep, cut.new_edges)))
}

struct BuiltCut {
    brep: Brep,
    new_edges: Vec<EdgeId>,
    face_origins: Vec<FaceOrigin>,
    edge_origins: Vec<EdgeOrigin>,
}

/// Curve construction reads only the operands and the clipped root edges.
/// Keep the resulting trims separate until topology is numbered in face order.
struct MainSection {
    u_r: f64,
    v_cyl_lo: f64,
    v_cyl_hi: f64,
    points: Vec<Point3>,
    segments: Vec<(Curve, Extent1d, Curve, Curve, f64)>,
    root_side: Vec<(f64, usize, bool, Curve, f64, f64)>,
    top_prof_tool_edge: Option<(EdgeId, Curve)>,
    vid_root_lo: usize,
    vid_root_hi: usize,
    v_root_lo: f64,
    v_root_hi: f64,
    bottom: CapCrossing,
}

enum PreparedSection {
    Main(Box<MainSection>),
    Runout(Extent2d, Box<SurfaceIntersection>),
}

fn prepare_main(
    k: &Kernel,
    shaft: &ShaftInfo,
    tool: &ToolInfo,
    brep2: &Brep,
    flank: &FlankFaceInfo,
    builder: &CutBuilder,
    kept_tool_root_edges: &BTreeMap<EdgeId, usize>,
    root_edge_clips: &BTreeMap<EdgeId, RootClipRecord>,
    seam_guard: f64,
    ssi_tol: f64,
) -> Result<Option<PreparedSection>> {
    let zone = builder.zone;
    let Some(f_surf) = face2::surface(brep2, flank.face)? else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(net) = f_surf.kind() else {
        return Ok(None);
    };
    let u_root = flank.u_root;
    let u_r = flank.u_at_r;

    // Refine `u_r` on the actual net at mid-v to machine accuracy.
    let v_mid = 0.5 * (flank.v_lo + flank.v_hi);
    let Some(u_r_exact) = bisect_monotone(
        |u| Ok(shaft.r_of(net.evaluate_point(Point2::new(u, v_mid))?)),
        0.0,
        1.0,
        shaft.radius,
    )?
    else {
        return Ok(None);
    };
    if (u_r_exact - u_r).abs() > 1e-4 {
        return Ok(None);
    }
    let u_r = u_r_exact;
    let (u_kept_lo, u_kept_hi) = if u_root < u_r {
        (u_root, u_r)
    } else {
        (u_r, u_root)
    };

    // 1. Extract the full exact iso-curve at `u = u_r` once.
    let full_dom = Extent2d::from_bounds(0.0, flank.v_lo, 1.0, flank.v_hi);
    let full_iso = net.create_iso_parametric_curve(
        k,
        SurfParamType::U,
        u_r,
        IsoCurveOptions {
            domain: Some(full_dom),
            uv_iso_curve: false,
        },
    )?;
    let iso_crv = Curve::from(full_iso.curve);
    let iso_ivl = iso_crv.natural_interval();
    if (iso_ivl.min() - flank.v_lo).abs() > 1e-7 || (iso_ivl.max() - flank.v_hi).abs() > 1e-7 {
        return Ok(None);
    }

    // Clip `iso_crv` to `[z_lo, z_hi]`.
    let z_start = shaft.z_of(iso_crv.evaluate_point(k, flank.v_lo)?);
    let z_end = shaft.z_of(iso_crv.evaluate_point(k, flank.v_hi)?);
    if !(z_end > z_start) {
        return Ok(None);
    }
    let crosses_bot_cyl = z_start < shaft.z_lo - zone && z_end > shaft.z_lo + zone;
    let crosses_top_cyl = z_start < shaft.z_hi - zone && z_end > shaft.z_hi + zone;
    let v_cyl_lo = if crosses_bot_cyl {
        let Some(v) = bisect_monotone(
            |v| Ok(shaft.z_of(iso_crv.evaluate_point(k, v)?)),
            flank.v_lo,
            flank.v_hi,
            shaft.z_lo,
        )?
        else {
            return Ok(None);
        };
        v
    } else if z_start >= shaft.z_lo + zone {
        flank.v_lo
    } else {
        return Ok(None);
    };
    let v_cyl_hi = if crosses_top_cyl {
        let Some(v) = bisect_monotone(
            |v| Ok(shaft.z_of(iso_crv.evaluate_point(k, v)?)),
            flank.v_lo,
            flank.v_hi,
            shaft.z_hi,
        )?
        else {
            return Ok(None);
        };
        v
    } else if z_end <= shaft.z_hi - zone {
        flank.v_hi
    } else {
        return Ok(None);
    };
    if !(v_cyl_hi > v_cyl_lo + 1e-6) {
        return Ok(None);
    }
    // If runout exists, the main flank must end strictly below `z_hi` (joining the runout).
    if tool.runout.is_some() && crosses_top_cyl {
        return Ok(None);
    }
    // If no runout exists, both ends of the main flank must cross `z_lo` and `z_hi`.
    if tool.runout.is_none() && (!crosses_bot_cyl || !crosses_top_cyl) {
        return Ok(None);
    }
    // Also require bottom cap crossing for now (standard external thread entry).
    if !crosses_bot_cyl {
        return Ok(None);
    }

    // Check neither end of `iso_crv` lands directly on the shaft cylinder seam.
    for v_check in [v_cyl_lo, v_cyl_hi] {
        let p_check = iso_crv.evaluate_point(k, v_check)?;
        let Some(u_check) = shaft.u_of_point(k, p_check)? else {
            return Ok(None);
        };
        if (u_check - shaft.u_min).abs() <= seam_guard
            || (shaft.u_max - u_check).abs() <= seam_guard
        {
            return Ok(None);
        }
    }

    // 2. Find all cylinder seam crossings on `(v_cyl_lo, v_cyl_hi)`.
    let n_turns = ((v_cyl_hi - v_cyl_lo) / TAU).ceil().max(1.0) as usize;
    let samples = 32 * n_turns + 64;
    let Some(raw_cuts) = find_seam_cuts(
        &|v| Ok(shaft.angle_opposite_seam(iso_crv.evaluate_point(k, v)?)),
        v_cyl_lo,
        v_cyl_hi,
        samples,
    )?
    else {
        return Ok(None);
    };
    let lead = tool.axial_pitch / TAU;
    let near_v = 2.0 * zone / det::hypot(shaft.radius, lead);
    let mut breaks = vec![v_cyl_lo];
    for c in raw_cuts {
        if c - breaks.last().copied().unwrap_or(v_cyl_lo) > near_v && v_cyl_hi - c > near_v {
            breaks.push(c);
        }
    }
    breaks.push(v_cyl_hi);

    let points = breaks
        .iter()
        .map(|&v| iso_crv.evaluate_point(k, v))
        .collect::<Result<Vec<_>>>()?;
    let mut segments = Vec::with_capacity(points.len().saturating_sub(1));
    for pair in breaks.windows(2) {
        k.check_cancelled(OP)?;
        let &[va, vb] = pair else { return Ok(None) };
        let Some((c3d, c_ivl, _)) = trim_curve_pair(k, &iso_crv, None, va, vb)? else {
            return Ok(None);
        };
        let uv_flank = uv_line(Point2::new(u_r, va), Point2::new(u_r, vb), c_ivl)?;
        let Some(uv_cyl) =
            drop_single_uv(k, &shaft.cyl_surface, &shaft.cyl_dom, &c3d, c_ivl, ssi_tol)?
        else {
            return Ok(None);
        };
        // Both trims proved over the whole segment, the flank's (the iso line under the
        // net's iso curve) and the cylinder's dropped one.
        let (Some(g_flank), Some(g_cyl)) = (
            proved_trim_gap(k, f_surf, &uv_flank, &c3d, c_ivl, zone)?,
            proved_trim_gap(k, &shaft.cyl_surface, &uv_cyl, &c3d, c_ivl, zone)?,
        ) else {
            return Ok(None);
        };
        // (the flank's bound holds the net's distance from the screw definition)
        let e_tol = zone.max(g_flank).max(g_cyl);
        segments.push((c3d, c_ivl, uv_flank, uv_cyl, e_tol));
    }
    // 3. Collect kept/clipped inner root-helix edges along `u = u_root` in ascending `v`,
    //    plus the original `v = v_main_hi` profile edge if runout exists.
    let Some(flank_eus) = single_loop_edgeuses(brep2, flank.face)? else {
        return Ok(None);
    };
    let mut root_side: Vec<(f64, usize, bool, Curve, f64, f64)> = Vec::new();
    let mut top_prof_tool_edge: Option<(EdgeId, Curve)> = None;
    for (tool_eid, _fwd, uv_opt) in flank_eus {
        let Some(uv) = uv_opt else {
            return Ok(None);
        };
        let e_rec = brep2.edge(tool_eid)?;
        let u0 = uv.evaluate_point(k, e_rec.interval.min())?;
        let u1 = uv.evaluate_point(k, e_rec.interval.max())?;
        // Profile edge at `v = v_main_hi`.
        if (u0.y - flank.v_hi).abs() <= 1e-6 && (u1.y - flank.v_hi).abs() <= 1e-6 {
            top_prof_tool_edge = Some((tool_eid, uv));
            continue;
        }
        // Inner root edge along `u = u_root`.
        if (u0.x - u_root).abs() <= 1e-6 && (u1.x - u_root).abs() <= 1e-6 {
            if let Some(&kept_eid) = kept_tool_root_edges.get(&tool_eid) {
                let (va, vb) = (u0.y, u1.y);
                let ascending = vb > va;
                root_side.push((va.min(vb), kept_eid, ascending, uv, va.min(vb), va.max(vb)));
            } else if let Some(clip) = root_edge_clips.get(&tool_eid) {
                let Some(uv_c) = trim_curve_pair(
                    k,
                    e_rec
                        .curve
                        .as_ref()
                        .ok_or_else(|| bad("missing root curve"))?,
                    Some(&uv),
                    clip.kept_t0,
                    clip.kept_t1,
                )?
                .and_then(|(_, _, u)| u) else {
                    return Ok(None);
                };
                let p0 = uv_c.evaluate_point(k, clip.kept_t0)?;
                let p1 = uv_c.evaluate_point(k, clip.kept_t1)?;
                let (va, vb) = (p0.y, p1.y);
                let ascending = vb > va;
                root_side.push((
                    va.min(vb),
                    clip.new_eid,
                    ascending,
                    uv_c,
                    va.min(vb),
                    va.max(vb),
                ));
            }
        }
    }
    if root_side.is_empty() {
        return Ok(None);
    }
    root_side.sort_by(|a, b| a.0.total_cmp(&b.0));

    // Endpoints of the kept inner root chain (`v_root_lo`, `v_root_hi` and their vertex IDs).
    let (Some(first_root), Some(last_root)) = (root_side.first(), root_side.last()) else {
        return Ok(None);
    };
    let v_root_lo = first_root.4;
    let v_root_hi = last_root.5;
    let first_e = builder
        .edges
        .get(first_root.1)
        .ok_or_else(|| bad("root e"))?;
    let vid_root_lo = if first_root.2 {
        first_e.start_v
    } else {
        first_e.end_v
    };
    let last_e = builder
        .edges
        .get(last_root.1)
        .ok_or_else(|| bad("root e"))?;
    let vid_root_hi = if last_root.2 {
        last_e.end_v
    } else {
        last_e.start_v
    };
    let (Some(p_root_lo), Some(&p_cyl_lo)) = (builder.vertex_point(vid_root_lo), points.first())
    else {
        return Ok(None);
    };
    let bot_sub_dom = Extent2d::from_bounds(
        u_kept_lo,
        (v_root_lo.min(v_cyl_lo) - 0.5).max(flank.v_lo),
        u_kept_hi,
        (v_root_lo.max(v_cyl_lo) + 0.5).min(flank.v_hi),
    );
    let (bot_pa, bot_pb) = if u_root < u_r {
        (p_root_lo, p_cyl_lo)
    } else {
        (p_cyl_lo, p_root_lo)
    };
    let Some(bottom) = intersect_sweep_with_cap(
        k,
        f_surf,
        &bot_sub_dom,
        &shaft.bot.surface,
        &shaft.bot.dom,
        bot_pa,
        bot_pb,
        ssi_tol,
        zone,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(PreparedSection::Main(Box::new(MainSection {
        u_r,
        v_cyl_lo,
        v_cyl_hi,
        points,
        segments,
        root_side,
        top_prof_tool_edge,
        vid_root_lo,
        vid_root_hi,
        v_root_lo,
        v_root_hi,
        bottom,
    }))))
}

fn prepare_sections(
    k: &Kernel,
    shaft: &ShaftInfo,
    tool: &ToolInfo,
    brep2: &Brep,
    builder: &CutBuilder,
    kept_tool_root_edges: &BTreeMap<EdgeId, usize>,
    root_edge_clips: &BTreeMap<EdgeId, RootClipRecord>,
    seam_guard: f64,
    ssi_tol: f64,
) -> Result<Option<(Option<f64>, Vec<PreparedSection>)>> {
    let exit = if let Some(runout) = &tool.runout {
        let Some(root_surf) = face2::surface(brep2, runout.root_face)? else {
            return Ok(None);
        };
        let SurfaceKind::BSpline(net_root) = root_surf.kind() else {
            return Ok(None);
        };
        // 1. Find exact `v_exit` where `run_root` reaches shaft radius `R`.
        let Some(v_exit) = bisect_monotone(
            |v| Ok(shaft.r_of(net_root.evaluate_point(Point2::new(0.5, v))?)),
            runout.v_lo,
            runout.v_hi,
            shaft.radius,
        )?
        else {
            return Ok(None);
        };
        Some(v_exit)
    } else {
        None
    };
    let main = [&tool.main_lo, &tool.main_hi];
    let section = |wk: &Kernel, index: usize| {
        wk.check_cancelled(OP)?;
        if let Some(&flank) = main.get(index) {
            return prepare_main(
                wk,
                shaft,
                tool,
                brep2,
                flank,
                builder,
                kept_tool_root_edges,
                root_edge_clips,
                seam_guard,
                ssi_tol,
            );
        }
        let (Some(runout), Some(v_exit)) = (&tool.runout, exit) else {
            return Ok(None);
        };
        let flank = if index == 2 {
            &runout.flank_lo
        } else {
            &runout.flank_hi
        };
        let Some(surface) = face2::surface(brep2, flank.face)? else {
            return Ok(None);
        };
        let domain = Extent2d::from_bounds(
            (flank.u_root.min(flank.u_at_r) - 1e-4).max(0.0),
            runout.v_lo,
            (flank.u_root.max(flank.u_at_r) + 1e-4).min(1.0),
            (v_exit + 1e-6).min(runout.v_hi),
        );
        let hit = ignored(surface.clone().global_surface_intersect(
            wk,
            &domain,
            &shaft.cyl_surface,
            &shaft.cyl_dom,
            [true, true],
            Some(ssi_tol),
            None,
        ))?;
        Ok(hit.map(|ssi| PreparedSection::Runout(domain, Box::new(ssi))))
    };
    let count = if exit.is_some() { 4 } else { 2 };
    let mut prepared = Vec::with_capacity(count);
    if let Some(results) = crate::beside::work_beside(k, count, section) {
        for (hit, work) in results {
            k.work_counters.add_counted(&work);
            let Some(hit) = hit? else { return Ok(None) };
            prepared.push(hit);
        }
    } else {
        for index in 0..count {
            let Some(hit) = section(k, index)? else {
                return Ok(None);
            };
            prepared.push(hit);
        }
    }
    Ok(Some((exit, prepared)))
}

fn build_cut(k: &mut Kernel, brep1: &Brep, brep2: &Brep) -> Result<Option<BuiltCut>> {
    let Some(shaft) = ShaftInfo::analyze(k, brep1)? else {
        return Ok(None);
    };
    let raw_zone = brep1.tolerance().max(brep2.tolerance());
    let zone = if raw_zone.is_finite() && raw_zone > 0.0 {
        raw_zone
    } else {
        ZONE_TOL_3D
    };
    let ssi_tol = approx_tol_3d(k, SmallTopoType::NormalSize).min(zone);

    let Some(tool) = ToolInfo::analyze(k, brep2, &shaft, zone)? else {
        return Ok(None);
    };

    let mut builder = CutBuilder::new(zone);
    let mut bot_notch_edges: Vec<DirectedHalfEdge> = Vec::new();
    let mut top_notch_edges: Vec<DirectedHalfEdge> = Vec::new();
    let mut cyl_half_edges: Vec<DirectedHalfEdge> = Vec::new();

    // Map from tool root-helix edge ID to its clipped `(new_eid, kept_t0, kept_t1)` on
    // `z_lo` or `z_hi` so the main flanks share exact clipped root vertices and edges.
    let mut root_edge_clips: BTreeMap<EdgeId, RootClipRecord> = BTreeMap::new();
    let mut kept_tool_root_edges: BTreeMap<EdgeId, usize> = BTreeMap::new();

    // ---- Step A: Root cylinder faces (`r = r_root`) -------------------------------------
    for &f_root in &tool.root_cyls {
        k.check_cancelled(OP)?;
        let Some(root_surf_ref) = face2::surface(brep2, f_root)? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(root_cone) = root_surf_ref.kind() else {
            return Ok(None);
        };
        let Some(tool_out_same) = face_outward_same(brep2, f_root)? else {
            return Ok(None);
        };
        let cut_out_same = !tool_out_same;
        let root_dom = face2::uv_domain(brep2, f_root)?;
        let Some(eus) = single_loop_edgeuses(brep2, f_root)? else {
            return Ok(None);
        };
        // Read the 4 directed edges' endpoint positions & z coordinates.
        let mut edge_infos = Vec::with_capacity(eus.len());
        let mut z_min = f64::INFINITY;
        let mut z_max = f64::NEG_INFINITY;
        for (tool_eid, fwd, uv) in eus {
            let Some((v0, v1, p0, p1)) = edge_endpoints(k, brep2, tool_eid)? else {
                return Ok(None);
            };
            let (va, vb, pa, pb) = if fwd {
                (v0, v1, p0, p1)
            } else {
                (v1, v0, p1, p0)
            };
            let za = shaft.z_of(pa);
            let zb = shaft.z_of(pb);
            z_min = z_min.min(za).min(zb);
            z_max = z_max.max(za).max(zb);
            edge_infos.push((tool_eid, fwd, uv, va, vb, pa, pb, za, zb));
        }

        if z_max <= shaft.z_lo + zone || z_min >= shaft.z_hi - zone {
            // Strictly outside shaft heights.
            continue;
        }
        if z_min >= shaft.z_lo + zone && z_max <= shaft.z_hi - zone {
            // Strictly inside shaft: keep verbatim with flipped outward orientation.
            let mut loop_edges = Vec::with_capacity(edge_infos.len());
            for (tool_eid, fwd, uv, _, _, _, _, _, _) in edge_infos {
                let Some(eid) = builder.tool_edge(k, brep2, tool_eid)? else {
                    return Ok(None);
                };
                kept_tool_root_edges.insert(tool_eid, eid);
                loop_edges.push((eid, fwd, uv));
            }
            builder.faces.push(CutFace {
                surface: root_surf_ref.copy(k)?,
                uv_domain: root_dom,
                outward_same: cut_out_same,
                loop_edges,
                origin: FaceOrigin::FromB(f_root, false),
            });
            continue;
        }

        // Straddles `z_lo` or `z_hi` (cannot straddle both on one half-turn).
        let crosses_lo = z_min < shaft.z_lo - zone && z_max > shaft.z_lo + zone;
        let crosses_hi = z_min < shaft.z_hi - zone && z_max > shaft.z_hi + zone;
        if crosses_lo == crosses_hi {
            return Ok(None);
        }
        let is_top_cap = crosses_hi;
        let z_cap = if is_top_cap { shaft.z_hi } else { shaft.z_lo };
        let keep_above = !is_top_cap;

        // Reject degenerate vertex right on the cap plane.
        for &(_, _, _, _, _, _, _, za, zb) in &edge_infos {
            if (za - z_cap).abs() <= 2.0 * zone || (zb - z_cap).abs() <= 2.0 * zone {
                return Ok(None);
            }
        }

        let inside = |z: f64| if keep_above { z > z_cap } else { z < z_cap };
        let mut clipped_loop: Vec<(usize, bool, Option<Curve>)> = Vec::with_capacity(6);
        let mut exit_info: Option<(usize, Point3, Point2)> = None;
        let mut enter_info: Option<(usize, Point3, Point2)> = None;
        let mut insert_arc_at: Option<usize> = None;

        for (tool_eid, fwd, uv, va, vb, pa, pb, za, zb) in edge_infos {
            let in_a = inside(za);
            let in_b = inside(zb);
            if !in_a && !in_b {
                continue;
            }
            if in_a && in_b {
                let Some(eid) = builder.tool_edge(k, brep2, tool_eid)? else {
                    return Ok(None);
                };
                kept_tool_root_edges.insert(tool_eid, eid);
                clipped_loop.push((eid, fwd, uv));
                continue;
            }
            let e_rec = brep2.edge(tool_eid)?;
            let Some(crv) = e_rec.curve.as_ref() else {
                return Ok(None);
            };
            let ivl = e_rec.interval;
            let Some(t_cap) = bisect_monotone(
                |t| Ok(shaft.z_of(crv.evaluate_point(k, t)?)),
                ivl.min(),
                ivl.max(),
                z_cap,
            )?
            else {
                return Ok(None);
            };
            let p_cap = crv.evaluate_point(k, t_cap)?;
            let Some(uv_ref) = uv.as_ref() else {
                return Ok(None);
            };
            let uv_p = uv_ref.evaluate_point(k, t_cap)?;
            let uv_cap = Point2::new(uv_p.x, uv_p.y);
            let Some(v_cap) = builder.vertex(VKey::RootCapEdge(tool_eid, is_top_cap), p_cap) else {
                return Ok(None);
            };

            // Determine kept parameter sub-interval [kt0, kt1] along `crv`'s own direction.
            let (kt0, kt1, sv, ev) = if in_a {
                // Exiting: keep half containing A.
                if fwd {
                    let Some(sv) = builder.vertex(VKey::Tool(va), pa) else {
                        return Ok(None);
                    };
                    (ivl.min(), t_cap, sv, v_cap)
                } else {
                    let Some(ev) = builder.vertex(VKey::Tool(va), pa) else {
                        return Ok(None);
                    };
                    (t_cap, ivl.max(), v_cap, ev)
                }
            } else if fwd {
                // Entering: keep half containing B.
                let Some(ev) = builder.vertex(VKey::Tool(vb), pb) else {
                    return Ok(None);
                };
                (t_cap, ivl.max(), v_cap, ev)
            } else {
                let Some(sv) = builder.vertex(VKey::Tool(vb), pb) else {
                    return Ok(None);
                };
                (ivl.min(), t_cap, sv, v_cap)
            };
            let Some((trimmed_c, trimmed_ivl, trimmed_uv)) =
                trim_curve_pair(k, crv, Some(uv_ref), kt0, kt1)?
            else {
                return Ok(None);
            };
            let Some(eid) = builder.keyed_edge(
                k,
                EKey::ToolClippedCap(tool_eid, is_top_cap),
                sv,
                ev,
                trimmed_c,
                trimmed_ivl,
                e_rec.tolerance,
                EdgeOrigin::FromB(tool_eid, false),
            )?
            else {
                return Ok(None);
            };
            root_edge_clips.insert(
                tool_eid,
                RootClipRecord {
                    new_eid: eid,
                    kept_t0: trimmed_ivl.min(),
                    kept_t1: trimmed_ivl.max(),
                },
            );
            if in_a {
                if exit_info.is_some() {
                    return Ok(None);
                }
                exit_info = Some((v_cap, p_cap, uv_cap));
                clipped_loop.push((eid, fwd, trimmed_uv));
            } else {
                if enter_info.is_some() {
                    return Ok(None);
                }
                enter_info = Some((v_cap, p_cap, uv_cap));
                insert_arc_at = Some(clipped_loop.len());
                clipped_loop.push((eid, fwd, trimmed_uv));
            }
        }

        let (Some((v_exit, p_exit, uv_exit)), Some((v_enter, p_enter, uv_enter)), Some(arc_pos)) =
            (exit_info, enter_info, insert_arc_at)
        else {
            return Ok(None);
        };

        // Construct exact circular arc on `z = z_cap` from `p_exit` to `p_enter`.
        let step_exit = root_cone.convert_uv_from_nurbs_to_step(k, uv_exit)?;
        let step_enter = root_cone.convert_uv_from_nurbs_to_step(k, uv_enter)?;
        let can = root_cone.canonical();
        let center = can.origin.origin()
            + can.origin.z_axis() * (p_exit - can.origin.origin()).dot(can.origin.z_axis());
        let frame = Axis2Placement::new(center, can.origin.x_axis(), can.origin.y_axis());
        let (deg_lo, deg_hi, arc_fwd, arc_sv, arc_ev) = if step_exit.x < step_enter.x {
            (step_exit.x, step_enter.x, true, v_exit, v_enter)
        } else if step_enter.x < step_exit.x {
            (step_enter.x, step_exit.x, false, v_enter, v_exit)
        } else {
            return Ok(None);
        };
        let circle = Ellipse::create_canonical_circle(
            k,
            &frame,
            tool.r_root,
            Some(&Extent1d::from_min_max(deg_lo, deg_hi)),
            Some(false),
        )?;
        let arc_curve = Curve::from(circle);
        let arc_ivl = arc_curve.natural_interval();
        let Some(uv_on_root) =
            drop_single_uv(k, root_surf_ref, &root_dom, &arc_curve, arc_ivl, ssi_tol)?
        else {
            return Ok(None);
        };
        let cap = if is_top_cap { &shaft.top } else { &shaft.bot };
        let Some(uv_on_cap) =
            drop_single_uv(k, &cap.surface, &cap.dom, &arc_curve, arc_ivl, ssi_tol)?
        else {
            return Ok(None);
        };
        let (Some(gap_root), Some(gap_cap)) = (
            proved_trim_gap(k, root_surf_ref, &uv_on_root, &arc_curve, arc_ivl, zone)?,
            proved_trim_gap(k, &cap.surface, &uv_on_cap, &arc_curve, arc_ivl, zone)?,
        ) else {
            return Ok(None);
        };
        let arc_tol = zone.max(gap_root).max(gap_cap);
        if !arc_tol.is_finite() || arc_tol > zone {
            return Ok(None);
        }
        let Some(arc_eid) = builder.push_edge(
            k,
            arc_sv,
            arc_ev,
            arc_curve,
            arc_ivl,
            arc_tol,
            EdgeOrigin::New,
        )?
        else {
            return Ok(None);
        };
        // Verify orientation of arc endpoints against `p_exit` / `p_enter`.
        let (Some(sv_p), Some(ev_p)) = (builder.vertex_point(arc_sv), builder.vertex_point(arc_ev))
        else {
            return Ok(None);
        };
        if arc_fwd && (sv_p.distance(p_exit) > 4.0 * zone || ev_p.distance(p_enter) > 4.0 * zone) {
            return Ok(None);
        }
        if !arc_fwd && (sv_p.distance(p_enter) > 4.0 * zone || ev_p.distance(p_exit) > 4.0 * zone) {
            return Ok(None);
        }
        clipped_loop.insert(arc_pos, (arc_eid, arc_fwd, Some(uv_on_root)));

        // Record the opposite-directed arc onto the cap plane's notch list.
        let cap_fwd = opposite_fwd(cut_out_same, arc_fwd, cap.outward_same);
        let Some(he) = make_directed_half_edge(k, &builder, arc_eid, cap_fwd, uv_on_cap)? else {
            return Ok(None);
        };
        if is_top_cap {
            top_notch_edges.push(he);
        } else {
            bot_notch_edges.push(he);
        }

        // Tighten UV domain to clipped loop, respecting the root cylinder's axial direction.
        let mut new_dom = root_dom;
        let root_v_up = can.origin.z_axis().dot(shaft.c_axis) > 0.0;
        if keep_above == root_v_up {
            new_dom.min.y = new_dom.min.y.max(uv_exit.y.min(uv_enter.y) - 1e-9);
        } else {
            new_dom.max.y = new_dom.max.y.min(uv_exit.y.max(uv_enter.y) + 1e-9);
        }
        if !(new_dom.max.y > new_dom.min.y) {
            return Ok(None);
        }
        builder.faces.push(CutFace {
            surface: root_surf_ref.copy(k)?,
            uv_domain: new_dom,
            outward_same: cut_out_same,
            loop_edges: clipped_loop,
            origin: FaceOrigin::FromB(f_root, false),
        });
    }

    // ---- Step B: Main constant-radius flank faces ---------------------------------------
    // Remember the join profile edge trimmed at `r = R` (`v = v_main_hi`) when runout exists.
    let mut main_joins: [Option<JoinInfo>; 2] = [None, None];
    let u_per = shaft.u_max - shaft.u_min;
    let seam_guard = (10.0 * zone * u_per / (TAU * shaft.radius)).max(1e-7 * u_per);

    let Some((exit, prepared)) = prepare_sections(
        k,
        &shaft,
        &tool,
        brep2,
        &builder,
        &kept_tool_root_edges,
        &root_edge_clips,
        seam_guard,
        ssi_tol,
    )?
    else {
        return Ok(None);
    };
    let mut prepared = prepared.into_iter();
    for (flank_idx, flank) in [(0_usize, &tool.main_lo), (1_usize, &tool.main_hi)] {
        k.check_cancelled(OP)?;
        let is_hi = flank_idx == 1;
        let Some(f_surf) = face2::surface(brep2, flank.face)? else {
            return Ok(None);
        };
        let Some(PreparedSection::Main(section)) = prepared.next() else {
            return Ok(None);
        };
        let MainSection {
            u_r,
            v_cyl_lo,
            v_cyl_hi,
            points,
            segments,
            root_side,
            top_prof_tool_edge,
            vid_root_lo,
            vid_root_hi,
            v_root_lo,
            v_root_hi,
            bottom,
        } = *section;
        let cut_out_same = !flank.outward_same;
        let u_root = flank.u_root;
        let (u_kept_lo, u_kept_hi) = (u_root.min(u_r), u_root.max(u_r));
        // Create outer cylinder vertices & helical edges in ascending `v`.
        let mut outer_edges: Vec<(usize, Curve)> =
            Vec::with_capacity(points.len().saturating_sub(1));
        let mut outer_verts: Vec<usize> = Vec::with_capacity(points.len());
        for (bi, &pt) in points.iter().enumerate() {
            let vkey = if bi == 0 {
                VKey::MainFlankCapCyl(false, is_hi)
            } else if bi + 1 == points.len() {
                if tool.runout.is_none() {
                    VKey::MainFlankCapCyl(true, is_hi)
                } else {
                    VKey::FlankJoinCyl(is_hi)
                }
            } else {
                VKey::MainFlankSeam(is_hi, bi)
            };
            let Some(vid) = builder.vertex(vkey, pt) else {
                return Ok(None);
            };
            outer_verts.push(vid);
        }

        // In flank UV space, the outer side `u = u_r` runs:
        // - UP in `v` (forward) when `u_root == 0.0` (right side of CCW loop),
        // - DOWN in `v` (reversed) when `u_root == 1.0` (left side of CCW loop).
        let outer_flank_fwd = u_root < u_r;
        let outer_cyl_fwd = opposite_fwd(cut_out_same, outer_flank_fwd, shaft.cyl_outward_same);

        for ((c3d, c_ivl, uv_flank, uv_cyl, e_tol), pair) in
            segments.into_iter().zip(outer_verts.windows(2))
        {
            k.check_cancelled(OP)?;
            let &[sv, ev] = pair else { return Ok(None) };
            let Some(eid) = builder.push_edge(k, sv, ev, c3d, c_ivl, e_tol, EdgeOrigin::New)?
            else {
                return Ok(None);
            };
            let Some(he) = make_directed_half_edge(k, &builder, eid, outer_cyl_fwd, uv_cyl)? else {
                return Ok(None);
            };
            cyl_half_edges.push(he);
            outer_edges.push((eid, uv_flank));
        }

        let Some(&vid_cyl_lo) = outer_verts.first() else {
            return Ok(None);
        };
        let Some(p_root_hi) = builder.vertex_point(vid_root_hi) else {
            return Ok(None);
        };
        let (bot_va, bot_vb) = if u_root < u_r {
            (vid_root_lo, vid_cyl_lo)
        } else {
            (vid_cyl_lo, vid_root_lo)
        };
        let (bot_c3d, bot_ivl, bot_uv_flank, bot_uv_cap, bot_dev) = bottom;
        let Some(bot_eid) = builder.push_edge(
            k,
            bot_va,
            bot_vb,
            bot_c3d,
            bot_ivl,
            bot_dev,
            EdgeOrigin::New,
        )?
        else {
            return Ok(None);
        };
        let bot_cap_fwd = opposite_fwd(cut_out_same, true, shaft.bot.outward_same);
        let Some(bot_he) = make_directed_half_edge(k, &builder, bot_eid, bot_cap_fwd, bot_uv_cap)?
        else {
            return Ok(None);
        };
        bot_notch_edges.push(bot_he);

        // 5. Top closure: either trimmed join profile edge at `v = v_main_hi` (with runout)
        //    or top cap spiral at `z = z_hi` (without runout).
        let Some(&vid_cyl_hi) = outer_verts.last() else {
            return Ok(None);
        };
        let Some(p_cyl_hi) = builder.vertex_point(vid_cyl_hi) else {
            return Ok(None);
        };
        // Top closure in flank CCW loop runs in DECREASING `u`:
        // - if `u_root < u_r`: from `vid_cyl_hi` -> `vid_root_hi`
        // - if `u_r < u_root`: from `vid_root_hi` -> `vid_cyl_hi`
        let (top_eid, top_flank_fwd, top_uv_flank) = if tool.runout.is_some() {
            let Some((prof_tool_eid, prof_uv)) = top_prof_tool_edge else {
                return Ok(None);
            };
            let pe = brep2.edge(prof_tool_eid)?;
            let Some(pcrv) = pe.curve.as_ref() else {
                return Ok(None);
            };
            let pivl = pe.interval;
            let pu0 = prof_uv.evaluate_point(k, pivl.min())?.x;
            let pu1 = prof_uv.evaluate_point(k, pivl.max())?.x;
            let Some(t_r) = bisect_monotone(
                |t| Ok(shaft.r_of(pcrv.evaluate_point(k, t)?)),
                pivl.min(),
                pivl.max(),
                shaft.radius,
            )?
            else {
                return Ok(None);
            };
            let (kt0, kt1, sv, ev, root_to_cyl) = if (pu0 - u_root).abs() < (pu1 - u_root).abs() {
                (pivl.min(), t_r, vid_root_hi, vid_cyl_hi, true)
            } else {
                (t_r, pivl.max(), vid_cyl_hi, vid_root_hi, false)
            };
            let Some((tc, tivl, Some(tuv))) = trim_curve_pair(k, pcrv, Some(&prof_uv), kt0, kt1)?
            else {
                return Ok(None);
            };
            let Some(jeid) = builder.keyed_edge(
                k,
                EKey::ToolTrimmedAtR(prof_tool_eid),
                sv,
                ev,
                tc,
                tivl,
                pe.tolerance,
                EdgeOrigin::FromB(prof_tool_eid, false),
            )?
            else {
                return Ok(None);
            };
            // On main flank, top edge goes in decreasing `u`:
            // - if `u_root < u_r`: `cyl -> root`, so `fwd = !root_to_cyl`
            // - if `u_r < u_root`: `root -> cyl`, so `fwd = root_to_cyl`
            let tfwd = if u_root < u_r {
                !root_to_cyl
            } else {
                root_to_cyl
            };
            if let Some(slot) = main_joins.get_mut(flank_idx) {
                *slot = Some(JoinInfo {
                    tool_eid: prof_tool_eid,
                    eid: jeid,
                    v_cyl: vid_cyl_hi,
                    p_cyl: p_cyl_hi,
                    root_to_cyl,
                });
            }
            (jeid, tfwd, tuv)
        } else {
            let top_sub_dom = Extent2d::from_bounds(
                u_kept_lo,
                (v_root_hi.min(v_cyl_hi) - 0.5).max(flank.v_lo),
                u_kept_hi,
                (v_root_hi.max(v_cyl_hi) + 0.5).min(flank.v_hi),
            );
            let (top_va, top_vb, top_pa, top_pb) = if u_root < u_r {
                (vid_cyl_hi, vid_root_hi, p_cyl_hi, p_root_hi)
            } else {
                (vid_root_hi, vid_cyl_hi, p_root_hi, p_cyl_hi)
            };
            let Some((top_c3d, top_ivl, top_uv_flank, top_uv_cap, top_dev)) =
                intersect_sweep_with_cap(
                    k,
                    f_surf,
                    &top_sub_dom,
                    &shaft.top.surface,
                    &shaft.top.dom,
                    top_pa,
                    top_pb,
                    ssi_tol,
                    zone,
                )?
            else {
                return Ok(None);
            };
            let Some(teid) = builder.push_edge(
                k,
                top_va,
                top_vb,
                top_c3d,
                top_ivl,
                top_dev,
                EdgeOrigin::New,
            )?
            else {
                return Ok(None);
            };
            let top_cap_fwd = opposite_fwd(cut_out_same, true, shaft.top.outward_same);
            let Some(top_he) = make_directed_half_edge(k, &builder, teid, top_cap_fwd, top_uv_cap)?
            else {
                return Ok(None);
            };
            top_notch_edges.push(top_he);
            (teid, true, top_uv_flank)
        };

        // 6. Assemble main flank CCW loop in `(u, v)`.
        let mut loop_edges: Vec<(usize, bool, Option<Curve>)> =
            Vec::with_capacity(2 + outer_edges.len() + root_side.len());
        if u_root < u_r {
            // Bottom (root -> cyl), Right (outer up), Top (cyl -> root), Left (root down).
            loop_edges.push((bot_eid, true, Some(bot_uv_flank)));
            for (oeid, ouv) in outer_edges {
                loop_edges.push((oeid, true, Some(ouv)));
            }
            loop_edges.push((top_eid, top_flank_fwd, Some(top_uv_flank)));
            for &(_, reid, ascending, ref ruv, _, _) in root_side.iter().rev() {
                loop_edges.push((reid, !ascending, Some(ruv.copy(k)?)));
            }
        } else {
            // Bottom (cyl -> root), Right (root up), Top (root -> cyl), Left (outer down).
            loop_edges.push((bot_eid, true, Some(bot_uv_flank)));
            for &(_, reid, ascending, ref ruv, _, _) in &root_side {
                loop_edges.push((reid, ascending, Some(ruv.copy(k)?)));
            }
            loop_edges.push((top_eid, top_flank_fwd, Some(top_uv_flank)));
            for (oeid, ouv) in outer_edges.into_iter().rev() {
                loop_edges.push((oeid, false, Some(ouv)));
            }
        }
        let v_kept_lo = v_root_lo.min(v_cyl_lo);
        let v_kept_hi = v_root_hi.max(v_cyl_hi);
        let kept_dom = Extent2d::from_bounds(u_kept_lo, v_kept_lo, u_kept_hi, v_kept_hi);
        builder.faces.push(CutFace {
            surface: f_surf.copy(k)?,
            uv_domain: kept_dom,
            outward_same: cut_out_same,
            loop_edges,
            origin: FaceOrigin::FromB(flank.face, false),
        });
    }

    // ---- Step C: Optional runout section (`run_root`, `run_flank_lo`, `run_flank_hi`) ---
    if let Some(runout) = &tool.runout {
        k.check_cancelled(OP)?;
        let Some(root_surf) = face2::surface(brep2, runout.root_face)? else {
            return Ok(None);
        };
        let SurfaceKind::BSpline(net_root) = root_surf.kind() else {
            return Ok(None);
        };
        let root_cut_out_same = !runout.root_outward_same;

        let Some(v_exit) = exit else { return Ok(None) };
        let p_exit_0 = net_root.evaluate_point(Point2::new(0.0, v_exit))?;
        let p_exit_1 = net_root.evaluate_point(Point2::new(1.0, v_exit))?;
        if (shaft.r_of(p_exit_0) - shaft.radius).abs() > 2.0 * zone
            || (shaft.r_of(p_exit_1) - shaft.radius).abs() > 2.0 * zone
        {
            return Ok(None);
        }
        let Some(u_exit_cyl) = shaft.u_of_point(k, p_exit_0)? else {
            return Ok(None);
        };
        if (u_exit_cyl - shaft.u_min).abs() <= seam_guard
            || (shaft.u_max - u_exit_cyl).abs() <= seam_guard
        {
            return Ok(None);
        }

        let z_e0 = shaft.z_of(p_exit_0);
        let z_e1 = shaft.z_of(p_exit_1);
        let (u_lo_z, u_hi_z, z_bot_exit, z_top_exit) = if z_e0 < z_e1 {
            (0.0, 1.0, z_e0, z_e1)
        } else {
            (1.0, 0.0, z_e1, z_e0)
        };
        if !(z_bot_exit > shaft.z_lo + zone && z_bot_exit < shaft.z_hi - zone) {
            return Ok(None);
        }
        let runout_clips_top = if z_top_exit <= shaft.z_hi - zone {
            false
        } else if z_top_exit >= shaft.z_hi + zone {
            true
        } else {
            return Ok(None);
        };

        // 2. Extract exact `v = v_exit` iso-curve on `run_root`, optionally clipped at `z_hi`.
        let root_full_dom = Extent2d::from_bounds(0.0, runout.v_lo, 1.0, runout.v_hi);
        let iso_exit_res = net_root.create_iso_parametric_curve(
            k,
            SurfParamType::V,
            v_exit,
            IsoCurveOptions {
                domain: Some(root_full_dom),
                uv_iso_curve: false,
            },
        )?;
        let iso_exit_full = Curve::from(iso_exit_res.curve);
        let (u_exit_a, u_exit_b) = if runout_clips_top {
            let Some(u_cap) = bisect_monotone(
                |u| Ok(shaft.z_of(iso_exit_full.evaluate_point(k, u)?)),
                0.0,
                1.0,
                shaft.z_hi,
            )?
            else {
                return Ok(None);
            };
            if u_lo_z < u_hi_z {
                (0.0, u_cap)
            } else {
                (u_cap, 1.0)
            }
        } else {
            (0.0, 1.0)
        };
        let Some((exit_c3d, exit_ivl, _)) =
            trim_curve_pair(k, &iso_exit_full, None, u_exit_a, u_exit_b)?
        else {
            return Ok(None);
        };
        let p_ex_a = exit_c3d.evaluate_point(k, exit_ivl.min())?;
        let p_ex_b = exit_c3d.evaluate_point(k, exit_ivl.max())?;
        let (vkey_ex_a, vkey_ex_b) = if u_lo_z < u_hi_z {
            (VKey::RunoutRootExit(false), VKey::RunoutRootExit(true))
        } else {
            (VKey::RunoutRootExit(true), VKey::RunoutRootExit(false))
        };
        let (Some(sv_exit), Some(ev_exit)) = (
            builder.vertex(vkey_ex_a, p_ex_a),
            builder.vertex(vkey_ex_b, p_ex_b),
        ) else {
            return Ok(None);
        };
        let exit_uv_root = uv_line(
            Point2::new(u_exit_a, v_exit),
            Point2::new(u_exit_b, v_exit),
            exit_ivl,
        )?;
        let exit_uv_cyl = uv_line(
            Point2::new(u_exit_cyl, shaft.v_of_z(shaft.z_of(p_ex_a))),
            Point2::new(u_exit_cyl, shaft.v_of_z(shaft.z_of(p_ex_b))),
            exit_ivl,
        )?;
        let (Some(g_r), Some(g_c)) = (
            proved_trim_gap(k, root_surf, &exit_uv_root, &exit_c3d, exit_ivl, zone)?,
            proved_trim_gap(
                k,
                &shaft.cyl_surface,
                &exit_uv_cyl,
                &exit_c3d,
                exit_ivl,
                zone,
            )?,
        ) else {
            return Ok(None);
        };
        // (the runout root's bound holds the net's distance from the screw definition)
        let exit_tol = zone.max(g_r).max(g_c);
        let Some(exit_eid) = builder.push_edge(
            k,
            sv_exit,
            ev_exit,
            exit_c3d,
            exit_ivl,
            exit_tol,
            EdgeOrigin::New,
        )?
        else {
            return Ok(None);
        };
        // On `run_root`'s CCW loop, the top side `v = v_exit` runs in DECREASING `u` (`u_exit_b -> u_exit_a`),
        // so `exit_eid` (which increases in `u`) is used with `fwd = false` on `run_root`.
        let exit_cyl_fwd = opposite_fwd(root_cut_out_same, false, shaft.cyl_outward_same);
        let Some(exit_he) =
            make_directed_half_edge(k, &builder, exit_eid, exit_cyl_fwd, exit_uv_cyl)?
        else {
            return Ok(None);
        };
        cyl_half_edges.push(exit_he);

        // 3. Determine upper cutoff `v_hi_limit` along `u = u_hi_z` (`v_exit` if clean, `v_top_cap` if clipped).
        let v_hi_limit = if runout_clips_top {
            let Some(vc) = bisect_monotone(
                |v| Ok(shaft.z_of(net_root.evaluate_point(Point2::new(u_hi_z, v))?)),
                runout.v_lo,
                v_exit,
                shaft.z_hi,
            )?
            else {
                return Ok(None);
            };
            vc
        } else {
            v_exit
        };
        let v_limit_for_u = |u: f64| -> f64 {
            if (u - u_hi_z).abs() < 0.5 {
                v_hi_limit
            } else {
                v_exit
            }
        };

        // 4. Collect `run_root`'s start profile edge + side helix edges along `u = 0` and `u = 1`,
        //    clipping the final helix edge on each side at `v_limit_for_u(u)`.
        let mut runout_clips: BTreeMap<EdgeId, RunoutHelixClip> = BTreeMap::new();
        let mut runout_kept: BTreeMap<EdgeId, usize> = BTreeMap::new();

        let Some(root_eus) = single_loop_edgeuses(brep2, runout.root_face)? else {
            return Ok(None);
        };
        let mut start_prof_edge: Option<(usize, bool, Curve)> = None;
        let mut u0_edges: Vec<(f64, usize, bool, Curve)> = Vec::new();
        let mut u1_edges: Vec<(f64, usize, bool, Curve)> = Vec::new();
        let mut vid_hi_cap_root: Option<usize> = None;

        for (tool_eid, fwd, uv_opt) in root_eus {
            let Some(uv) = uv_opt else {
                return Ok(None);
            };
            let pe = brep2.edge(tool_eid)?;
            let Some(crv) = pe.curve.as_ref() else {
                return Ok(None);
            };
            let ivl = pe.interval;
            let p0 = uv.evaluate_point(k, ivl.min())?;
            let p1 = uv.evaluate_point(k, ivl.max())?;
            if (p0.y - runout.v_lo).abs() <= 1e-6 && (p1.y - runout.v_lo).abs() <= 1e-6 {
                let Some(eid) = builder.tool_edge(k, brep2, tool_eid)? else {
                    return Ok(None);
                };
                start_prof_edge = Some((eid, fwd, uv));
                continue;
            }
            let side_u = if (p0.x - 0.0).abs() <= 1e-6 && (p1.x - 0.0).abs() <= 1e-6 {
                0.0
            } else if (p0.x - 1.0).abs() <= 1e-6 && (p1.x - 1.0).abs() <= 1e-6 {
                1.0
            } else {
                continue;
            };
            let v_lim = v_limit_for_u(side_u);
            let va = p0.y.min(p1.y);
            let vb = p0.y.max(p1.y);
            if va >= v_lim - 1e-7 {
                continue;
            }
            let ascending = p1.y > p0.y;
            if vb <= v_lim + 1e-7 {
                let Some(eid) = builder.tool_edge(k, brep2, tool_eid)? else {
                    return Ok(None);
                };
                runout_kept.insert(tool_eid, eid);
                if side_u < 0.5 {
                    u0_edges.push((va, eid, ascending, uv));
                } else {
                    u1_edges.push((va, eid, ascending, uv));
                }
            } else {
                // Edge straddles `v_lim`: trim to `[va, v_lim]`.
                let Some(t_lim) = bisect_monotone(
                    |t| Ok(uv.evaluate_point(k, t)?.y),
                    ivl.min(),
                    ivl.max(),
                    v_lim,
                )?
                else {
                    return Ok(None);
                };
                let p_lim = crv.evaluate_point(k, t_lim)?;
                let Some((v0_id, v1_id, pt0, pt1)) = edge_endpoints(k, brep2, tool_eid)? else {
                    return Ok(None);
                };
                let is_hi_side = (side_u - u_hi_z).abs() < 0.5;
                let end_vkey = if is_hi_side && runout_clips_top {
                    VKey::RunoutRootClip(tool_eid)
                } else {
                    VKey::RunoutRootExit(is_hi_side)
                };
                let Some(v_lim_id) = builder.vertex(end_vkey, p_lim) else {
                    return Ok(None);
                };
                if is_hi_side && runout_clips_top {
                    vid_hi_cap_root = Some(v_lim_id);
                }
                let (kt0, kt1, sv, ev) = if ascending {
                    let Some(sv) = builder.vertex(VKey::Tool(v0_id), pt0) else {
                        return Ok(None);
                    };
                    (ivl.min(), t_lim, sv, v_lim_id)
                } else {
                    let Some(ev) = builder.vertex(VKey::Tool(v1_id), pt1) else {
                        return Ok(None);
                    };
                    (t_lim, ivl.max(), v_lim_id, ev)
                };
                let Some((tc, tivl, Some(tuv))) = trim_curve_pair(k, crv, Some(&uv), kt0, kt1)?
                else {
                    return Ok(None);
                };
                let Some(eid) = builder.keyed_edge(
                    k,
                    EKey::ToolRunoutClip(tool_eid),
                    sv,
                    ev,
                    tc,
                    tivl,
                    pe.tolerance,
                    EdgeOrigin::FromB(tool_eid, false),
                )?
                else {
                    return Ok(None);
                };
                runout_clips.insert(
                    tool_eid,
                    RunoutHelixClip {
                        new_eid: eid,
                        kept_t0: tivl.min(),
                        kept_t1: tivl.max(),
                    },
                );
                if side_u < 0.5 {
                    u0_edges.push((va, eid, ascending, tuv));
                } else {
                    u1_edges.push((va, eid, ascending, tuv));
                }
            }
        }
        let Some((sp_eid, sp_fwd, sp_uv)) = start_prof_edge else {
            return Ok(None);
        };
        if u0_edges.is_empty() || u1_edges.is_empty() {
            return Ok(None);
        }
        u0_edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        u1_edges.sort_by(|a, b| a.0.total_cmp(&b.0));

        // 5. Optional top-cap cut across `run_root` when `runout_clips_top` (`m6-2-28`).
        let root_cap_edge = if runout_clips_top {
            let Some(v_cap_root) = vid_hi_cap_root else {
                return Ok(None);
            };
            let v_exit_top = if u_lo_z < u_hi_z { ev_exit } else { sv_exit };
            let (Some(p_cap_root), Some(p_exit_top)) = (
                builder.vertex_point(v_cap_root),
                builder.vertex_point(v_exit_top),
            ) else {
                return Ok(None);
            };
            let sub_dom =
                Extent2d::from_bounds(0.0, (v_hi_limit - 0.5).max(runout.v_lo), 1.0, v_exit);
            // In `run_root`'s CCW loop, the corner cut at `z_hi` runs:
            // - if `u_hi_z == 1.0`: between `u1_edges` (top of right side) and `exit_eid` (top):
            //   `v_cap_root -> v_exit_top`!
            // - if `u_hi_z == 0.0`: between `exit_eid` (top) and `u0_edges` (top of left side):
            //   `v_exit_top -> v_cap_root`!
            let (va, vb, pa, pb) = if u_hi_z > 0.5 {
                (v_cap_root, v_exit_top, p_cap_root, p_exit_top)
            } else {
                (v_exit_top, v_cap_root, p_exit_top, p_cap_root)
            };
            let Some((c3d, civl, uv_root, uv_cap, dev)) = intersect_sweep_with_cap(
                k,
                root_surf,
                &sub_dom,
                &shaft.top.surface,
                &shaft.top.dom,
                pa,
                pb,
                ssi_tol,
                zone,
            )?
            else {
                return Ok(None);
            };
            let Some(ceid) = builder.push_edge(k, va, vb, c3d, civl, dev, EdgeOrigin::New)? else {
                return Ok(None);
            };
            let cap_fwd = opposite_fwd(root_cut_out_same, true, shaft.top.outward_same);
            let Some(he) = make_directed_half_edge(k, &builder, ceid, cap_fwd, uv_cap)? else {
                return Ok(None);
            };
            top_notch_edges.push(he);
            Some((ceid, uv_root))
        } else {
            None
        };

        // Assemble `run_root` CCW loop: bottom (`sp_eid`), right (`u1` up), [cap if u_hi==1],
        // top (`exit_eid` reversed), [cap if u_hi==0], left (`u0` down).
        let mut root_loop: Vec<(usize, bool, Option<Curve>)> =
            Vec::with_capacity(3 + u0_edges.len() + u1_edges.len());
        root_loop.push((sp_eid, sp_fwd, Some(sp_uv)));
        for (_, eid, ascending, uv) in u1_edges {
            root_loop.push((eid, ascending, Some(uv)));
        }
        let mut root_cap_edge = root_cap_edge;
        if u_hi_z > 0.5 {
            if let Some((ceid, cuv)) = root_cap_edge.take() {
                root_loop.push((ceid, true, Some(cuv)));
            }
        }
        root_loop.push((exit_eid, false, Some(exit_uv_root)));
        if let Some((ceid, cuv)) = root_cap_edge.take() {
            root_loop.push((ceid, true, Some(cuv)));
        }
        for (_, eid, ascending, uv) in u0_edges.into_iter().rev() {
            root_loop.push((eid, !ascending, Some(uv)));
        }
        builder.faces.push(CutFace {
            surface: root_surf.copy(k)?,
            uv_domain: Extent2d::from_bounds(0.0, runout.v_lo, 1.0, v_exit),
            outward_same: root_cut_out_same,
            loop_edges: root_loop,
            origin: FaceOrigin::FromB(runout.root_face, false),
        });

        let flanks = [&runout.flank_lo, &runout.flank_hi];
        for (flank_idx, rflank) in flanks.into_iter().enumerate() {
            k.check_cancelled(OP)?;
            let is_hi = flank_idx == 1;
            let Some(join) = main_joins.get(flank_idx).and_then(Option::as_ref) else {
                return Ok(None);
            };
            let Some(rf_surf) = face2::surface(brep2, rflank.face)? else {
                return Ok(None);
            };
            let rf_cut_out_same = !rflank.outward_same;
            let u_root = rflank.u_root;
            let u_kept_lo = u_root.min(rflank.u_at_r);
            let u_kept_hi = u_root.max(rflank.u_at_r);
            let clips_top_cap = is_hi && runout_clips_top;
            let v_end_root = if clips_top_cap { v_hi_limit } else { v_exit };

            // Collect inner root-helix edges along `u = u_root` (already created by `run_root`!).
            let Some(rf_eus) = single_loop_edgeuses(brep2, rflank.face)? else {
                return Ok(None);
            };
            let mut rf_root_side: Vec<(f64, usize, bool, Curve)> = Vec::new();
            let mut start_join_uv: Option<Curve> = None;
            for (tool_eid, _, uv_opt) in rf_eus {
                let Some(uv) = uv_opt else {
                    return Ok(None);
                };
                let pe = brep2.edge(tool_eid)?;
                let ivl = pe.interval;
                let p0 = uv.evaluate_point(k, ivl.min())?;
                let p1 = uv.evaluate_point(k, ivl.max())?;
                if (p0.y - runout.v_lo).abs() <= 1e-6 && (p1.y - runout.v_lo).abs() <= 1e-6 {
                    if tool_eid != join.tool_eid {
                        return Ok(None);
                    }
                    // Trim `uv` to match `join.eid`'s exact interval.
                    let je = builder
                        .edges
                        .get(join.eid)
                        .ok_or_else(|| bad("join edge"))?;
                    let mut ucopy = uv.copy(k)?;
                    let mut uivl = je.interval;
                    ucopy.trim(k, &mut uivl, TrimMode::Silent)?;
                    let u_nat = ucopy.natural_interval();
                    let scale = 1.0 + je.interval.min().abs().max(je.interval.max().abs());
                    if (u_nat.min() - je.interval.min()).abs() > 1e-7 * scale
                        || (u_nat.max() - je.interval.max()).abs() > 1e-7 * scale
                    {
                        return Ok(None);
                    }
                    start_join_uv = Some(ucopy);
                    continue;
                }
                if (p0.x - u_root).abs() <= 1e-6 && (p1.x - u_root).abs() <= 1e-6 {
                    if let Some(&keid) = runout_kept.get(&tool_eid) {
                        let ascending = p1.y > p0.y;
                        rf_root_side.push((p0.y.min(p1.y), keid, ascending, uv));
                    } else if let Some(clip) = runout_clips.get(&tool_eid) {
                        let Some(crv) = pe.curve.as_ref() else {
                            return Ok(None);
                        };
                        let Some((_, _, Some(tuv))) =
                            trim_curve_pair(k, crv, Some(&uv), clip.kept_t0, clip.kept_t1)?
                        else {
                            return Ok(None);
                        };
                        let tp0 = tuv.evaluate_point(k, clip.kept_t0)?;
                        let tp1 = tuv.evaluate_point(k, clip.kept_t1)?;
                        let ascending = tp1.y > tp0.y;
                        rf_root_side.push((tp0.y.min(tp1.y), clip.new_eid, ascending, tuv));
                    }
                }
            }
            let Some(join_uv) = start_join_uv else {
                return Ok(None);
            };
            if rf_root_side.is_empty() {
                return Ok(None);
            }
            rf_root_side.sort_by(|a, b| a.0.total_cmp(&b.0));

            let Some(last_rf_root) = rf_root_side.last() else {
                return Ok(None);
            };
            let last_rf_e = builder
                .edges
                .get(last_rf_root.1)
                .ok_or_else(|| bad("rf root e"))?;
            let vid_rf_root_end = if last_rf_root.2 {
                last_rf_e.end_v
            } else {
                last_rf_e.start_v
            };
            let Some(p_rf_root_end) = builder.vertex_point(vid_rf_root_end) else {
                return Ok(None);
            };

            let Some(PreparedSection::Runout(ssi_dom, ssi)) = prepared.next() else {
                return Ok(None);
            };
            // Collect, orient in ascending `v` on `rf_surf`, and sort seam-split pieces.
            let mut pieces: Vec<RunoutPiece> = Vec::new();
            for (idx, c3d) in ssi.curves_3d.iter().enumerate() {
                if ssi.curve_types.get(idx) == Some(&TsectCurveType::Touching) {
                    continue;
                }
                let ivl = c3d.natural_interval();
                let mut curve = c3d.copy(k)?;
                let mut uv1 =
                    if let Some(u) = ssi.surface1_uv_curves.get(idx).and_then(Option::as_ref) {
                        u.copy(k)?
                    } else {
                        let Some(u) = drop_single_uv(k, rf_surf, &ssi_dom, &curve, ivl, ssi_tol)?
                        else {
                            return Ok(None);
                        };
                        u
                    };
                let mut uv2 =
                    if let Some(u) = ssi.surface2_uv_curves.get(idx).and_then(Option::as_ref) {
                        u.copy(k)?
                    } else {
                        let Some(u) = drop_single_uv(
                            k,
                            &shaft.cyl_surface,
                            &shaft.cyl_dom,
                            &curve,
                            ivl,
                            ssi_tol,
                        )?
                        else {
                            return Ok(None);
                        };
                        u
                    };
                let v0 = uv1.evaluate_point(k, ivl.min())?.y;
                let v1 = uv1.evaluate_point(k, ivl.max())?.y;
                if (v1 - v0).abs() < 1e-9 {
                    continue;
                }
                if v1 < v0 {
                    let new_ivl = curve.reverse_parameterization(k, &ivl)?;
                    let uv1_ivl = uv1.reverse_parameterization(k, &ivl)?;
                    let uv2_ivl = uv2.reverse_parameterization(k, &ivl)?;
                    let scale = 1.0 + new_ivl.min().abs().max(new_ivl.max().abs());
                    if (uv1_ivl.min() - new_ivl.min()).abs() > 1e-8 * scale
                        || (uv1_ivl.max() - new_ivl.max()).abs() > 1e-8 * scale
                        || (uv2_ivl.min() - new_ivl.min()).abs() > 1e-8 * scale
                        || (uv2_ivl.max() - new_ivl.max()).abs() > 1e-8 * scale
                    {
                        return Ok(None);
                    }
                }
                let final_ivl = curve.natural_interval();
                let vs = uv1.evaluate_point(k, final_ivl.min())?.y;
                let ve = uv1.evaluate_point(k, final_ivl.max())?.y;
                let (Some(g1), Some(g2)) = (
                    proved_trim_gap(k, rf_surf, &uv1, &curve, final_ivl, zone)?,
                    proved_trim_gap(k, &shaft.cyl_surface, &uv2, &curve, final_ivl, zone)?,
                ) else {
                    return Ok(None);
                };
                // (the edge covers the wall's net bound beside the zone: `proved_trim_gap`)
                let ssi_dev = ssi.deviations.get(idx).copied().unwrap_or(0.0);
                if !(ssi_dev <= zone) {
                    return Ok(None);
                }
                let dev = ssi_dev.max(g1).max(g2);
                pieces.push(RunoutPiece {
                    v_start: vs,
                    v_end: ve,
                    c3d: curve,
                    ivl: final_ivl,
                    uv_flank: uv1,
                    uv_cyl: uv2,
                    dev,
                });
            }
            if pieces.is_empty() {
                return Ok(None);
            }
            pieces.sort_by(|a, b| a.v_start.total_cmp(&b.v_start));

            // Verify chain starts at `join.p_cyl` and connects continuously across seam splits.
            let Some(first_p) = pieces.first() else {
                return Ok(None);
            };
            if first_p
                .c3d
                .evaluate_point(k, first_p.ivl.min())?
                .distance(join.p_cyl)
                > 4.0 * zone
            {
                return Ok(None);
            }
            let mut rf_outer_verts = Vec::with_capacity(pieces.len() + 1);
            rf_outer_verts.push(join.v_cyl);
            for pi in 0..pieces.len().saturating_sub(1) {
                let (Some(a), Some(b)) = (pieces.get(pi), pieces.get(pi + 1)) else {
                    return Ok(None);
                };
                let pa = a.c3d.evaluate_point(k, a.ivl.max())?;
                let pb = b.c3d.evaluate_point(k, b.ivl.min())?;
                if pa.distance(pb) > 4.0 * zone {
                    return Ok(None);
                }
                let mid = Point3::new(
                    0.5 * (pa.x + pb.x),
                    0.5 * (pa.y + pb.y),
                    0.5 * (pa.z + pb.z),
                );
                let Some(vid) = builder.vertex(VKey::RunoutFlankSeam(is_hi, pi + 1), mid) else {
                    return Ok(None);
                };
                rf_outer_verts.push(vid);
            }
            let Some(last_p) = pieces.last() else {
                return Ok(None);
            };
            let v_cyl_end = last_p.v_end;
            let u_cyl_end = last_p.uv_flank.evaluate_point(k, last_p.ivl.max())?.x;
            let p_rf_cyl_end = last_p.c3d.evaluate_point(k, last_p.ivl.max())?;
            let vid_rf_cyl_end = if clips_top_cap {
                if (shaft.z_of(p_rf_cyl_end) - shaft.z_hi).abs() > 4.0 * zone {
                    return Ok(None);
                }
                let Some(u_cap_end) = shaft.u_of_point(k, p_rf_cyl_end)? else {
                    return Ok(None);
                };
                if (u_cap_end - shaft.u_min).abs() <= seam_guard
                    || (shaft.u_max - u_cap_end).abs() <= seam_guard
                {
                    return Ok(None);
                }
                let Some(vid) = builder.vertex(VKey::RunoutCapCyl(is_hi), p_rf_cyl_end) else {
                    return Ok(None);
                };
                vid
            } else {
                // Meets `run_root`'s exit vertex (`vid_rf_root_end`).
                if p_rf_cyl_end.distance(p_rf_root_end) > 4.0 * zone {
                    return Ok(None);
                }
                vid_rf_root_end
            };
            rf_outer_verts.push(vid_rf_cyl_end);

            let rf_outer_flank_fwd = u_root < rflank.u_at_r;
            let rf_outer_cyl_fwd =
                opposite_fwd(rf_cut_out_same, rf_outer_flank_fwd, shaft.cyl_outward_same);
            let mut rf_outer_edges: Vec<(usize, Curve)> = Vec::with_capacity(pieces.len());
            for (pi, piece) in pieces.into_iter().enumerate() {
                let (Some(&sv), Some(&ev)) = (rf_outer_verts.get(pi), rf_outer_verts.get(pi + 1))
                else {
                    return Ok(None);
                };
                let Some(eid) = builder.push_edge(
                    k,
                    sv,
                    ev,
                    piece.c3d,
                    piece.ivl,
                    piece.dev,
                    EdgeOrigin::New,
                )?
                else {
                    return Ok(None);
                };
                let Some(he) =
                    make_directed_half_edge(k, &builder, eid, rf_outer_cyl_fwd, piece.uv_cyl)?
                else {
                    return Ok(None);
                };
                cyl_half_edges.push(he);
                rf_outer_edges.push((eid, piece.uv_flank));
            }

            // Optional top-cap spiral across `run_flank_hi` when `clips_top_cap` (`m6-2-28`).
            let rf_cap_edge = if clips_top_cap {
                let (u_cap_lo, u_cap_hi) = if u_root < u_cyl_end {
                    (u_root, u_cyl_end)
                } else {
                    (u_cyl_end, u_root)
                };
                if !(u_cap_hi > u_cap_lo + 1e-9) {
                    return Ok(None);
                }
                let cap_sub = Extent2d::from_bounds(
                    u_cap_lo,
                    (v_cyl_end.min(v_end_root) - 0.5).max(runout.v_lo),
                    u_cap_hi,
                    (v_cyl_end.max(v_end_root) + 0.5).min(runout.v_hi),
                );
                let (va, vb, pa, pb) = if u_root < rflank.u_at_r {
                    (vid_rf_cyl_end, vid_rf_root_end, p_rf_cyl_end, p_rf_root_end)
                } else {
                    (vid_rf_root_end, vid_rf_cyl_end, p_rf_root_end, p_rf_cyl_end)
                };
                let Some((c3d, civl, uv_rf, uv_cap, dev)) = intersect_sweep_with_cap(
                    k,
                    rf_surf,
                    &cap_sub,
                    &shaft.top.surface,
                    &shaft.top.dom,
                    pa,
                    pb,
                    ssi_tol,
                    zone,
                )?
                else {
                    return Ok(None);
                };
                let Some(ceid) = builder.push_edge(k, va, vb, c3d, civl, dev, EdgeOrigin::New)?
                else {
                    return Ok(None);
                };
                let cap_fwd = opposite_fwd(rf_cut_out_same, true, shaft.top.outward_same);
                let Some(he) = make_directed_half_edge(k, &builder, ceid, cap_fwd, uv_cap)? else {
                    return Ok(None);
                };
                top_notch_edges.push(he);
                Some((ceid, uv_rf))
            } else {
                None
            };

            // Assemble `run_flank` CCW loop in `(u, v)`.
            let join_rf_fwd = if u_root < rflank.u_at_r {
                join.root_to_cyl
            } else {
                !join.root_to_cyl
            };
            let mut rf_loop: Vec<(usize, bool, Option<Curve>)> =
                Vec::with_capacity(2 + rf_outer_edges.len() + rf_root_side.len());
            if u_root < rflank.u_at_r {
                rf_loop.push((join.eid, join_rf_fwd, Some(join_uv)));
                for (oeid, ouv) in rf_outer_edges {
                    rf_loop.push((oeid, true, Some(ouv)));
                }
                if let Some((ceid, cuv)) = rf_cap_edge {
                    rf_loop.push((ceid, true, Some(cuv)));
                }
                for (_, reid, ascending, ruv) in rf_root_side.into_iter().rev() {
                    rf_loop.push((reid, !ascending, Some(ruv)));
                }
            } else {
                rf_loop.push((join.eid, join_rf_fwd, Some(join_uv)));
                for (_, reid, ascending, ruv) in rf_root_side {
                    rf_loop.push((reid, ascending, Some(ruv)));
                }
                if let Some((ceid, cuv)) = rf_cap_edge {
                    rf_loop.push((ceid, true, Some(cuv)));
                }
                for (oeid, ouv) in rf_outer_edges.into_iter().rev() {
                    rf_loop.push((oeid, false, Some(ouv)));
                }
            }
            builder.faces.push(CutFace {
                surface: rf_surf.copy(k)?,
                uv_domain: Extent2d::from_bounds(
                    u_kept_lo,
                    runout.v_lo,
                    u_kept_hi,
                    v_end_root.max(v_cyl_end),
                ),
                outward_same: rf_cut_out_same,
                loop_edges: rf_loop,
                origin: FaceOrigin::FromB(rflank.face, false),
            });
        }
    }

    // ---- Step D: Bottom & top cap planes (`f_bot`, `f_top`) -----------------------------
    for (is_top_cap, notch_edges) in [(false, bot_notch_edges), (true, top_notch_edges)] {
        k.check_cancelled(OP)?;
        let (cap, v_cap_cyl, z_cap) = if is_top_cap {
            (&shaft.top, shaft.v_max, shaft.z_hi)
        } else {
            (&shaft.bot, shaft.v_min, shaft.z_lo)
        };
        let (f_cap, e_cap, cap_surf, cap_dom, cap_out_same, cap_edge_fwd) = (
            cap.face,
            cap.edge,
            &cap.surface,
            &cap.dom,
            cap.outward_same,
            cap.edge_fwd,
        );
        let orig_e = brep1.edge(e_cap)?;
        let Some(orig_crv) = orig_e.curve.as_ref() else {
            return Ok(None);
        };
        let orig_ivl = orig_e.interval;

        if notch_edges.is_empty() {
            // Untouched cap plane: keep full circle & cap face verbatim!
            let p_seam = orig_crv.evaluate_point(k, orig_ivl.min())?;
            let Some(v_seam) = builder.vertex(VKey::ShaftCapSeam(is_top_cap), p_seam) else {
                return Ok(None);
            };
            let copy_c = orig_crv.copy(k)?;
            let (uv_cap, cap_gap) = if let Some(orig_uv) = single_loop_edgeuses(brep1, f_cap)?
                .and_then(|v| v.into_iter().next())
                .and_then(|(_, _, u)| u)
            {
                // (the operand's own trim of its own edge)
                (orig_uv, 0.0)
            } else {
                let Some(u) = drop_single_uv(k, cap_surf, cap_dom, &copy_c, orig_ivl, ssi_tol)?
                else {
                    return Ok(None);
                };
                let Some(gap) = proved_trim_gap(k, cap_surf, &u, &copy_c, orig_ivl, zone)? else {
                    return Ok(None);
                };
                (u, gap)
            };
            let Some((uv_cyl, cyl_gap)) =
                shaft_circle_cyl_uv(k, &shaft, &copy_c, orig_ivl, v_cap_cyl, ssi_tol, zone)?
            else {
                return Ok(None);
            };
            let Some(ceid) = builder.push_edge(
                k,
                v_seam,
                v_seam,
                copy_c,
                orig_ivl,
                orig_e.tolerance.max(cap_gap).max(cyl_gap),
                EdgeOrigin::FromA(e_cap, false),
            )?
            else {
                return Ok(None);
            };
            builder.faces.push(CutFace {
                surface: cap_surf.copy(k)?,
                uv_domain: *cap_dom,
                outward_same: cap_out_same,
                loop_edges: vec![(ceid, cap_edge_fwd, Some(uv_cap))],
                origin: FaceOrigin::FromA(f_cap, false),
            });
            let cyl_fwd = opposite_fwd(cap_out_same, cap_edge_fwd, shaft.cyl_outward_same);
            let Some(he) = make_directed_half_edge(k, &builder, ceid, cyl_fwd, uv_cyl)? else {
                return Ok(None);
            };
            cyl_half_edges.push(he);
            continue;
        }

        // Order the directed notch edges head-to-tail into a single open chain `v_start -> ... -> v_end`.
        let mut by_start: BTreeMap<usize, usize> = BTreeMap::new();
        let mut has_in: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, he) in notch_edges.iter().enumerate() {
            if by_start.insert(he.v_start, i).is_some() {
                return Ok(None);
            }
            *has_in.entry(he.v_end).or_default() += 1;
        }
        let mut chain_start_idx = None;
        for (i, he) in notch_edges.iter().enumerate() {
            if !has_in.contains_key(&he.v_start) {
                if chain_start_idx.is_some() {
                    return Ok(None);
                }
                chain_start_idx = Some(i);
            }
        }
        let Some(mut cur_idx) = chain_start_idx else {
            return Ok(None);
        };
        let mut ordered_notch: Vec<usize> = Vec::with_capacity(notch_edges.len());
        loop {
            ordered_notch.push(cur_idx);
            let Some(cur) = notch_edges.get(cur_idx) else {
                return Ok(None);
            };
            if let Some(&next_idx) = by_start.get(&cur.v_end) {
                if ordered_notch.len() >= notch_edges.len() {
                    return Ok(None);
                }
                cur_idx = next_idx;
            } else {
                break;
            }
        }
        if ordered_notch.len() != notch_edges.len() {
            return Ok(None);
        }

        let (Some(&first_ni), Some(&last_ni)) = (ordered_notch.first(), ordered_notch.last())
        else {
            return Ok(None);
        };
        let (Some(first_he), Some(last_he)) = (notch_edges.get(first_ni), notch_edges.get(last_ni))
        else {
            return Ok(None);
        };
        let v_chain_start = first_he.v_start;
        let v_chain_end = last_he.v_end;
        let (Some(p_start), Some(p_end)) = (
            builder.vertex_point(v_chain_start),
            builder.vertex_point(v_chain_end),
        ) else {
            return Ok(None);
        };
        if (shaft.r_of(p_start) - shaft.radius).abs() > 4.0 * zone
            || (shaft.r_of(p_end) - shaft.radius).abs() > 4.0 * zone
        {
            return Ok(None);
        }

        // The kept arc(s) of `e_cap` close the cap loop from `v_chain_end` back to `v_chain_start`,
        // traversing `e_cap` in its original direction `cap_edge_fwd`.
        let center = shaft.c_origin + shaft.c_axis * z_cap;
        let (Some(t_end), Some(t_start)) = (
            circle_parameter_of(k, orig_crv, orig_ivl, center, shaft.c_axis, p_end)?,
            circle_parameter_of(k, orig_crv, orig_ivl, center, shaft.c_axis, p_start)?,
        ) else {
            return Ok(None);
        };

        // Determine if the kept arc wraps across the seam (`orig_ivl.min() / orig_ivl.max()`).
        let (t_min, t_max) = (orig_ivl.min(), orig_ivl.max());
        let arc_specs: Vec<(f64, f64, usize, usize)> = if cap_edge_fwd {
            // Traversing forward (increasing `t`) from `t_end` to `t_start`.
            if t_end < t_start - 1e-9 {
                vec![(t_end, t_start, v_chain_end, v_chain_start)]
            } else if t_end > t_start + 1e-9 {
                let p_seam = orig_crv.evaluate_point(k, t_min)?;
                let Some(v_seam) = builder.vertex(VKey::ShaftCapSeam(is_top_cap), p_seam) else {
                    return Ok(None);
                };
                vec![
                    (t_end, t_max, v_chain_end, v_seam),
                    (t_min, t_start, v_seam, v_chain_start),
                ]
            } else {
                return Ok(None);
            }
        } else {
            // Traversing backward (decreasing `t`) from `t_end` to `t_start`.
            if t_start < t_end - 1e-9 {
                vec![(t_start, t_end, v_chain_start, v_chain_end)]
            } else if t_start > t_end + 1e-9 {
                let p_seam = orig_crv.evaluate_point(k, t_min)?;
                let Some(v_seam) = builder.vertex(VKey::ShaftCapSeam(is_top_cap), p_seam) else {
                    return Ok(None);
                };
                vec![
                    (t_min, t_end, v_seam, v_chain_end),
                    (t_start, t_max, v_chain_start, v_seam),
                ]
            } else {
                return Ok(None);
            }
        };

        let is_split = arc_specs.len() > 1;
        let mut cap_loop: Vec<(usize, bool, Option<Curve>)> =
            Vec::with_capacity(ordered_notch.len() + arc_specs.len());
        for &ni in &ordered_notch {
            let Some(he) = notch_edges.get(ni) else {
                return Ok(None);
            };
            cap_loop.push((he.eid, he.fwd, Some(he.uv.copy(k)?)));
        }
        let cyl_fwd = opposite_fwd(cap_out_same, cap_edge_fwd, shaft.cyl_outward_same);
        for (ta, tb, sv, ev) in arc_specs {
            let Some((arc_c, arc_ivl, _)) = trim_curve_pair(k, orig_crv, None, ta, tb)? else {
                return Ok(None);
            };
            let Some(uv_cap) = drop_single_uv(k, cap_surf, cap_dom, &arc_c, arc_ivl, ssi_tol)?
            else {
                return Ok(None);
            };
            let Some(cap_gap) = proved_trim_gap(k, cap_surf, &uv_cap, &arc_c, arc_ivl, zone)?
            else {
                return Ok(None);
            };
            let Some((uv_cyl, cyl_gap)) =
                shaft_circle_cyl_uv(k, &shaft, &arc_c, arc_ivl, v_cap_cyl, ssi_tol, zone)?
            else {
                return Ok(None);
            };
            let Some(aeid) = builder.push_edge(
                k,
                sv,
                ev,
                arc_c,
                arc_ivl,
                orig_e.tolerance.max(cap_gap).max(cyl_gap),
                EdgeOrigin::FromA(e_cap, is_split),
            )?
            else {
                return Ok(None);
            };
            cap_loop.push((aeid, cap_edge_fwd, Some(uv_cap)));
            let Some(he) = make_directed_half_edge(k, &builder, aeid, cyl_fwd, uv_cyl)? else {
                return Ok(None);
            };
            cyl_half_edges.push(he);
        }

        builder.faces.push(CutFace {
            surface: cap_surf.copy(k)?,
            uv_domain: *cap_dom,
            outward_same: cap_out_same,
            loop_edges: cap_loop,
            origin: FaceOrigin::FromA(f_cap, false),
        });
    }

    // ---- Step E: Shaft cylinder crest faces via 2D UV cycle extraction ------------------
    let u_scale = u_per / (TAU * shaft.radius);
    let v_scale = (shaft.v_max - shaft.v_min) / (shaft.z_hi - shaft.z_lo);
    let seam_uv_tol = (50.0 * zone * u_scale).min(0.01 * u_per);
    let uv_join_tol = 10.0 * zone * u_scale.max(v_scale);
    let is_left_seam = |u: f64| (u - shaft.u_min).abs() <= seam_uv_tol;
    let is_right_seam = |u: f64| (u - shaft.u_max).abs() <= seam_uv_tol;

    // Collect arrivals and departures on the right seam (`u = u_max`) and verify left seam matches.
    let mut right_arrivals: Vec<(f64, usize)> = Vec::new();
    let mut right_departures: Vec<(f64, usize)> = Vec::new();
    let mut left_arrivals: Vec<(f64, usize)> = Vec::new();
    let mut left_departures: Vec<(f64, usize)> = Vec::new();

    for he in &cyl_half_edges {
        if is_right_seam(he.uv_end.x) {
            right_arrivals.push((he.uv_end.y, he.v_end));
        }
        if is_right_seam(he.uv_start.x) {
            right_departures.push((he.uv_start.y, he.v_start));
        }
        if is_left_seam(he.uv_end.x) {
            left_arrivals.push((he.uv_end.y, he.v_end));
        }
        if is_left_seam(he.uv_start.x) {
            left_departures.push((he.uv_start.y, he.v_start));
        }
    }
    if right_arrivals.len() != right_departures.len()
        || left_arrivals.len() != right_departures.len()
        || left_departures.len() != right_arrivals.len()
    {
        return Ok(None);
    }
    right_arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
    right_departures.sort_by(|a, b| a.0.total_cmp(&b.0));
    left_arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
    left_departures.sort_by(|a, b| a.0.total_cmp(&b.0));

    let seam_split = right_arrivals.len() > 1;
    let orig_seam_tol = brep1.edge(shaft.e_seam)?.tolerance;
    for i in 0..right_arrivals.len() {
        k.check_cancelled(OP)?;
        let (Some(&(va, vid_a)), Some(&(vb, vid_b)), Some(&(lva, lvid_a)), Some(&(lvb, lvid_b))) = (
            right_arrivals.get(i),
            right_departures.get(i),
            left_departures.get(i),
            left_arrivals.get(i),
        ) else {
            return Ok(None);
        };
        if vid_a != lvid_a
            || vid_b != lvid_b
            || !(vb > va + 2.0 * zone * v_scale)
            || (va - lva).abs() > 4.0 * zone * v_scale
            || (vb - lvb).abs() > 4.0 * zone * v_scale
        {
            return Ok(None);
        }
        if right_arrivals
            .get(i + 1)
            .is_some_and(|&(next_va, _)| !(next_va > vb + 2.0 * zone * v_scale))
        {
            return Ok(None);
        }
        let (Some(pa), Some(pb)) = (builder.vertex_point(vid_a), builder.vertex_point(vid_b))
        else {
            return Ok(None);
        };
        let za = shaft.z_of(pa);
        let zb = shaft.z_of(pb);
        let seam_line = Curve::from(Line::create_line_segment(3, pa, pb, None)?);
        let actual_ivl = seam_line.natural_interval();
        let uv_right = uv_line(
            Point2::new(shaft.u_max, shaft.v_of_z(za)),
            Point2::new(shaft.u_max, shaft.v_of_z(zb)),
            actual_ivl,
        )?;
        let uv_left = uv_line(
            Point2::new(shaft.u_min, shaft.v_of_z(za)),
            Point2::new(shaft.u_min, shaft.v_of_z(zb)),
            actual_ivl,
        )?;
        let (Some(gr), Some(gl)) = (
            proved_trim_gap(
                k,
                &shaft.cyl_surface,
                &uv_right,
                &seam_line,
                actual_ivl,
                zone,
            )?,
            proved_trim_gap(
                k,
                &shaft.cyl_surface,
                &uv_left,
                &seam_line,
                actual_ivl,
                zone,
            )?,
        ) else {
            return Ok(None);
        };
        let stol = orig_seam_tol.max(zone).max(gr).max(gl);
        if !stol.is_finite() || stol > zone {
            return Ok(None);
        }
        let Some(seid) = builder.push_edge(
            k,
            vid_a,
            vid_b,
            seam_line,
            actual_ivl,
            stol,
            EdgeOrigin::FromA(shaft.e_seam, seam_split),
        )?
        else {
            return Ok(None);
        };
        let Some(he_right) = make_directed_half_edge(k, &builder, seid, true, uv_right)? else {
            return Ok(None);
        };
        let Some(he_left) = make_directed_half_edge(k, &builder, seid, false, uv_left)? else {
            return Ok(None);
        };
        cyl_half_edges.push(he_right);
        cyl_half_edges.push(he_left);
    }

    // Match each directed half-edge to its unique successor by `(vertex_id, seam_side)` in 2D UV.
    let uv_node = |vid: usize, uv: Point2| -> UvNode {
        if is_left_seam(uv.x) {
            UvNode::LeftSeam(vid)
        } else if is_right_seam(uv.x) {
            UvNode::RightSeam(vid)
        } else {
            UvNode::Interior(vid)
        }
    };
    let mut start_lookup: BTreeMap<UvNode, usize> = BTreeMap::new();
    for (idx, he) in cyl_half_edges.iter().enumerate() {
        let key = uv_node(he.v_start, he.uv_start);
        if start_lookup.insert(key, idx).is_some() {
            return Ok(None);
        }
    }
    let mut next_he = vec![usize::MAX; cyl_half_edges.len()];
    for (idx, he) in cyl_half_edges.iter().enumerate() {
        let key = uv_node(he.v_end, he.uv_end);
        let Some(&succ) = start_lookup.get(&key) else {
            return Ok(None);
        };
        let Some(succ_he) = cyl_half_edges.get(succ) else {
            return Ok(None);
        };
        if he.uv_end.distance(succ_he.uv_start) > uv_join_tol {
            return Ok(None);
        }
        if let Some(slot) = next_he.get_mut(idx) {
            *slot = succ;
        }
    }

    // Extract disjoint closed cycles; each cycle is one kept crest cylinder face.
    let mut visited = vec![false; cyl_half_edges.len()];
    let mut cyl_cycles: Vec<Vec<usize>> = Vec::new();
    for start in 0..cyl_half_edges.len() {
        if visited.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut cycle = Vec::new();
        let mut cur = start;
        loop {
            if visited.get(cur).copied().unwrap_or(true) {
                return Ok(None);
            }
            if let Some(v) = visited.get_mut(cur) {
                *v = true;
            }
            cycle.push(cur);
            let Some(&nxt) = next_he.get(cur) else {
                return Ok(None);
            };
            cur = nxt;
            if cur == start {
                break;
            }
            if cycle.len() > cyl_half_edges.len() {
                return Ok(None);
            }
        }
        cyl_cycles.push(cycle);
    }
    if cyl_cycles.is_empty() {
        return Ok(None);
    }
    let cyl_split = cyl_cycles.len() > 1;
    for cycle in cyl_cycles {
        let mut loop_edges = Vec::with_capacity(cycle.len());
        let mut u_lo = f64::INFINITY;
        let mut u_hi = f64::NEG_INFINITY;
        let mut v_lo = f64::INFINITY;
        let mut v_hi = f64::NEG_INFINITY;
        for he_idx in cycle {
            let Some(he) = cyl_half_edges.get(he_idx) else {
                return Ok(None);
            };
            let Some(e) = builder.edges.get(he.eid) else {
                return Ok(None);
            };
            // The crest must include extrema between the trim endpoints,
            // including where the runout changes slope.
            let Some(bounds) = he.uv.certified_bounding_box(k, &e.interval)? else {
                return Ok(None);
            };
            u_lo = u_lo.min(bounds.min().x);
            u_hi = u_hi.max(bounds.max().x);
            v_lo = v_lo.min(bounds.min().y);
            v_hi = v_hi.max(bounds.max().y);
            loop_edges.push((he.eid, he.fwd, Some(he.uv.copy(k)?)));
        }
        let f_dom = Extent2d::from_bounds(
            u_lo.max(shaft.u_min),
            v_lo.max(shaft.v_min),
            u_hi.min(shaft.u_max),
            v_hi.min(shaft.v_max),
        );
        builder.faces.push(CutFace {
            surface: shaft.cyl_surface.copy(k)?,
            uv_domain: f_dom,
            outward_same: shaft.cyl_outward_same,
            loop_edges,
            origin: FaceOrigin::FromA(shaft.f_cyl, cyl_split),
        });
    }

    // ---- Step F: Topological verification, BrepData assembly & attribute transfer -------
    // A vertex kept from an operand keeps at least its own tolerance there.
    let mut kept_vertex_tolerances = Vec::new();
    for (&key, &id) in &builder.v_map {
        let tolerance = match key {
            VKey::Tool(v) => brep2.vertex(v)?.tolerance,
            VKey::ShaftCapSeam(is_top) => {
                let cap_edge = if is_top {
                    shaft.top.edge
                } else {
                    shaft.bot.edge
                };
                let (Some(v), _) = crate::topology::edge::start_end_vertices(brep1, cap_edge)?
                else {
                    return Ok(None);
                };
                brep1.vertex(v)?.tolerance
            }
            _ => continue,
        };
        kept_vertex_tolerances.push((id, tolerance));
    }
    for (id, tolerance) in kept_vertex_tolerances {
        builder.raise_vertex_tolerance(id, tolerance);
    }
    let edge_ivls: Vec<Extent1d> = builder.edges.iter().map(|e| e.interval).collect();
    let n_faces = builder.faces.len();
    let n_edges = builder.edges.len();
    let mut edge_uses: Vec<Vec<(usize, bool, bool)>> = vec![Vec::new(); n_edges];
    let mut eu_total = 0_usize;

    for f in &builder.faces {
        k.check_cancelled(OP)?;
        if f.loop_edges.is_empty() {
            return Ok(None);
        }
        // Check closed vertex loop and positive CCW UV area.
        for i in 0..f.loop_edges.len() {
            let (Some(&(ea, fa, _)), Some(&(eb, fb, _))) = (
                f.loop_edges.get(i),
                f.loop_edges.get((i + 1) % f.loop_edges.len()),
            ) else {
                return Ok(None);
            };
            let (Some(ra), Some(rb)) = (builder.edges.get(ea), builder.edges.get(eb)) else {
                return Ok(None);
            };
            let end_a = if fa { ra.end_v } else { ra.start_v };
            let start_b = if fb { rb.start_v } else { rb.end_v };
            if end_a != start_b {
                return Ok(None);
            }
        }
        let area = sampled_uv_loop_area(k, &f.loop_edges, &edge_ivls)?;
        if !(area > 0.0) {
            return Ok(None);
        }
        for &(eid, fwd, _) in &f.loop_edges {
            let Some(slot) = edge_uses.get_mut(eid) else {
                return Ok(None);
            };
            slot.push((eu_total, f.outward_same, fwd));
            eu_total += 1;
        }
    }

    // Precompute radial next links for every edgeuse (exact 2-use manifold cycle).
    let mut next_eu_arr = vec![0_i64; eu_total];
    let mut mate_next_arr = vec![0_i64; eu_total];
    let mut prim_eu_arr = vec![NO_OBJECT as i64; n_edges];
    for (eid, uses) in edge_uses.iter().enumerate() {
        let &[(eu0, out0, fwd0), (eu1, out1, fwd1)] = uses.as_slice() else {
            return Ok(None);
        };
        if (out0 == fwd0) == (out1 == fwd1) {
            return Ok(None);
        }
        let i0 = eu0 as i64;
        let i1 = eu1 as i64;
        let outer0 = if out0 { i0 } else { -i0 - 1 };
        let inner1 = if out1 { -i1 - 1 } else { i1 };
        if out0 {
            *next_eu_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = -i0 - 1;
            *mate_next_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = inner1;
        } else {
            *mate_next_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = i0;
            *next_eu_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = inner1;
        }
        if out1 {
            *mate_next_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = i1;
            *next_eu_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = outer0;
        } else {
            *next_eu_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = -i1 - 1;
            *mate_next_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = outer0;
        }
        *prim_eu_arr.get_mut(eid).ok_or_else(|| bad("eid"))? = outer0;
    }

    let mut d = BrepData::new(UNSURE, DataSourceType::Usd);
    d.set_healer_version(HEALER_VERSION);
    d.zone_tol_3d = zone;
    d.approx_tol_3d = approx_tol_3d(k, SmallTopoType::default());
    d.start_region = 0;
    d.num_regions = 2;
    d.color = Vec3::new(0.0, 0.0, 0.0);
    d.is_geom_borrowed = false;
    let mut next_key = 0_u64;
    let mut key = || {
        next_key += 1;
        ObjectKey(next_key)
    };

    d.regions.push(RegionData {
        start_shell: 0,
        num_shells: 1,
        is_void: 1,
        topology: undefined_topo(),
    });
    d.regions.push(RegionData {
        start_shell: 1,
        num_shells: 1,
        is_void: 0,
        topology: undefined_topo(),
    });
    d.shells.push(ShellData {
        shell_type: 0,
        faceuse_start: 0,
        num_faceuses: n_faces as u64,
        topology: undefined_topo(),
        ..ShellData::default()
    });
    d.shells.push(ShellData {
        shell_type: 0,
        faceuse_start: n_faces as u64,
        num_faceuses: n_faces as u64,
        topology: undefined_topo(),
        ..ShellData::default()
    });
    for (fi, f) in builder.faces.iter().enumerate() {
        d.faceuses.push(FaceuseData {
            face: fi as u64,
            orientation: i32::from(f.outward_same),
            topology: undefined_topo(),
        });
    }
    for (fi, f) in builder.faces.iter().enumerate() {
        d.faceuses.push(FaceuseData {
            face: fi as u64,
            orientation: i32::from(!f.outward_same),
            topology: undefined_topo(),
        });
    }

    for &(pt, vtol) in &builder.vertices {
        d.vertices.push(VertexData {
            zone_tol_3d: vtol.max(zone),
            point: Vec3::new(pt.x, pt.y, pt.z),
            topology: undefined_topo(),
        });
    }

    let mut edge_origins: Vec<EdgeOrigin> = Vec::with_capacity(n_edges);
    for (eid, er) in builder.edges.into_iter().enumerate() {
        edge_origins.push(er.origin);
        let curve_idx = d.curves_3d.len() as u64;
        d.curves_3d.push(Keyed {
            key: key(),
            object: er.curve,
        });
        d.edges.push(EdgeData {
            zone_tol_3d: er.tolerance.max(zone),
            interval: er.interval,
            curve: curve_idx,
            start_vertex: er.start_v as u64,
            end_vertex: er.end_v as u64,
            prim_eu: *prim_eu_arr.get(eid).ok_or_else(|| bad("eid"))?,
            topology: undefined_topo(),
        });
    }

    let mut face_origins: Vec<FaceOrigin> = Vec::with_capacity(n_faces);
    let mut eu_idx = 0_usize;
    for f in builder.faces {
        face_origins.push(f.origin);
        let surf_idx = d.surfaces.len() as u64;
        d.surfaces.push(Keyed {
            key: key(),
            object: f.surface,
        });
        let loop_idx = d.loops.len() as u64;
        d.faces.push(FaceData {
            zone_tol_3d: zone,
            surface: surf_idx,
            start_loop: loop_idx,
            num_loops: 1,
            uv_domain: f.uv_domain,
            rectangular_trim: UNSURE,
            topology: undefined_topo(),
        });
        d.loops.push(LoopData {
            loop_type: 0,
            start_eu: eu_idx as u64,
            num_eu: f.loop_edges.len() as u64,
            topology: undefined_topo(),
            ..LoopData::default()
        });
        for (eid, fwd, uv_curve) in f.loop_edges {
            let uv_idx = if let Some(uv) = uv_curve {
                let idx = d.uv_curves.len() as u64;
                d.uv_curves.push(Keyed {
                    key: key(),
                    object: uv,
                });
                idx
            } else {
                NO_OBJECT
            };
            d.edgeuses.push(EuData {
                eu_type: 0,
                edge: eid as u64,
                loop_: loop_idx,
                orientation: i32::from(fwd),
                downward_lu: false,
                uv_curve: uv_idx,
                next_eu: *next_eu_arr.get(eu_idx).ok_or_else(|| bad("eu_idx"))?,
                mate_next_eu: *mate_next_arr.get(eu_idx).ok_or_else(|| bad("eu_idx"))?,
                topology: undefined_topo(),
                ..EuData::default()
            });
            eu_idx += 1;
        }
    }

    let mut brep = Brep::new_with_infinite_region()?;
    let mut store = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let env_next_key = (d.uv_curves.len() + d.curves_3d.len() + d.surfaces.len()) as u64 + 1;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut store,
        key_of: &notify_ref,
        records: &mut records,
        next_key: env_next_key,
    };
    let options = MakeTopologyOptions {
        make_uv_trim_curves: false,
        add_analytics: false,
        force_same_tol: true,
        check_uv_trim_curves: false,
        always_heal: false,
        healer_enabled: false,
    };
    make_topology_from_data(k, &mut brep, &mut d, &mut env, options)?;
    brep.refresh_cached_topology();

    if brep.edge_list().len() != edge_origins.len()
        || brep.face_list().len() != face_origins.len()
        || !crate::topology::brep::p2::is_manifold_solid(&brep)?
    {
        return Ok(None);
    }

    // Collect newly generated intersection edges for `boolean_with_curves`.
    let new_edges: Vec<EdgeId> = brep
        .edge_list()
        .iter()
        .copied()
        .zip(&edge_origins)
        .filter_map(|(eid, origin)| matches!(origin, EdgeOrigin::New).then_some(eid))
        .collect();

    Ok(Some(BuiltCut {
        brep,
        new_edges,
        face_origins,
        edge_origins,
    }))
}

/// Transfers face and edge attributes from `brep1` and `brep2` onto the newly built `result`
/// using `AttributeStore::copy` / `AttributeStore::split`.
fn propagate_attributes(
    brep1: &mut Brep,
    brep2: &mut Brep,
    result: &mut Brep,
    face_origins: &[FaceOrigin],
    edge_origins: &[EdgeOrigin],
) -> Result<()> {
    let store_a = brep1.take_attributes();
    let store_b = brep2.take_attributes();
    if store_a.attributed_objects().is_empty() && store_b.attributed_objects().is_empty() {
        return Ok(());
    }
    let mut next_tmp = u64::MAX;
    let mut map_a: BTreeMap<ObjectKey, ObjectKey> = BTreeMap::new();
    let mut map_b: BTreeMap<ObjectKey, ObjectKey> = BTreeMap::new();
    for obj in store_a.attributed_objects() {
        next_tmp -= 1;
        map_a.insert(obj, ObjectKey(next_tmp));
    }
    for obj in store_b.attributed_objects() {
        next_tmp -= 1;
        map_b.insert(obj, ObjectKey(next_tmp));
    }
    let mut merged = AttributeStore::default();
    merged.absorb(store_a, &|obj| {
        map_a
            .get(&obj)
            .copied()
            .ok_or_else(|| bad("unmapped operand A attribute key"))
    })?;
    merged.absorb(store_b, &|obj| {
        map_b
            .get(&obj)
            .copied()
            .ok_or_else(|| bad("unmapped operand B attribute key"))
    })?;

    // Each piece of a source cut into several gets one split notification from the source
    // itself, as the general merge splits a face again and again, each time into itself and
    // a new piece (`SplitInBrep`, `geom::a_object`): the source is the split object, its
    // remainder the first child and the piece the second. So every piece carries what the
    // attribute's split rule gives it, whatever its copy rule does. A piece that was not cut
    // is a copy.
    let copy_or_split = |store: &mut AttributeStore,
                         src: ObjectKey,
                         dst: ObjectKey,
                         is_split: bool|
     -> Result<()> {
        for h in store.attributes(src) {
            if is_split {
                store.split(h, src, src, dst)?;
            } else {
                store.copy(h, src, dst)?;
            }
        }
        Ok(())
    };

    for (&fid, &origin) in result.face_list().iter().zip(face_origins) {
        let dst = notify_ref(EntityRef::Face(fid)).key;
        let (src_opt, is_split) = match origin {
            FaceOrigin::FromA(sf, split) => (
                map_a.get(&notify_ref(EntityRef::Face(sf)).key).copied(),
                split,
            ),
            FaceOrigin::FromB(sf, split) => (
                map_b.get(&notify_ref(EntityRef::Face(sf)).key).copied(),
                split,
            ),
        };
        if let Some(src) = src_opt {
            copy_or_split(&mut merged, src, dst, is_split)?;
        }
    }
    for (&eid, &origin) in result.edge_list().iter().zip(edge_origins) {
        let dst = notify_ref(EntityRef::Edge(eid)).key;
        let (src_opt, is_split) = match origin {
            EdgeOrigin::New => continue,
            EdgeOrigin::FromA(se, split) => (
                map_a.get(&notify_ref(EntityRef::Edge(se)).key).copied(),
                split,
            ),
            EdgeOrigin::FromB(se, split) => (
                map_b.get(&notify_ref(EntityRef::Edge(se)).key).copied(),
                split,
            ),
        };
        if let Some(src) = src_opt {
            copy_or_split(&mut merged, src, dst, is_split)?;
        }
    }

    for key in map_a.into_values().chain(map_b.into_values()) {
        let handles = merged.attributes(key);
        for h in handles {
            merged.remove_attribute(key, h, false)?;
        }
    }
    result.set_attributes(merged);
    Ok(())
}
