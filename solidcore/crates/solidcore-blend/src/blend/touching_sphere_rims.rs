//! (not upstream, tangency-labs/solidcraft#44267) Circular rims of a convex sphere cut by flat
//! planes that touch at a point (or whose fillet rings reach a neighbouring flat, or a rim opened
//! by an earlier round of another touching rim of the same sphere).
//!
//! When two flat cuts on a sphere just touch at one point, each rim's fillet is its own body of
//! revolution (a torus tangent to the sphere and that plane), and the rounded solid is the common
//! part of the body with each rounded sphere-and-plane solid — NOT a cylinder rolled between the
//! two planes (which share no edge and were never asked to be blended together).
//!
//! All geometry classification and meridional profile computation lives here; `solidcore-ops`
//! revolves each rim's profile, intersects it with the body, and verifies that no unrelated face
//! is modified.
//!
//! Deviations: not a port. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::evaluate_surface_normal;
use crate::query::face::p1::calculate_bounding_box;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::SurfaceKind;
use crate::topology::face::p2::{outer_faceuse, surface};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::touching_sphere_rims::plan";

/// Minimum `sin(angle)` between two distinct planes' normals (avoids parallel planes).
const MIN_PLANE_SIN: f64 = 1e-6;

/// One circular rim of a convex sphere cut by a flat plane, with the exact meridional profile
/// for revolving the sphere cut by that plane alone and rounded at `fillet_radius`.
#[derive(Debug, Clone, PartialEq)]
pub struct SphereRim {
    /// Center of the sphere.
    pub center: Point3,
    /// Radius of the sphere.
    pub sphere_radius: f64,
    /// Unit outward normal of the flat plane (material lies on `(p - center) · normal <= height`).
    pub normal: Vec3,
    /// Signed height of the plane from `center` along `normal`.
    pub height: f64,
    /// Requested round radius on this rim.
    pub fillet_radius: f64,
    /// Unit vector orthogonal to `normal` where the revolve's seam is placed (maximally far from
    /// all touch points and neighbouring planes).
    pub seam_u: Vec3,
    /// `normal.cross(seam_u)` — arc axis for the meridional profile in `(seam_u, normal)`.
    pub arc_axis: Vec3,
    /// Radius of the fillet contact circle on the plane: `sqrt((R - r)^2 - (h - r)^2)`.
    pub plane_contact_radius: f64,
    /// Polar angle (radians in `(0, pi)`) from `normal` to the sphere contact circle.
    pub contact_angle: f64,
    /// Plane center `center + height * normal`.
    pub plane_center: Point3,
    /// Plane contact point in the `seam_u` half-plane.
    pub plane_contact: Point3,
    /// Fillet arc center in the `seam_u` half-plane.
    pub arc_center: Point3,
    /// Sphere contact point in the `seam_u` half-plane.
    pub sphere_contact: Point3,
    /// Opposite pole of the sphere along `-normal`.
    pub south_pole: Point3,
}

/// Plan returned by [`plan`].
#[derive(Debug, Clone, PartialEq)]
pub struct SphereRimPlan {
    /// The rims to round, in deterministic order.
    pub rims: Vec<SphereRim>,
    /// Faces of `b` that must remain untouched (neither modified nor dropped) by the rim cuts.
    pub protected_faces: Vec<FaceId>,
    /// Whether any picked rim actually touches another flat's rim (or was opened by an earlier
    /// round on a touching rim), rather than only coming close enough for its round rail to
    /// reach a separate flat. When `false`, the caller steps aside on refusal so the standard
    /// fillet path handles unrelated features such as a hole in the flat.
    pub rims_touch: bool,
}

/// Convex sphere extracted from a face: material lies inside `|p - center| <= radius`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConvexSphere {
    pub center: Point3,
    pub radius: f64,
}

/// Outward plane extracted from a face: material lies on `(p - center) · normal <= height`.
#[derive(Debug, Clone, Copy)]
struct PlaneData {
    normal: Vec3,
    height: f64,
}

/// Extracts a convex sphere (outward normal pointing away from `center`) from `face`.
pub(crate) fn convex_sphere(k: &Kernel, b: &Brep, face: FaceId) -> Result<Option<ConvexSphere>> {
    let Some(s) = surface(b, face)? else {
        return Ok(None);
    };
    let Some(Implicit::Sphere {
        centre: center,
        radius,
    }) = AnalyticSupport::of(s).map(|a| a.implicit())
    else {
        return Ok(None);
    };
    let tol = b.tolerance();
    if !(radius.is_finite() && radius > tol * 10.0) {
        return Ok(None);
    }
    let Some(used) = outer_faceuse(b, face)? else {
        return Ok(None);
    };
    let out = if b.faceuse(used)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let uv = s.natural_uv_domain_with_nurb(k)?.evaluate(0.5, 0.5);
    let p = s.evaluate_point(k, uv)?;
    let n = evaluate_surface_normal(k, Some(s), uv)? * out;
    let dot = n.dot(p - center);
    if !dot.is_finite() || dot <= 0.0 {
        return Ok(None);
    }
    Ok(Some(ConvexSphere { center, radius }))
}

/// Whether two convex spheres represent the same geometric sphere within `tol`.
pub(crate) fn same_sphere(a: ConvexSphere, b: ConvexSphere, tol: f64) -> bool {
    (a.center - b.center).length() <= tol && (a.radius - b.radius).abs() <= tol
}

/// Extracts outward plane `(normal, height)` relative to `sphere.center`, if `face` is planar.
fn plane_data(k: &Kernel, b: &Brep, face: FaceId, center: Point3) -> Result<Option<PlaneData>> {
    let Some(s) = surface(b, face)? else {
        return Ok(None);
    };
    if crate::blend::fillet_overflow::plane_of(k, s)?.is_none() {
        return Ok(None);
    }
    let (origin, normal) = outward_plane(k, b, face)?;
    let Ok(normal) = normal.unitize() else {
        return Ok(None);
    };
    let height = normal.dot(origin - center);
    if !height.is_finite() {
        return Ok(None);
    }
    Ok(Some(PlaneData { normal, height }))
}

/// Whether two outward planes coincide within `tol` everywhere on the closed ball of radius
/// `sphere_radius`: by the triangle inequality, any point `p` with `|p - O| <= R` has plane
/// separation bounded by `|h_a - h_b| + R * |n_a - n_b|`.
fn same_plane(a: PlaneData, b: PlaneData, sphere_radius: f64, tol: f64) -> bool {
    if a.normal.dot(b.normal) <= 0.0 {
        return false;
    }
    let sep = (a.height - b.height).abs() + sphere_radius * (a.normal - b.normal).length();
    sep.is_finite() && sep <= tol
}

/// Whether `point` lies inside `sphere` and every plane half-space in `planes` within `tol`.
fn point_within_bounds(
    point: Point3,
    sphere: ConvexSphere,
    planes: &[PlaneData],
    tol: f64,
) -> bool {
    let d = point - sphere.center;
    if !d.length().is_finite() || d.length() > sphere.radius + tol {
        return false;
    }
    for pl in planes {
        if d.dot(pl.normal) > pl.height + tol {
            return false;
        }
    }
    true
}

/// Certified full-surface containment of a torus inside `sphere` and every plane half-space in
/// `planes` within `tol`: the exact maximum distance from `sphere.center` and maximum projection
/// along each plane normal over the entire torus surface.
fn torus_within_bounds(
    centre: Point3,
    axis: Vec3,
    major: f64,
    minor: f64,
    sphere: ConvexSphere,
    planes: &[PlaneData],
    tol: f64,
) -> bool {
    let Ok(axis) = axis.unitize() else {
        return false;
    };
    if !(major.is_finite() && minor.is_finite() && major >= 0.0 && minor >= 0.0) {
        return false;
    }
    let d = centre - sphere.center;
    let axial = d.dot(axis);
    let radial = (d - axis * axial).length();
    let max_r = det::hypot(axial, radial + major) + minor;
    if !max_r.is_finite() || max_r > sphere.radius + tol {
        return false;
    }
    for pl in planes {
        let an = pl.normal.dot(axis);
        let sin_n = (1.0 - an * an).max(0.0).sqrt();
        let max_h = d.dot(pl.normal) + major * sin_n + minor;
        if !max_h.is_finite() || max_h > pl.height + tol {
            return false;
        }
    }
    true
}

/// Certified convex-hull containment of a positive-weight NURBS surface inside `sphere` and every
/// plane half-space in `planes` within `tol`.
fn bspline_within_bounds(
    bs: &crate::nurbs::b_spline_surface::BSplineSurface,
    sphere: ConvexSphere,
    planes: &[PlaneData],
    tol: f64,
) -> bool {
    if !(tol.is_finite() && tol >= 0.0) {
        return false;
    }
    let Ok(net) = bs.control_point_net() else {
        return false;
    };
    if net.points.is_empty() {
        return false;
    }
    if !net.weights.iter().all(|&w| w.is_finite() && w > 0.0) {
        return false;
    }
    for &cp in &net.points {
        if !point_within_bounds(cp, sphere, planes, tol) {
            return false;
        }
    }
    true
}

/// Whether `face` is provably contained inside `sphere` and every plane half-space in `planes`
/// within `tol`, using certified full-face enclosures (never sampling):
/// - `Sphere`, `Torus`, and `Cone`/`Cylinder` (axial frustum from the face's bounding box):
///   exact closed-form bounds over the surface.
/// - `BSpline` / certified `ProceduralBlend`: positive-weight NURBS convex-hull property.
/// - Any other surface kind: fails closed (`Ok(false)`) so uncertified curved faces are never
///   clipped.
fn face_within_bounds(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sphere: ConvexSphere,
    planes: &[PlaneData],
    tol: f64,
) -> Result<bool> {
    let Some(s) = surface(b, face)? else {
        return Ok(false);
    };
    if let Some(imp) = AnalyticSupport::of(s).map(|a| a.implicit()) {
        match imp {
            Implicit::Plane { .. } => {
                // Planar faces are enclosed by the convex hull of their vertices (checked in Step 7).
                return Ok(true);
            }
            Implicit::Sphere { centre, radius } => {
                let d = centre - sphere.center;
                if !(radius.is_finite()
                    && radius >= 0.0
                    && d.length().is_finite()
                    && d.length() + radius <= sphere.radius + tol)
                {
                    return Ok(false);
                }
                for pl in planes {
                    if d.dot(pl.normal) + radius > pl.height + tol {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            } => {
                return Ok(torus_within_bounds(
                    centre, axis, major, minor, sphere, planes, tol,
                ));
            }
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } => {
                let Ok(axis) = axis.unitize() else {
                    return Ok(false);
                };
                if !(radius.is_finite() && tan_angle.is_finite()) {
                    return Ok(false);
                }
                let bbox = calculate_bounding_box(k, b, face, false)?;
                let (lo, hi) = (bbox.min, bbox.max);
                let mut z_min = f64::INFINITY;
                let mut z_max = f64::NEG_INFINITY;
                for x in [lo.x, hi.x] {
                    for y in [lo.y, hi.y] {
                        for z in [lo.z, hi.z] {
                            let h = (Point3::new(x, y, z) - origin).dot(axis);
                            z_min = z_min.min(h);
                            z_max = z_max.max(h);
                        }
                    }
                }
                if !(z_min.is_finite() && z_max.is_finite()) {
                    return Ok(false);
                }
                for z in [z_min, z_max] {
                    let r_z = (radius + tan_angle * z).abs();
                    let c_z = origin + axis * z;
                    if !torus_within_bounds(c_z, axis, r_z, 0.0, sphere, planes, tol) {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
        }
    }
    match s.kind() {
        SurfaceKind::BSpline(bs) => Ok(bspline_within_bounds(bs, sphere, planes, tol)),
        SurfaceKind::ProceduralBlend(pb) => {
            if pb.is_uncertified() {
                return Ok(false);
            }
            let bound = pb.bound();
            if !(bound.is_finite() && bound >= 0.0 && bound < tol) {
                return Ok(false);
            }
            Ok(bspline_within_bounds(pb.net(), sphere, planes, tol - bound))
        }
        _ => Ok(false),
    }
}

/// Whether the line `(origin, axis)` passes through `point` within `tol`.
fn line_passes_through(origin: Point3, axis: Vec3, point: Point3, tol: f64) -> bool {
    let Ok(dir) = axis.unitize() else {
        return false;
    };
    let d = point - origin;
    let perp = d - dir * d.dot(dir);
    perp.length() <= tol
}

/// Whether `face` shares at least one edge with a face lying on `sphere`.
fn borders_sphere(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sphere: ConvexSphere,
    tol: f64,
) -> Result<bool> {
    for e in face4::edges(b, face, None, false, None)? {
        for f in edge::faces(b, e, None)? {
            if f != face {
                if let Some(sp) = convex_sphere(k, b, f)? {
                    if same_sphere(sp, sphere, tol) {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether `face` is a certified earlier round face (analytic torus, revolved circular arc, or
/// rolling-ball procedural blend between `sphere` and a plane) belonging to `sphere` and provably
/// contained within `sphere`.
fn is_earlier_sphere_round(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sphere: ConvexSphere,
    tol: f64,
) -> Result<bool> {
    let Some(s) = surface(b, face)? else {
        return Ok(false);
    };
    if !borders_sphere(k, b, face, sphere, tol)? {
        return Ok(false);
    }
    if let Some(Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    }) = AnalyticSupport::of(s).map(|a| a.implicit())
    {
        return Ok(line_passes_through(centre, axis, sphere.center, tol)
            && torus_within_bounds(centre, axis, major, minor, sphere, &[], tol));
    }
    if let SurfaceKind::ProceduralBlend(pb) = s.kind() {
        let def = pb.definition();
        if pb.order() < 1 || def.chamfer.is_some() {
            return Ok(false);
        }
        // A rolling-ball round between `sphere` and a plane lies wholly inside `sphere`.
        let mut has_sphere = false;
        let mut has_plane = false;
        for sup in &def.supports {
            match AnalyticSupport::of(sup).map(|a| a.implicit()) {
                Some(Implicit::Sphere { centre, radius })
                    if (centre - sphere.center).length() <= tol
                        && (radius - sphere.radius).abs() <= tol =>
                {
                    has_sphere = true;
                }
                Some(Implicit::Plane { .. }) => {
                    has_plane = true;
                }
                _ => {}
            }
        }
        if has_sphere
            && has_plane
            && pb.order() == 1
            && def.law.is_none()
            && def.offsets[0].is_finite()
            && def.offsets[0] > 0.0
            && (def.offsets[0] - def.offsets[1]).abs() <= tol
        {
            return Ok(true);
        }
        if !pb.is_uncertified() && pb.bound().is_finite() && pb.bound() >= 0.0 && pb.bound() < tol {
            return Ok(bspline_within_bounds(
                pb.net(),
                sphere,
                &[],
                tol - pb.bound(),
            ));
        }
    }
    Ok(false)
}

/// Maximum of `other.normal · (p - O)` over the circle of `plane` on `sphere`, and over the
/// sphere-contact circle of a round of radius `r` on `plane`.
fn circle_and_rail_reach(
    sphere_radius: f64,
    plane: PlaneData,
    other: PlaneData,
    fillet_radius: f64,
) -> Option<(f64, f64)> {
    let c = plane.normal.dot(other.normal);
    let sin_sq = (1.0 - c * c).max(0.0);
    let s = sin_sq.sqrt();
    if s <= MIN_PLANE_SIN {
        return None;
    }
    let a_sq = sphere_radius * sphere_radius - plane.height * plane.height;
    if !a_sq.is_finite() || a_sq <= 0.0 {
        return None;
    }
    let a = a_sq.sqrt();
    let circle_max = plane.height * c + a * s;

    let rho_sq = (sphere_radius - fillet_radius) * (sphere_radius - fillet_radius)
        - (plane.height - fillet_radius) * (plane.height - fillet_radius);
    if !rho_sq.is_finite() || rho_sq <= 0.0 {
        return None;
    }
    let rho = rho_sq.sqrt();
    let denom = sphere_radius - fillet_radius;
    if !denom.is_finite() || denom <= 0.0 {
        return None;
    }
    let z_s = sphere_radius * (plane.height - fillet_radius) / denom;
    let r_s = sphere_radius * rho / denom;
    let rail_max = z_s * c + r_s * s;
    Some((circle_max, rail_max))
}

/// Picks a unit vector `u` orthogonal to `normal` whose angle around `normal` sits in the middle
/// of the largest gap between the projected directions of `avoid` (so the revolve's seam stays
/// maximally far away from all touch points and neighbouring planes).
fn choose_seam_u(normal: Vec3, avoid: &[Vec3]) -> Option<Vec3> {
    let seed = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let e0 = (seed - normal * seed.dot(normal)).unitize().ok()?;
    let e1 = normal.cross(e0).unitize().ok()?;

    let mut angles: Vec<f64> = Vec::new();
    for &d in avoid {
        let proj = d - normal * d.dot(normal);
        if proj.length() > MIN_PLANE_SIN {
            let mut ang = det::atan2(proj.dot(e1), proj.dot(e0));
            if ang < 0.0 {
                ang += std::f64::consts::TAU;
            }
            angles.push(ang);
        }
    }
    if angles.is_empty() {
        return Some(e0);
    }
    angles.sort_by(f64::total_cmp);
    let mut best_gap = -1.0_f64;
    let mut best_mid = 0.0_f64;
    for i in 0..angles.len() {
        let a = *angles.get(i)?;
        let next = if i + 1 < angles.len() {
            *angles.get(i + 1)?
        } else {
            *angles.first()? + std::f64::consts::TAU
        };
        let gap = next - a;
        if gap > best_gap {
            best_gap = gap;
            best_mid = a + 0.5 * gap;
        }
    }
    let u = e0 * det::cos(best_mid) + e1 * det::sin(best_mid);
    u.unitize().ok()
}

/// Builds a [`SphereRim`] from its geometric parameters if `fillet_radius` fits on the rim.
fn build_rim(
    sphere: ConvexSphere,
    plane: PlaneData,
    fillet_radius: f64,
    avoid: &[Vec3],
    tol: f64,
) -> Option<SphereRim> {
    let r_ball = sphere.radius;
    let h = plane.height;
    let r = fillet_radius;
    if !(r.is_finite() && r > tol && r < r_ball - tol) {
        return None;
    }
    let denom = r_ball - r;
    let rho_sq = denom * denom - (h - r) * (h - r);
    let min_rho = (tol * 10.0).max(1e-7);
    if !(rho_sq.is_finite() && rho_sq > min_rho * min_rho) {
        return None;
    }
    let rho = rho_sq.sqrt();
    let contact_angle = det::atan2(rho, h - r);
    if !(contact_angle.is_finite()
        && contact_angle > 1e-6
        && contact_angle < std::f64::consts::PI - 1e-6)
    {
        return None;
    }
    let seam_u = choose_seam_u(plane.normal, avoid)?;
    let arc_axis = plane.normal.cross(seam_u).unitize().ok()?;

    let z_s = r_ball * (h - r) / denom;
    let r_s = r_ball * rho / denom;
    let o = sphere.center;
    let n = plane.normal;
    Some(SphereRim {
        center: o,
        sphere_radius: r_ball,
        normal: n,
        height: h,
        fillet_radius: r,
        seam_u,
        arc_axis,
        plane_contact_radius: rho,
        contact_angle,
        plane_center: o + n * h,
        plane_contact: o + n * h + seam_u * rho,
        arc_center: o + n * (h - r) + seam_u * rho,
        sphere_contact: o + n * z_s + seam_u * r_s,
        south_pole: o - n * r_ball,
    })
}

/// Whether a protected face's post-cut area still matches its pre-cut area within tight relative
/// tolerance (no trim or partial clip).
#[must_use]
pub fn protected_face_area_matches(before: f64, after: f64) -> bool {
    before.is_finite() && after.is_finite() && (after - before).abs() <= 1e-6 * before.max(1.0)
}

/// Whether `face` on the revolved rounded-sphere solid for `rim` is the fillet torus face (neither
/// the flat plane nor the sphere).
///
/// # Errors
/// Failures reading the B-rep faces or surfaces.
pub fn is_rim_round_face(k: &Kernel, b: &Brep, face: FaceId, rim: &SphereRim) -> Result<bool> {
    let tol = b.tolerance().max(rim.sphere_radius * 1e-9) * 10.0;
    let sphere = ConvexSphere {
        center: rim.center,
        radius: rim.sphere_radius,
    };
    if let Some(sp) = convex_sphere(k, b, face)? {
        if same_sphere(sp, sphere, tol) {
            return Ok(false);
        }
    }
    let plane = PlaneData {
        normal: rim.normal,
        height: rim.height,
    };
    if let Some(pl) = plane_data(k, b, face, rim.center)? {
        if same_plane(pl, plane, rim.sphere_radius, tol) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Edges and plane faces grouped onto a single planar cut of the sphere.
struct PickedGroup {
    plane: PlaneData,
    radius: f64,
    edges: Vec<EdgeId>,
    plane_faces: BTreeSet<FaceId>,
}

/// Plans touching circular rims of a convex sphere for `picked` edges rounded at `sizes` (one
/// size for all, or one per edge). Returns `Ok(None)` when the edges do not form such a set of
/// sphere rims (or when no touch / prior-round condition activates this path, or when any radius
/// does not fit).
///
/// # Errors
/// Cancellation, and failures reading the B-rep or classifying edge convexity.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
) -> Result<Option<SphereRimPlan>> {
    k.check_cancelled(OP)?;
    if picked.is_empty() || (sizes.len() != 1 && sizes.len() != picked.len()) {
        return Ok(None);
    }
    let size_of = |i: usize| -> Option<f64> {
        let s = sizes.get(i).or_else(|| sizes.first()).copied()?;
        (s.is_finite() && s > 0.0).then_some(s)
    };

    // 1. Verify every picked edge lies between the same convex sphere and a plane face (or is a
    //    tangent gap edge between that plane and an earlier round face of the same sphere, added
    //    by tangent propagation after a touching rim was rounded first), and group by plane.
    let mut sphere: Option<ConvexSphere> = None;
    let mut geom_tol = b.tolerance();
    let mut groups: Vec<PickedGroup> = Vec::new();
    let mut deferred: Vec<(usize, EdgeId, FaceId, FaceId)> = Vec::new();

    let body_tol = b.tolerance();
    for (idx, &e) in picked.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(r) = size_of(idx) else {
            return Ok(None);
        };
        if !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        let faces = edge::faces(b, e, None)?;
        let [f0, f1] = faces[..] else {
            return Ok(None);
        };
        if f0 == f1 {
            return Ok(None);
        }
        let (sp, pf) = match (convex_sphere(k, b, f0)?, convex_sphere(k, b, f1)?) {
            (Some(sp), None) => (sp, f1),
            (None, Some(sp)) => (sp, f0),
            (None, None) => {
                deferred.push((idx, e, f0, f1));
                continue;
            }
            (Some(_), Some(_)) => return Ok(None),
        };
        match sphere {
            None => {
                geom_tol = b.tolerance().max(sp.radius * 1e-9) * 10.0;
                sphere = Some(sp);
            }
            Some(prev) => {
                if !same_sphere(prev, sp, geom_tol) {
                    return Ok(None);
                }
            }
        }
        let Some(pd) = plane_data(k, b, pf, sp.center)? else {
            return Ok(None);
        };
        if pd.height.abs() >= sp.radius - geom_tol {
            return Ok(None);
        }
        if let Some(g) = groups
            .iter_mut()
            .find(|g| same_plane(g.plane, pd, sp.radius, body_tol))
        {
            if (g.radius - r).abs() > geom_tol {
                return Ok(None);
            }
            if !g.edges.contains(&e) {
                g.edges.push(e);
            }
            g.plane_faces.insert(pf);
        } else {
            let mut plane_faces = BTreeSet::new();
            plane_faces.insert(pf);
            groups.push(PickedGroup {
                plane: pd,
                radius: r,
                edges: vec![e],
                plane_faces,
            });
        }
    }
    let Some(sphere) = sphere else {
        return Ok(None);
    };
    let touch_tol = geom_tol.max(1e-5);

    // Deferred edges must each lie between one of our picked planes and an earlier round face of
    // `sphere` (e.g. the tangent gap edge created where a prior touching-rim fillet trimmed this
    // rim's flat face), at the same radius as that rim.
    for (idx, _e, f0, f1) in deferred {
        let Some(r) = size_of(idx) else {
            return Ok(None);
        };
        let matched = match (
            plane_data(k, b, f0, sphere.center)?,
            plane_data(k, b, f1, sphere.center)?,
        ) {
            (Some(pd), None) if is_earlier_sphere_round(k, b, f1, sphere, geom_tol)? => Some(pd),
            (None, Some(pd)) if is_earlier_sphere_round(k, b, f0, sphere, geom_tol)? => Some(pd),
            _ => None,
        };
        let Some(pd) = matched else {
            return Ok(None);
        };
        let Some(g) = groups
            .iter()
            .find(|g| same_plane(g.plane, pd, sphere.radius, body_tol))
        else {
            return Ok(None);
        };
        if (g.radius - r).abs() > geom_tol {
            return Ok(None);
        }
    }

    // 2. Every picked edge must be convex (checked on a rollback copy so UV trims don't leak).
    let picked_vec = picked.to_vec();
    let all_convex = b.with_rollback_untouched(
        |copy| {
            for &e in &picked_vec {
                if is_concave_edge(k, copy, e)? {
                    return Ok(false);
                }
            }
            Ok(true)
        },
        |_| false,
    )?;
    if !all_convex {
        return Ok(None);
    }

    // 3. Classify every face of `b`: sphere faces, plane faces, earlier round faces of `sphere`,
    //    and any other faces.
    let mut sphere_faces: BTreeSet<FaceId> = BTreeSet::new();
    let mut plane_faces_map: BTreeMap<FaceId, PlaneData> = BTreeMap::new();
    let mut round_faces: BTreeSet<FaceId> = BTreeSet::new();
    let all_faces = b.face_list().to_vec();
    for &f in &all_faces {
        k.check_cancelled(OP)?;
        if let Some(sp) = convex_sphere(k, b, f)? {
            if same_sphere(sp, sphere, geom_tol) {
                sphere_faces.insert(f);
                continue;
            }
        }
        if let Some(pd) = plane_data(k, b, f, sphere.center)? {
            plane_faces_map.insert(f, pd);
            continue;
        }
        if is_earlier_sphere_round(k, b, f, sphere, geom_tol)? {
            round_faces.insert(f);
        }
    }

    // Collect any additional coplanar faces for each picked group.
    for g in &mut groups {
        for (&f, &pd) in &plane_faces_map {
            if same_plane(g.plane, pd, sphere.radius, body_tol) {
                g.plane_faces.insert(f);
            }
        }
    }

    // 4. Complete-rim check: every edge of `b` between a sphere face and a picked group's plane
    //    must be in `picked`. Also reject if any picked plane directly shares an edge with
    //    another distinct plane face (intersecting flats with a real edge between them).
    let picked_set: BTreeSet<EdgeId> = picked.iter().copied().collect();
    for &e in &b.edge_list().to_vec() {
        k.check_cancelled(OP)?;
        let faces = edge::faces(b, e, None)?;
        if faces.len() != 2 {
            continue;
        }
        let Some(&f0) = faces.first() else { continue };
        let Some(&f1) = faces.get(1) else { continue };
        if f0 == f1 {
            continue;
        }
        for g in &groups {
            let on_sphere_and_plane = (sphere_faces.contains(&f0) && g.plane_faces.contains(&f1))
                || (sphere_faces.contains(&f1) && g.plane_faces.contains(&f0));
            if on_sphere_and_plane && !picked_set.contains(&e) {
                return Ok(None);
            }
            let shares_with_other_plane = (g.plane_faces.contains(&f0)
                && plane_faces_map.contains_key(&f1)
                && !g.plane_faces.contains(&f1))
                || (g.plane_faces.contains(&f1)
                    && plane_faces_map.contains_key(&f0)
                    && !g.plane_faces.contains(&f0));
            if shares_with_other_plane {
                return Ok(None);
            }
        }
    }

    // 5. Gather all distinct planes on `b` that border `sphere` or an earlier round of `sphere`.
    let mut sphere_planes: Vec<(PlaneData, Vec<FaceId>)> = Vec::new();
    for (&f, &pd) in &plane_faces_map {
        if pd.height.abs() >= sphere.radius - geom_tol {
            continue;
        }
        let borders_sphere_or_round = face4::edges(b, f, None, false, None)?.into_iter().any(|e| {
            edge::faces(b, e, None).is_ok_and(|fs| {
                fs.iter()
                    .any(|&of| of != f && (sphere_faces.contains(&of) || round_faces.contains(&of)))
            })
        });
        if !borders_sphere_or_round {
            continue;
        }
        if let Some((_, list)) = sphere_planes
            .iter_mut()
            .find(|(existing, _)| same_plane(*existing, pd, sphere.radius, body_tol))
        {
            list.push(f);
        } else {
            sphere_planes.push((pd, vec![f]));
        }
    }

    // 6. Verify activation condition: at least one picked rim must either (a) touch / be reached
    //    by another plane of `sphere`, or (b) be an open rim whose gap ends on an earlier round
    //    face of `sphere`. Every picked rim must also never overlap another plane of `sphere`
    //    (intersecting planes) and any open rim must close across earlier round faces only.
    let mut activated = false;
    let mut rims_touch = false;
    let mut allowed_faces: BTreeSet<FaceId> = BTreeSet::new();
    allowed_faces.extend(sphere_faces.iter().copied());
    allowed_faces.extend(round_faces.iter().copied());

    for g in &groups {
        allowed_faces.extend(g.plane_faces.iter().copied());

        // Check whether this group's picked edges form an open rim (some endpoint has odd degree
        // in `g.edges`).
        let mut deg: BTreeMap<VertexId, usize> = BTreeMap::new();
        for &e in &g.edges {
            let (sv, ev) = edge::start_end_vertices(b, e)?;
            if let Some(v) = sv {
                *deg.entry(v).or_insert(0) += 1;
            }
            if let Some(v) = ev {
                *deg.entry(v).or_insert(0) += 1;
            }
        }
        let open_verts: Vec<VertexId> = deg
            .into_iter()
            .filter_map(|(v, d)| (d & 1 == 1).then_some(v))
            .collect();

        if !open_verts.is_empty() {
            // Every non-picked edge of `g.plane_faces` incident to an open vertex must border an
            // earlier round face of `sphere` (rejects chamfers, pins, or holes cutting the rim).
            let mut saw_round_gap = false;
            for &v in &open_verts {
                let mut found_for_v = false;
                for e in vertex::edges(b, v, None)? {
                    if g.edges.contains(&e) {
                        continue;
                    }
                    let fs = edge::faces(b, e, None)?;
                    let on_plane = fs.iter().any(|f| g.plane_faces.contains(f));
                    if !on_plane {
                        continue;
                    }
                    let other_is_round = fs
                        .iter()
                        .any(|f| !g.plane_faces.contains(f) && round_faces.contains(f));
                    if !other_is_round {
                        return Ok(None);
                    }
                    found_for_v = true;
                    saw_round_gap = true;
                }
                if !found_for_v {
                    return Ok(None);
                }
            }
            if saw_round_gap {
                activated = true;
                rims_touch = true;
            }
        }

        // Check against all other planes on `sphere`.
        for (other_pd, other_faces) in &sphere_planes {
            if same_plane(g.plane, *other_pd, sphere.radius, body_tol) {
                continue;
            }
            let Some((circle_max, rail_max)) =
                circle_and_rail_reach(sphere.radius, g.plane, *other_pd, g.radius)
            else {
                // Parallel planes or radius doesn't fit on this rim.
                if g.plane.normal.dot(other_pd.normal).abs() < 1.0 - MIN_PLANE_SIN * MIN_PLANE_SIN {
                    return Ok(None);
                }
                continue;
            };
            // If circle strictly crosses past the other plane, the two planes intersect in a real
            // line inside the sphere (not touching rims).
            if circle_max > other_pd.height + touch_tol {
                return Ok(None);
            }
            if circle_max >= other_pd.height - touch_tol {
                activated = true;
                rims_touch = true;
                allowed_faces.extend(other_faces.iter().copied());
            } else if rail_max >= other_pd.height - touch_tol {
                activated = true;
                allowed_faces.extend(other_faces.iter().copied());
            }
        }
    }

    if !activated {
        return Ok(None);
    }

    // 7. Containment pre-check: every vertex and every curved face of `b` must lie within `sphere`
    //    and every picked plane's half-space so intersecting with the revolved rounded sphere
    //    cannot clip a boss or protruding bead extending outside the ball.
    for &v in b.vertex_list() {
        let p = vertex::point(b, v)?;
        let d = p - sphere.center;
        if d.length() > sphere.radius + touch_tol {
            return Ok(None);
        }
        for g in &groups {
            if d.dot(g.plane.normal) > g.plane.height + touch_tol {
                return Ok(None);
            }
        }
    }
    let picked_planes: Vec<PlaneData> = groups.iter().map(|g| g.plane).collect();
    for &f in &all_faces {
        if sphere_faces.contains(&f) || plane_faces_map.contains_key(&f) || round_faces.contains(&f)
        {
            continue;
        }
        if !face_within_bounds(k, b, f, sphere, &picked_planes, touch_tol)? {
            return Ok(None);
        }
    }

    // 8. Build the exact meridional profile for each picked rim, orienting each revolve seam
    //    away from all other planes on `sphere`.
    let mut rims = Vec::new();
    for g in &groups {
        let avoid: Vec<Vec3> = sphere_planes
            .iter()
            .filter(|(pd, _)| !same_plane(*pd, g.plane, sphere.radius, body_tol))
            .map(|(pd, _)| pd.normal)
            .collect();
        let Some(rim) = build_rim(sphere, g.plane, g.radius, &avoid, geom_tol) else {
            return Ok(None);
        };
        rims.push(rim);
    }

    let protected_faces: Vec<FaceId> = all_faces
        .into_iter()
        .filter(|f| !allowed_faces.contains(f))
        .collect();

    Ok(Some(SphereRimPlan {
        rims,
        protected_faces,
        rims_touch,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_plane_distinguishes_planes_between_body_tol_and_ten_times_body_tol() {
        let radius = 10.0 * std::f64::consts::SQRT_2;
        let body_tol = 1e-6;
        let a = PlaneData {
            normal: Vec3::new(0.0, 1.0, 0.0),
            height: 10.0,
        };
        // Parallel shift of 5 * body_tol (between body_tol and 10 * body_tol): distinct planes.
        let shifted = PlaneData {
            normal: Vec3::new(0.0, 1.0, 0.0),
            height: 10.0 + 5.0 * body_tol,
        };
        assert!(!same_plane(a, shifted, radius, body_tol));

        // Tiny tilt whose edge displacement on the sphere is 5 * body_tol: distinct planes.
        let angle = 5.0 * body_tol / radius;
        let tilted = PlaneData {
            normal: Vec3::new(det::sin(angle), det::cos(angle), 0.0),
            height: 10.0,
        };
        assert!(!same_plane(a, tilted, radius, body_tol));

        // Within body_tol: treated as the same plane.
        let close = PlaneData {
            normal: Vec3::new(0.0, 1.0, 0.0),
            height: 10.0 + 0.5 * body_tol,
        };
        assert!(same_plane(a, close, radius, body_tol));
    }

    #[test]
    fn torus_within_bounds_certifies_round_and_rejects_protruding_bead() {
        let radius = 10.0 * std::f64::consts::SQRT_2;
        let sphere = ConvexSphere {
            center: Point3::ZERO,
            radius,
        };
        let tol = 1e-5;
        let r = 2.0;
        let major = ((radius - r) * (radius - r) - (10.0 - r) * (10.0 - r)).sqrt();
        // Exact tangent round torus on y = 10 lies wholly inside the sphere.
        assert!(torus_within_bounds(
            Point3::new(0.0, 10.0 - r, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            major,
            r,
            sphere,
            &[],
            tol,
        ));
        // Protruding toroidal bead at x = -12 with z-axis (max radius 12 + 2 + 1 = 15 > 14.142)
        // and coaxial protruding bead at x = -13 (max radius sqrt(13^2 + 3^2) + 1.5 = 14.84 > 14.142)
        // are both rejected.
        assert!(!torus_within_bounds(
            Point3::new(-12.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            2.0,
            1.0,
            sphere,
            &[],
            tol,
        ));
        assert!(!torus_within_bounds(
            Point3::new(-13.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            3.0,
            1.5,
            sphere,
            &[],
            tol,
        ));
    }
}
