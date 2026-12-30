//! What surface a face lies on (plane, cylinder, cone, sphere, torus), for construction
//! geometry: axes through round faces, centres of spheres and tori.

use scx_brep::EdgeShape;
use scx_num::extent1d::Extent1d;
use scx_num::extent2d::Extent2d;
use scx_num::extent3d::Extent3d;
use scx_num::frame::{Frame, Sense};
use scx_num::units::{Accuracy, Length, Resolution};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, UnitVec3 as XUnit, Vec3 as XVec};
use scx_nurbs::Approach;
use scx_nurbs_surface::{NurbsSurface, ParamAxis};
use scx_surface::Surface as XSurface;
use scx_surface::datum::Analytic;
pub use scx_surface::{AxialPiece, AxisSpread};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::HeldSurface;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::Vec3;

use crate::{Body, KernelError, Result};

/// A face's analytic surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceSurface {
    /// Outward unit normal and a point on the plane.
    Plane {
        normal: UnitVec3,
        point: Vec3,
    },
    Cylinder {
        origin: Vec3,
        axis: UnitVec3,
        radius: f64,
    },
    /// Apex, axis pointing into the cone, half-angle (radians).
    Cone {
        apex: Vec3,
        axis: UnitVec3,
        half_angle: f64,
    },
    Sphere {
        center: Vec3,
        radius: f64,
    },
    /// Centre of the ring, its axis, the ring (major) and tube (minor) radii. The ring radius is
    /// negative on the lemon-shaped inner part of a torus whose tube is wider than its ring (a
    /// turned barrel's side, #34092), as a STEP file gives it: there the tube's circle through a
    /// point is about the ring point across the axis, `center + out * major` with `out` the unit
    /// way from the axis to the point, as it is on its own side for a positive one.
    Torus {
        center: Vec3,
        axis: UnitVec3,
        major: f64,
        minor: f64,
    },
}

/// The surface of face `face` (in face order), if it is one of the analytic kinds; a torus held
/// as a spline (a constant-radius round) is found by sampling it.
pub fn face_surface(b: &Body, face: usize) -> Option<FaceSurface> {
    if b.is_mesh() {
        return None;
    }
    match held_surface(b, face)? {
        HeldSurface::Spline => torus_of_face(b, face),
        held => of_held(held),
    }
}

/// What scx holds face `face` of `b` on, as [`HeldSurface`]: a plane's normal outward (a sheet's
/// along its surface's own normal); `None` for a mesh body or an index past the faces.
fn held_surface(b: &Body, face: usize) -> Option<HeldSurface> {
    let brep = b.scx().ok()?;
    let f = brep.face(b.face_id(face).ok()?)?;
    let arr = |v: XVec| [v.x, v.y, v.z];
    let pt = |p: Point3| [p.x, p.y, p.z];
    let surface = f.surface();
    if let XSurface::Plane(p) = surface {
        let solid = |side| f.shell(side).region().is_solid();
        let sign = match (solid(scx_brep::FaceSide::Front), solid(scx_brep::FaceSide::Back)) {
            (true, false) => -1.0,
            _ => 1.0,
        };
        let n = p.frame().z().as_vec() * sign;
        let o = p.frame().origin();
        // the plane's point nearest the origin
        let d = n.dot(o.to_vec());
        return Some(HeldSurface::Plane { point: arr(n * d), normal: arr(n) });
    }
    if matches!(surface, XSurface::Nurbs(_)) {
        return Some(HeldSurface::Spline);
    }
    Some(match scx_surface::datum::analytic_of(surface) {
        Ok(Analytic::Plane { point, normal }) => HeldSurface::Plane { point: pt(point), normal: arr(normal.as_vec()) },
        Ok(Analytic::Cylinder { origin, axis, radius }) => HeldSurface::Cylinder { origin: pt(origin), axis: arr(axis.as_vec()), radius },
        Ok(Analytic::Cone { apex, axis, half_angle }) => HeldSurface::Cone { apex: pt(apex), axis: arr(axis.as_vec()), half_angle },
        Ok(Analytic::Sphere { centre, radius }) => HeldSurface::Sphere { center: pt(centre), radius },
        Ok(Analytic::Torus { centre, axis, major, minor }) => HeldSurface::Torus { center: pt(centre), axis: arr(axis.as_vec()), major, minor },
        _ => lemon_of(surface).unwrap_or(HeldSurface::Other),
    })
}

/// The lemon of a spindle torus a revolved face lies on (a turned barrel's side, #34092), as a
/// torus with a negative ring radius ([`FaceSurface::Torus`]): scx holds it as the revolution of
/// its arc and reads the torus from that (`scx_surface::Revolution::spindle`).
fn lemon_of(surface: &XSurface) -> Option<HeldSurface> {
    let XSurface::Procedural(p) = surface else { return None };
    let scx_surface::Definition::Revolution(turned) = p.definition() else { return None };
    let torus = turned.spindle()?;
    if torus.generator_part() != Some(scx_surface::TorusPart::Lemon) {
        return None;
    }
    let (o, z) = (torus.frame().origin(), torus.frame().z().as_vec());
    Some(HeldSurface::Torus { center: [o.x, o.y, o.z], axis: [z.x, z.y, z.z], major: -torus.major().mm(), minor: torus.minor().mm() })
}

/// The analytic surface a held body's kernel gave ([`held_surface`]); `None` for a
/// spline or other surface, or a direction with no length.
fn of_held(s: HeldSurface) -> Option<FaceSurface> {
    let unit = |v: [f64; 3]| UnitVec3::from_unit(Vec3::from(v));
    Some(match s {
        HeldSurface::Plane { point, normal } => FaceSurface::Plane { normal: unit(normal)?, point: Vec3::from(point) },
        HeldSurface::Cylinder { origin, axis, radius } => FaceSurface::Cylinder { origin: Vec3::from(origin), axis: unit(axis)?, radius },
        HeldSurface::Cone { apex, axis, half_angle } => FaceSurface::Cone { apex: Vec3::from(apex), axis: unit(axis)?, half_angle },
        HeldSurface::Sphere { center, radius } => FaceSurface::Sphere { center: Vec3::from(center), radius },
        HeldSurface::Torus { center, axis, major, minor } => FaceSurface::Torus { center: Vec3::from(center), axis: unit(axis)?, major, minor },
        HeldSurface::Spline | HeldSurface::Other => return None,
    })
}

/// What kind of surface a face lies on, with the defining data of an analytic one
/// ([`face_surface_kind`]). Unlike [`crate::SurfaceKind`] (a refused face's kind in a refusal
/// report), a torus held as a spline is a torus here and a spline is told from other kinds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceSurfaceKind {
    /// A plane, cylinder, cone, sphere or torus ([`face_surface`]).
    Analytic(FaceSurface),
    /// A NURBS surface in which [`face_surface`] finds no analytic surface. A flat face held as
    /// a NURBS surface is one too: the face's kind is read, not its shape.
    Spline,
    /// Any other face: a procedural surface that is not a torus, an analytic face whose
    /// numbers are out of range, a face of a mesh body, or an index past the body's faces.
    Other,
}

impl FaceSurfaceKind {
    /// The kind of face `face` of `b`, given what [`face_surface`] found for it (so a caller that
    /// already asked it does not ask again): [`FaceSurfaceKind::Analytic`] for a surface whose
    /// numbers are all finite and in range (a radius more than 0, a cone's half-angle more than
    /// 0 and less than a right angle), [`FaceSurfaceKind::Other`] for one that is not; when it
    /// found none, [`FaceSurfaceKind::Spline`] for a face held as a NURBS surface, else
    /// [`FaceSurfaceKind::Other`].
    #[must_use]
    pub fn of_found(b: &Body, face: usize, found: Option<FaceSurface>) -> FaceSurfaceKind {
        match found {
            Some(surface) if well_formed(&surface) => FaceSurfaceKind::Analytic(surface),
            Some(_) => FaceSurfaceKind::Other,
            None if b.is_mesh() => FaceSurfaceKind::Other,
            None => match held_surface(b, face) {
                Some(HeldSurface::Spline) => FaceSurfaceKind::Spline,
                _ => FaceSurfaceKind::Other,
            },
        }
    }
}

/// What kind of surface a face is held as, by its kernel's own kind ([`face_label`]): a plane,
/// a NURBS surface, or anything else. Unlike [`face_surface_kind`] no surface is recognised in
/// another (a flat spline is a spline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceLabel {
    /// A plane whose outward side the kernel reads.
    Plane,
    /// A NURBS surface.
    Spline,
    /// Any other surface, a face of a mesh body, or an index past the body's faces.
    Other,
}

/// The label of face `face` of `b` ([`FaceLabel`]).
pub fn face_label(b: &Body, face: usize) -> FaceLabel {
    if b.is_mesh() {
        return FaceLabel::Other;
    }
    match held_surface(b, face) {
        Some(HeldSurface::Plane { .. }) => FaceLabel::Plane,
        Some(HeldSurface::Spline) => FaceLabel::Spline,
        _ => FaceLabel::Other,
    }
}

/// Whether every number of `s` is finite and in its range: a radius more than 0 (a torus's ring
/// radius may be negative, down to more than minus its tube's), a cone's half-angle more than 0
/// and less than a right angle. A number that is not finite would be
/// written as `null` where a reply promises a number.
fn well_formed(s: &FaceSurface) -> bool {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let positive = |r: f64| r.is_finite() && r > 0.0;
    match *s {
        FaceSurface::Plane { normal, point } => finite(normal.vec()) && finite(point),
        FaceSurface::Cylinder { origin, axis, radius } => finite(origin) && finite(axis.vec()) && positive(radius),
        FaceSurface::Cone { apex, axis, half_angle } => {
            finite(apex) && finite(axis.vec()) && positive(half_angle) && half_angle < std::f64::consts::FRAC_PI_2
        }
        FaceSurface::Sphere { center, radius } => finite(center) && positive(radius),
        // A negative ring radius is a lemon: only where the tube is wider than the ring.
        FaceSurface::Torus { center, axis, major, minor } => {
            finite(center) && finite(axis.vec()) && positive(minor) && (positive(major) || (positive(-major) && -major < minor))
        }
    }
}

/// What kind of surface face `face` (in face order) of `b` lies on ([`FaceSurfaceKind`]).
#[must_use]
pub fn face_surface_kind(b: &Body, face: usize) -> FaceSurfaceKind {
    FaceSurfaceKind::of_found(b, face, face_surface(b, face))
}

/// Whether `a` and `b` are one surface within `tol` inside `region`, the box of the faces
/// compared ([`scx_surface::same_surface`]). A surface or box scx refuses (a number that is not
/// finite, an empty box) is not one surface with any.
pub fn same_surface(a: &FaceSurface, b: &FaceSurface, tol: f64, region: &solidcraft_geom::Aabb3) -> bool {
    let (Some(sa), Some(sb)) = (scx_surface_of(a), scx_surface_of(b)) else {
        return false;
    };
    let Some(over) = Extent3d::from_corners(p3(region.min), p3(region.max)) else {
        return false;
    };
    let Some(res) = Resolution::new(Length::from_mm(tol)) else {
        return false;
    };
    scx_surface::same_surface(&sa, &sb, &over, res)
}

/// [`same_surface`] over `region` (the faces' box), measured only when the answer depends on it:
/// `outer`, a box known to hold `region` (each body's scx box, [`Body::outline_bounds`]), `inner`,
/// a box known to lie in it (the box of the bodies' vertices), and a box of one point decide most
/// pairs without it.
///
/// Why the answer is the same as [`same_surface`] over `region`: `scx_surface::same_surface`
/// reads its box only to bound an angle, `sin * L <= zone`, with `L` the box's farthest reach
/// from the first surface's anchor (a plane's, cylinder's or torus's frame origin, a cone's
/// apex); every other test it makes reads no box. `L` only grows with the box, so a pair the same
/// over `outer` (which holds `region`) is the same over `region`, and a pair not the same over the
/// box of the anchor alone (`L = 0`) is not the same over any box. Only a pair between the two
/// asks `region`. `outer` that scx refuses (not finite, empty) decides nothing. Likewise a pair
/// not the same over `inner`, which `region` holds, is not the same over `region`: two planes
/// square to each other through one anchor are the same at the anchor alone, and told apart over
/// the vertices' box.
pub fn same_surface_bounded(
    a: &FaceSurface,
    b: &FaceSurface,
    tol: f64,
    outer: &solidcraft_geom::Aabb3,
    inner: Option<&solidcraft_geom::Aabb3>,
    region: impl FnOnce() -> solidcraft_geom::Aabb3,
) -> bool {
    let (Some(sa), Some(sb), Some(res)) = (scx_surface_of(a), scx_surface_of(b), Resolution::new(Length::from_mm(tol))) else {
        return false;
    };
    if let Some(over) = Extent3d::from_corners(p3(outer.min), p3(outer.max)) {
        if scx_surface::same_surface(&sa, &sb, &over, res) {
            return true;
        }
        let anchor = match &sa {
            XSurface::Plane(p) => Some(p.frame().origin()),
            XSurface::Cylinder(c) => Some(c.frame().origin()),
            XSurface::Torus(t) => Some(t.frame().origin()),
            XSurface::Sphere(s) => Some(s.frame().origin()),
            XSurface::Cone(c) => Some(c.pole().point),
            _ => None,
        };
        if let Some(at) = anchor.and_then(|p| Extent3d::from_corners(p, p))
            && !scx_surface::same_surface(&sa, &sb, &at, res)
        {
            return false;
        }
        if let Some(inside) = inner.and_then(|i| Extent3d::from_corners(p3(i.min), p3(i.max)))
            && !scx_surface::same_surface(&sa, &sb, &inside, res)
        {
            return false;
        }
    }
    same_surface(a, b, tol, &region())
}

/// `s` as an scx surface, its frame's x axis any square to its axis.
fn scx_surface_of(s: &FaceSurface) -> Option<XSurface> {
    let frame = |o: Vec3, z: UnitVec3| {
        let z = xv(z.vec());
        let hint = if z.x.abs() < 0.9 { XVec::new(1.0, 0.0, 0.0) } else { XVec::new(0.0, 1.0, 0.0) };
        Frame::new(p3(o), z, hint)
    };
    let mm = Length::from_mm;
    Some(match *s {
        FaceSurface::Plane { normal, point } => XSurface::Plane(scx_surface::Plane::new(frame(point, normal)?)),
        FaceSurface::Cylinder { origin, axis, radius } => {
            XSurface::Cylinder(scx_surface::Cylinder::new(frame(origin, axis)?, mm(radius), Sense::Forward).ok()?)
        }
        FaceSurface::Cone { apex, axis, half_angle } => {
            XSurface::Cone(scx_surface::Cone::new(frame(apex, axis)?, mm(0.0), half_angle, Sense::Forward).ok()?)
        }
        FaceSurface::Sphere { center, radius } => {
            let z = UnitVec3::from_unit(Vec3::new(0.0, 0.0, 1.0))?;
            XSurface::Sphere(scx_surface::Sphere::new(frame(center, z)?, mm(radius), Sense::Forward).ok()?)
        }
        FaceSurface::Torus { center, axis, major, minor } => {
            XSurface::Torus(scx_surface::Torus::new(frame(center, axis)?, mm(major), mm(minor), Sense::Forward).ok()?)
        }
    })
}

/// Whether two faces lie on one surface within `tol` ([`same_record_surface`] on their
/// surfaces).
pub fn same_face_record_surface(a: scx_brep::Face<'_>, b: scx_brep::Face<'_>, tol: f64) -> bool {
    same_record_surface(a.surface(), b.surface(), tol)
}

/// [`same_record_surface`] under the name the exact-surface callers use.
pub fn same_exact_surface(a: &XSurface, b: &XSurface, tol: f64) -> bool {
    same_record_surface(a, b, tol)
}

/// Whether two surfaces are identical, or NURBS nets with matching degrees, knots (and weights,
/// for rational nets) whose control points agree within `tol` everywhere. By the non-negative
/// partition-of-unity property of B-spline basis functions, control-point agreement within
/// `tol` bounds the surface distance over the whole domain by `tol`, absorbing the last-bit
/// rounding of a move away and back without conflating distinct surfaces.
pub fn same_record_surface(a: &XSurface, b: &XSurface, tol: f64) -> bool {
    if !(tol.is_finite() && tol >= 0.0) {
        return false;
    }
    if a == b {
        return true;
    }
    match (a, b) {
        (XSurface::Nurbs(na), XSurface::Nurbs(nb)) => same_net(na, nb, tol),
        _ => false,
    }
}

fn same_net(a: &NurbsSurface<3>, b: &NurbsSurface<3>, tol: f64) -> bool {
    let axes = [ParamAxis::U, ParamAxis::V];
    if !axes.iter().all(|&ax| a.degree(ax) == b.degree(ax) && knots_close(a.knot_vector(ax).knots(), b.knot_vector(ax).knots())) {
        return false;
    }
    let (pa, pb) = (a.points().points(), b.points().points());
    if pa.len() != pb.len() || !pa.iter().zip(pb).all(|(p, q)| point_within(*p, *q, tol)) {
        return false;
    }
    match (a.weights(), b.weights()) {
        (None, None) => true,
        (Some(wa), Some(wb)) => {
            let (wa, wb) = (wa.points(), wb.points());
            wa.len() == wb.len()
                && wa.iter().zip(wb).all(|(&x, &y)| x.is_finite() && y.is_finite() && x > 0.0 && y > 0.0 && (x - y).abs() <= 1e-12 * x.max(y))
        }
        _ => false,
    }
}

fn knots_close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| x.is_finite() && y.is_finite() && (x - y).abs() <= 1e-12 * (1.0 + x.abs().max(y.abs())))
}

fn point_within(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    if !(a.iter().chain(&b).all(|x| x.is_finite())) {
        return false;
    }
    let (dx, dy, dz) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs(), (a[2] - b[2]).abs());
    if !(dx <= tol && dy <= tol && dz <= tol) {
        return false;
    }
    if tol == 0.0 {
        return true;
    }
    let (sx, sy, sz) = (dx / tol, dy / tol, dz / tol);
    sx * sx + sy * sy + sz * sz <= 1.0
}

/// What torus face `face` lies on, where its NURBS surface is a torus (such as a constant-radius
/// round on a circular edge): the one scx proves it lies on over the face, within the body's zone
/// tolerance (`FaceSurface::recognized`). A surface farther than that from a torus, as a round
/// swept along a bend without turning with it is, is none.
fn torus_of_face(b: &Body, face: usize) -> Option<FaceSurface> {
    let brep = b.scx().ok()?;
    let f = brep.face(b.face_id(face).ok()?)?;
    let XSurface::Nurbs(n) = f.surface() else {
        return None;
    };
    let d = n.domain();
    let (u0, u1, v0, v1) = (d.x_min(), d.x_max(), d.y_min(), d.y_max());
    if !([u0, u1, v0, v1].iter().all(|x| x.is_finite()) && u0 < u1 && v0 < v1) {
        return None;
    }
    let surface = f.surface();
    let point = |u: f64, v: f64| Some(of_p(surface.point(Point2::new(u, v))));
    let tol = (b.size() * 1e-6).max(1e-7) * 100.0;
    // The samples alone take a round swept along a bend without turning with it, or a tube along a
    // nearly straight spline, for a torus (#38605): they only say where to ask for the proof.
    find_torus(&point, [u0, u1, v0, v1], tol, false).or_else(|| find_torus(&point, [u0, u1, v0, v1], tol, true))?;
    let within = Accuracy::new(Length::from_mm(b.tolerance()))?;
    let proved = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::face_surface(brep, f.id()).ok()?.recognized(within, &mut budget, cx.stop).ok()?
    })?;
    let Ok(Analytic::Torus { centre, axis, major, minor }) = scx_surface::datum::analytic_of(&proved.surface) else { return None };
    let axis = axis.as_vec();
    of_held(HeldSurface::Torus { center: [centre.x, centre.y, centre.z], axis: [axis.x, axis.y, axis.z], major, minor })
}

/// Test if iso-curves in one parameter at stations of the other are circles of equal radius whose
/// centers lie on a circular axis of the torus.
fn find_torus(point: &dyn Fn(f64, f64) -> Option<Vec3>, [u0, u1, v0, v1]: [f64; 4], tol: f64, swapped: bool) -> Option<FaceSurface> {
    const N_STATIONS: usize = 5;
    const N_ARC: usize = 16;
    let (s0, s1, t0, t1) = if swapped { (v0, v1, u0, u1) } else { (u0, u1, v0, v1) };
    let point_at = |s: f64, t: f64| -> Option<Vec3> {
        let (u, v) = if swapped { (t, s) } else { (s, t) };
        point(u, v)
    };
    let mut minor_circles = Vec::with_capacity(N_STATIONS);
    for i in 0..N_STATIONS {
        let s = s0 + (s1 - s0) * (i as f64) / ((N_STATIONS - 1) as f64);
        let samples: Vec<Vec3> = (0..=N_ARC)
            .map(|j| {
                let t = t0 + (t1 - t0) * (j as f64) / (N_ARC as f64);
                point_at(s, t)
            })
            .collect::<Option<_>>()?;
        let c = circle_through(&samples, tol)?;
        minor_circles.push(c);
    }
    let minor = minor_circles.first()?.radius;
    if !minor_circles.iter().all(|c| (c.radius - minor).abs() <= tol) {
        return None;
    }
    let centers: Vec<Vec3> = minor_circles.iter().map(|c| c.center).collect();
    let major_circle = circle_through(&centers, tol)?;
    let center = major_circle.center;
    let axis = major_circle.axis;
    let major = major_circle.radius;
    if !(major.is_finite() && minor.is_finite() && major > 0.0 && minor > 0.0) {
        return None;
    }
    for i in 0..=3 {
        let s = s0 + (s1 - s0) * (i as f64) / 3.0;
        for j in 0..=3 {
            let t = t0 + (t1 - t0) * (j as f64) / 3.0;
            let p = point_at(s, t)?;
            let to_axis = p - center;
            let h = to_axis.dot(axis);
            let radial = to_axis - axis * h;
            let d = radial.len();
            let dist = ((d - major).det_powi(2) + h.det_powi(2)).sqrt();
            if (dist - minor).abs() > tol * 5.0 {
                return None;
            }
        }
    }
    Some(FaceSurface::Torus { center, axis, major, minor })
}

/// The analytic surface of face `face` of `b` as scx holds it: no torus is looked for in a
/// spline.
pub(crate) fn surface_of(b: &Body, face: usize) -> Option<FaceSurface> {
    if b.is_mesh() {
        return None;
    }
    of_held(held_surface(b, face)?)
}

/// Whether `surface` is one of revolution about the line through `origin` along `axis`: a
/// cylinder, cone or torus whose axis, or a sphere whose centre, is that line within `tol` over
/// `reach` ([`scx_surface::turns_about`]).
pub fn turns_about(surface: &XSurface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool {
    let Some(axis) = xv(axis).normalized() else {
        return false;
    };
    scx_surface::turns_about(surface, p3(origin), axis, Length::from_mm(tol), Length::from_mm(reach))
}

/// The section of face `face` of `b` by `plane` when the face's surface is a cylinder, cone,
/// sphere or torus and the plane holds its axis wherever the axis passes the face's box
/// ([`scx_surface::holds_axis`]): the surface's meridians in closed form (lines, arcs and
/// circles), cut where the face's edges cross the plane and kept where they lie on the face
/// ([`Body::point_lies_on_face`]), all at the body's resolution
/// ([`scx_surface::axial_section`]). `Ok(None)` for any other face or plane, a mesh body or an
/// index out of range; `Ok(Some(vec![]))` when the plane misses the face.
///
/// # Errors
///
/// scx's failure to cross an edge with the plane, to section the face, or to place a point on
/// the face.
pub fn axial_face_section(b: &Body, face: usize, plane: &solidcraft_values::Plane) -> Result<Option<Vec<AxialPiece>>> {
    // a plane face is left to the caller's own section (the sketch's)
    if b.is_mesh() || matches!(surface_of(b, face), Some(FaceSurface::Plane { .. })) {
        return Ok(None);
    }
    revolved_face_section(b, face, plane)
}

/// [`axial_face_section`], and a plane face too.
///
/// # Errors
///
/// As [`axial_face_section`]. A plane face whose normal lies in `plane` (a pipe's land, a square
/// end) is cut along the line the planes share.
pub fn revolved_face_section(b: &Body, face: usize, plane: &solidcraft_values::Plane) -> Result<Option<Vec<AxialPiece>>> {
    if b.is_mesh() {
        return Ok(None);
    }
    let Ok(id) = b.face_id(face) else {
        return Ok(None);
    };
    let brep = b.scx()?;
    let Some(f) = brep.face(id) else {
        return Ok(None);
    };
    let res = brep.resolution();
    let tol = res.zone().mm();
    let surface = f.surface();
    if let XSurface::Plane(p) = surface {
        let n = plane.normal();
        let lean = p.frame().z().as_vec().dot(xv(n)) / n.len().max(f64::MIN_POSITIVE);
        if lean.abs() * b.size().max(1.0) <= tol {
            return plane_face_section(b, face, f, p, plane, res).map(Some);
        }
        return Ok(None);
    }
    if !matches!(surface, XSurface::Cylinder(_) | XSurface::Cone(_) | XSurface::Sphere(_) | XSurface::Torus(_)) {
        return Ok(None);
    }
    let Some(over) = f.bounding_box() else {
        return Ok(None);
    };
    let Some(frame) = frame_of(plane) else {
        return Ok(None);
    };
    let section = scx_surface::Plane::new(frame);
    if !matches!(scx_surface::holds_axis(surface, &section, &over, res), Ok(scx_surface::Holds::Yes)) {
        return Ok(None);
    }
    let cuts = plane_cuts(f, &section, res)?;
    let on_face = |p: Point3| b.point_lies_on_face(face, of_p(p), tol).map(|found| found.is_some());
    match scx_surface::axial_section(surface, &section, &over, res, &cuts, on_face) {
        Ok(pieces) => Ok(Some(pieces)),
        Err(scx_surface::AxialError::OnFace(e)) => Err(e),
        Err(e) => Err(KernelError::Failed(format!("the section of face {face} by the sketch plane: {e}"))),
    }
}

/// The section of plane face `f` (face `face` of `b`, on `p`) by `plane`, square to it: the line
/// the two planes share, cut where the face's edges cross `plane` and kept where it lies on the
/// face. Empty when the plane misses the face.
fn plane_face_section(
    b: &Body,
    face: usize,
    f: scx_brep::Face<'_>,
    p: &scx_surface::Plane,
    plane: &solidcraft_values::Plane,
    res: Resolution,
) -> Result<Vec<AxialPiece>> {
    let tol = res.zone().mm();
    let Some(frame) = frame_of(plane) else {
        return Ok(Vec::new());
    };
    let nf = p.frame().z().as_vec();
    let ns = frame.z().as_vec();
    let along = nf.cross(ns);
    let len2 = along.length_squared();
    if !(len2.is_finite() && len2 > 0.0) {
        return Ok(Vec::new());
    }
    // A point on both planes: the one nearest the origin along `along`.
    let (d1, d2) = (nf.dot(p.frame().origin() - Point3::ORIGIN), ns.dot(frame.origin() - Point3::ORIGIN));
    let base = Point3::ORIGIN + (ns.cross(along) * d1 + along.cross(nf) * d2) * (1.0 / len2);
    let unit = along * (1.0 / len2.sqrt());
    let section = scx_surface::Plane::new(frame);
    let mut ts: Vec<f64> = plane_cuts(f, &section, res)?.into_iter().map(|c| (c - base).dot(unit)).filter(|t| t.is_finite()).collect();
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() <= tol);
    let at = |t: f64| base + unit * t;
    let mut out: Vec<AxialPiece> = Vec::new();
    for w in ts.windows(2) {
        let &[t0, t1] = w else { continue };
        if b.point_lies_on_face(face, of_p(at(0.5 * (t0 + t1))), tol)?.is_none() {
            continue;
        }
        // A stretch that follows the last kept one joins it.
        if let Some(AxialPiece::Line { end, .. }) = out.last_mut()
            && end.distance(at(t0)) <= tol
        {
            *end = at(t1);
            continue;
        }
        out.push(AxialPiece::Line { start: at(t0), end: at(t1) });
    }
    Ok(out)
}

/// Where the edges of `f` cross `section`.
fn plane_cuts(f: scx_brep::Face<'_>, section: &scx_surface::Plane, res: Resolution) -> Result<Vec<Point3>> {
    let frame = section.frame();
    let target = XSurface::Plane(*section);
    let mut seen = Vec::new();
    let mut cuts = Vec::new();
    let stop = crate::scx::call_stop();
    let mut budget = crate::scx::budget();
    for u in f.uses() {
        let edge = u.edge();
        if seen.contains(&edge.id()) {
            continue;
        }
        seen.push(edge.id());
        let EdgeShape::Curve { curve, interval } = edge.shape() else {
            continue;
        };
        let Some(bounds) = edge.bounding_box() else {
            continue;
        };
        // the edge's box in the plane's coordinates, grown by the resolution
        let corners = [bounds.min(), bounds.max()];
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for i in 0..8 {
            let c = Point3::new(corners[i & 1].x, corners[(i >> 1) & 1].y, corners[(i >> 2) & 1].z);
            let d = c - frame.origin();
            for (k, axis) in [frame.x(), frame.y()].into_iter().enumerate() {
                let t = d.dot(axis.as_vec());
                lo[k] = lo[k].min(t);
                hi[k] = hi[k].max(t);
            }
        }
        let grow = res.zone().mm();
        let (Some(x), Some(y)) = (Extent1d::new(lo[0] - grow, hi[0] + grow), Extent1d::new(lo[1] - grow, hi[1] + grow)) else {
            continue;
        };
        let se = Extent2d::from_intervals(x, y);
        let hits = scx_surface::intersect_curve(curve, interval, &target, &se, res, &mut budget, &stop)
            .map_err(|e| KernelError::Failed(format!("where an edge crosses the sketch plane: {e}")))?;
        for hit in hits {
            match hit {
                scx_surface::CurveSurfaceHit::Point { point, .. } => cuts.push(point),
                scx_surface::CurveSurfaceHit::Overlap { t } => cuts.extend([curve.point(t.min()), curve.point(t.max())]),
            }
        }
    }
    Ok(cuts)
}

/// The axis faces share, as [`common_axis`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommonAxis {
    /// Every face is revolved about the line through `origin` along `axis`; `by` is the face
    /// (an index into the list given) whose axis it is.
    About { origin: Point3, axis: XUnit, by: usize },
    /// No face gives an axis: only planes and spheres.
    Undetermined,
    /// Face `face` (an index into the list given) is not revolved about any axis tried.
    NotAbout { face: usize },
    /// Face `face` (an index into the list given) is no plane or analytic surface of
    /// revolution (a spline that only follows one).
    Unproved { face: usize },
}

/// The axis faces `faces` (each a body and a face index of it; several bodies may take part)
/// are all revolved about, within the resolution over each face's box
/// ([`scx_surface::common_axis`]): a cylinder's, cone's or torus's axis that every face's axis
/// lies within the tolerance of, every sphere's centre and every plane's normal along it.
///
/// # Errors
///
/// [`KernelError::Invalid`] for an index past a body's faces; [`KernelError::Failed`] for a mesh
/// body and a face scx cannot box.
pub fn common_axis(faces: &[(&Body, usize)]) -> Result<CommonAxis> {
    let mut surfaces = Vec::with_capacity(faces.len());
    for (i, &(b, face)) in faces.iter().enumerate() {
        if b.is_mesh() {
            return Err(KernelError::Failed("common axis: a mesh body".into()));
        }
        let id = b.face_id(face).map_err(|_| KernelError::Invalid(format!("common axis: the body has no face {face}")))?;
        let f = b.scx()?.face(id).ok_or_else(|| KernelError::Invalid(format!("common axis: the body has no face {face}")))?;
        let surface = f.surface();
        if !matches!(surface, XSurface::Plane(_) | XSurface::Cylinder(_) | XSurface::Cone(_) | XSurface::Sphere(_) | XSurface::Torus(_)) {
            return Ok(CommonAxis::Unproved { face: i });
        }
        let over = f.bounding_box().ok_or_else(|| KernelError::Failed(format!("common axis: face {face} has no box")))?;
        surfaces.push((surface, over));
    }
    let res = crate::scx::with_cx(|cx| cx.doc.resolution());
    match scx_surface::common_axis(&surfaces, res) {
        Ok(scx_surface::CommonAxis::About { origin, axis, by }) => Ok(CommonAxis::About { origin, axis, by }),
        Ok(scx_surface::CommonAxis::Undetermined) => Ok(CommonAxis::Undetermined),
        Ok(scx_surface::CommonAxis::NotAbout { surface }) => Ok(CommonAxis::NotAbout { face: surface }),
        Ok(other) => Err(KernelError::Failed(format!("common axis: {other:?}"))),
        Err(e) => Err(KernelError::Failed(format!("common axis: {e}"))),
    }
}

/// The frame of a sketch plane: its origin, x axis, and normal.
fn frame_of(plane: &solidcraft_values::Plane) -> Option<Frame> {
    Frame::new(p3(plane.origin), xv(plane.normal()), xv(plane.x))
}

fn p3(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn xv(v: Vec3) -> XVec {
    XVec::new(v.x, v.y, v.z)
}

fn of_p(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// The circle (or arc of one) an edge's curve lies on, from its exact curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeCircle {
    pub center: Vec3,
    /// Normal of the circle's plane, oriented so the edge runs counter-clockwise about it.
    pub axis: UnitVec3,
    pub radius: f64,
    /// The edge's ends (the same point for a closed circle).
    pub start: Vec3,
    pub end: Vec3,
    /// The angle the edge spans (radians, 2π for a whole circle).
    pub angle: f64,
}

/// The edges that bound face `face` of `b`, in edge order (none for a face out of range).
pub fn face_edge_indices(b: &Body, face: usize) -> Vec<usize> {
    let (Ok(brep), Ok(id), Some(ids)) = (b.scx(), b.face_id(face), b.ids()) else {
        return Vec::new();
    };
    let Some(f) = brep.face(id) else {
        return Vec::new();
    };
    let mut out: Vec<usize> = f.uses().filter_map(|u| ids.edge_index(u.edge().id())).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The faces that share an edge with face `face` of `b`, each once, in face order (none for a face
/// out of range, and never `face` itself): read off the face's edges' fins, so the cost is the
/// face's own, not the body's.
pub fn face_neighbours(b: &Body, face: usize) -> Vec<usize> {
    let (Ok(brep), Ok(id), Some(ids)) = (b.scx(), b.face_id(face), b.ids()) else {
        return Vec::new();
    };
    let Some(f) = brep.face(id) else {
        return Vec::new();
    };
    let mut out: Vec<usize> =
        f.uses().flat_map(|u| u.edge().fins()).filter(|fin| fin.face != id).filter_map(|fin| ids.face_index(fin.face)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The circle edge `edge` (in the order of [`Body::edges`] and the tessellated mesh's edges)
/// lies on, if its curve is a circle or an arc of one: exactly from a circle, and for any other
/// curve when its points all lie on one circle (a circle held as a rational spline). `None` for
/// other curves, mesh bodies and an index out of range.
pub fn edge_circle(b: &Body, edge: usize) -> Option<EdgeCircle> {
    if b.is_mesh() {
        return None;
    }
    let c = b.edge_curve(edge)?;
    let [t0, t1] = c.interval();
    let (start, end) = (c.point(t0)?, c.point(t1)?);
    if let crate::EdgeCurveKind::Circle { center, axis, radius, span } = c.kind() {
        return Some(EdgeCircle { center, axis, radius, start, end, angle: span });
    }
    let tol = (b.size() * 1e-7).max(1e-9) * 100.0;
    let samples: Vec<Vec3> = (0..=24).map(|i| c.point(t0 + (t1 - t0) * f64::from(i) / 24.0)).collect::<Option<_>>()?;
    circle_through(&samples, tol)
}

/// A circular edge with its axis out of the body ([`rim_circle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimCircle {
    pub center: Vec3,
    /// The circle's axis, pointing out of the body the edge bounds.
    pub axis: UnitVec3,
    pub radius: f64,
}

/// The circular edge of `b` (in the order of [`Body::edges`]) point `p` picks, of the edges in
/// `among` (every edge when it is empty), with its distance: the edge whose circle
/// ([`edge_circle`]) is nearest `p` within `reach`, measured to the edge
/// ([`crate::edge_closest_point`]) or to the circle's centre, whichever is nearer, so a pick on a
/// rim or at its centre takes it. The first of equally near edges. `None` for none, and for a
/// mesh body.
///
/// # Errors
/// An index past the edges, a point or a reach that is not finite; the kernel's error.
pub fn circle_edge_at(b: &Body, p: Vec3, reach: f64, among: &[usize]) -> Result<Option<(usize, f64)>> {
    if b.is_mesh() {
        return Ok(None);
    }
    if !(p.is_finite() && reach.is_finite()) {
        return Err(KernelError::Invalid("circle edge at a point: the point or the reach is not finite".into()));
    }
    let count = b.edge_count();
    let all: Vec<usize> = (0..count).collect();
    let among = if among.is_empty() { &all[..] } else { among };
    let mut best: Option<(usize, f64)> = None;
    for &i in among {
        if i >= count {
            return Err(KernelError::Invalid(format!("circle edge at a point: no edge {i}")));
        }
        let Some(c) = edge_circle(b, i) else { continue };
        let to_centre = p.dist(c.center);
        let d = match crate::edge_closest_point(b, i, p)? {
            Some(on) if on.dist(p) < to_centre => on.dist(p),
            _ => to_centre,
        };
        if d <= reach && best.is_none_or(|(_, x)| d < x) {
            best = Some((i, d));
        }
    }
    Ok(best)
}

/// Edge `edge`'s circle ([`edge_circle`]) with its axis pointing out of the body: the way the
/// outward normals of the faces along the edge, at its middle, lean along the circle's axis
/// (main's `circle_edge::axis_out_of_material`): out of a hole's or a boss's cap. `None` for an
/// edge that is no circle, for a circle between faces that lean neither way along its axis (two
/// walls) and for a mesh body.
///
/// # Errors
/// An index past the edges; the kernel's error.
pub fn rim_circle(b: &Body, edge: usize) -> Result<Option<RimCircle>> {
    /// How far the summed normals must lean along the axis, beyond the bodies' tolerance (the
    /// pin's model tolerance).
    const LEAN: f64 = 1e-7;
    if b.is_mesh() {
        return Ok(None);
    }
    let id = b.edge_id(edge)?;
    let Some(c) = edge_circle(b, edge) else { return Ok(None) };
    let Some(mid) = crate::edge_middle(b, edge)? else { return Ok(None) };
    let brep = b.scx()?;
    let Some(e) = brep.edge(id) else { return Ok(None) };
    let mut faces: Vec<usize> = e.fins().filter_map(|fin| b.face_index(fin.face)).collect();
    faces.sort_unstable();
    faces.dedup();
    let axis = Vec3::from(c.axis);
    let mut lean = 0.0;
    for f in faces {
        let Some(n) = b.face_normal_at(f, mid)? else { continue };
        lean += n.dot(axis);
    }
    let bound = LEAN + b.tolerance();
    if !lean.is_finite() {
        return Err(KernelError::Failed("a rim's circle: a face normal along the edge is not finite".into()));
    }
    let out = if lean > bound {
        c.axis
    } else if lean < -bound {
        -c.axis
    } else {
        return Ok(None);
    };
    Ok(Some(RimCircle { center: c.center, axis: out, radius: c.radius }))
}

/// The circle through evenly spaced samples of a curve (first to last), if they all lie on one.
fn circle_through(s: &[Vec3], tol: f64) -> Option<EdgeCircle> {
    let (start, end) = (*s.first()?, *s.last()?);
    let closed = start.dist(end) <= tol;
    // Three well-spread samples: a quarter, half and three quarters for a closed curve.
    let n = s.len().checked_sub(1)?;
    let (a, b, c) = if closed { (*s.get(n / 4)?, *s.get(n / 2)?, *s.get(3 * n / 4)?) } else { (start, *s.get(n / 2)?, end) };
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    if !(w.len2() > u.len2() * v.len2() * 1e-16) {
        return None;
    }
    let center = a + (v * u.len2() - u * v.len2()).cross(w) * (1.0 / (2.0 * w.len2()));
    let axis = w.unit()?;
    let radius = center.dist(a);
    if !(radius.is_finite() && radius > tol) || s.iter().any(|p| (p.dist(center) - radius).abs() > tol || (*p - center).dot(axis).abs() > tol) {
        return None;
    }
    let x = (start - center).normalized()?;
    let y = axis.cross(x);
    let turn = |p: Vec3| {
        let d = p - center;
        let t = d.dot(y).det_atan2(d.dot(x));
        if t < 0.0 { t + std::f64::consts::TAU } else { t }
    };
    // Accumulate the turn sample to sample so the span is right whichever way the curve runs.
    let mut angle = 0.0;
    let mut last = 0.0;
    for p in s.iter().skip(1) {
        let t = turn(*p);
        let mut d = t - last;
        if d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        } else if d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        angle += d;
        last = t;
    }
    let (axis, angle) = if angle < 0.0 { (-axis, -angle) } else { (axis, angle) };
    let angle = if closed { std::f64::consts::TAU } else { angle.min(std::f64::consts::TAU) };
    Some(EdgeCircle { center, axis, radius, start, end, angle })
}

impl FaceSurface {
    /// Whether this is a lemon: a torus whose ring radius is negative, the side of a turned barrel
    /// (#34092). Such a face had no analytic surface before it was read as a torus, so a feature
    /// that takes another path on an analytic face asks this to keep the path it took then: what
    /// it builds on that face, and what it refuses, stay as they were.
    #[must_use]
    pub fn is_lemon(&self) -> bool {
        matches!(*self, FaceSurface::Torus { major, .. } if major < 0.0)
    }

    /// The point of the whole surface (not only of its face) nearest `p`. `None` where every
    /// point of a ring is as near (on a cylinder's or cone's axis, at a sphere's or torus's
    /// centre), and for a point that is not finite. On a torus, the point of the tube's circle
    /// about the ring point on the side of the axis its signed ring radius names
    /// ([`FaceSurface::Torus`]): a lemon's own sheet, never the torus's outer one.
    pub fn nearest(&self, p: Vec3) -> Option<Vec3> {
        if !p.is_finite() {
            return None;
        }
        match *self {
            FaceSurface::Plane { normal, point } => Some(p - normal * (p - point).dot(normal)),
            FaceSurface::Cylinder { origin, axis, radius } => {
                let w = p - origin;
                let along = axis * w.dot(axis);
                Some(origin + along + (w - along).normalized()? * radius)
            }
            FaceSurface::Cone { apex, axis, half_angle } => {
                let w = p - apex;
                let out = (w - axis * w.dot(axis)).normalized()?;
                // The cone's line through the apex that p is nearest, in the plane of the axis and p.
                let line = axis * half_angle.det_cos() + out * half_angle.det_sin();
                Some(apex + line * w.dot(line).max(0.0))
            }
            FaceSurface::Sphere { center, radius } => Some(center + (p - center).normalized()? * radius),
            FaceSurface::Torus { center, axis, major, minor } => {
                let w = p - center;
                let tube = center + (w - axis * w.dot(axis)).normalized()? * major;
                Some(tube + (p - tube).normalized()? * minor)
            }
        }
    }
}

/// The levels along `plane`'s normal where the line through each of `points` (in the plane) along
/// it meets `surface` carried on without end (a torus: the span of its bounding sphere, which
/// holds every meeting): where an extrusion over those points must run to reach it
/// ([`scx_surface::extended_levels::extended_levels`]). Empty for a plane that spans none.
#[must_use]
pub fn extended_levels(surface: &FaceSurface, plane: &solidcraft_values::Plane, points: &[Vec3]) -> Vec<f64> {
    if let FaceSurface::Torus { center, major, minor, .. } = *surface {
        return match (frame_of(plane), points.is_empty()) {
            (Some(frame), false) => scx_surface::extended_levels::torus_span(p3(center), major, minor, &frame).to_vec(),
            _ => Vec::new(),
        };
    }
    carried_levels(surface, plane, points)
}

/// Where the line through each of `points` along `plane`'s normal truly meets `surface` carried on
/// without end: as [`extended_levels`], and for a torus the meetings with its tube (up to four a
/// line) in place of its bounding span. Empty for a plane that spans none.
#[must_use]
pub fn meeting_levels(surface: &FaceSurface, plane: &solidcraft_values::Plane, points: &[Vec3]) -> Vec<f64> {
    carried_levels(surface, plane, points)
}

/// [`meeting_levels`] for the single line through `on` along `dir`: the levels along `dir`, from
/// `on`, where it truly meets `surface` carried on without end. `None` for a `dir` that is no
/// direction (zero, or not finite).
#[must_use]
pub fn meeting_levels_on_axis(surface: &FaceSurface, on: Vec3, dir: Vec3) -> Option<Vec<f64>> {
    let plane = solidcraft_values::Plane::from_normal(on, dir)?;
    Some(meeting_levels(surface, &plane, &[on]))
}

/// Points sampled on each bounding edge by [`faces_about_axis`], ends included.
const SPREAD_EDGE_POINTS: usize = 96;
/// The lattice of surface parameters [`faces_about_axis`] samples, a side.
const SPREAD_GRID: usize = 12;

/// How faces `faces` of `b` lie about the line through `on` along `dir`
/// ([`scx_surface::spread_about_axis`]: their least and greatest distance from it, the widest
/// turn about it they leave empty, and the most their normal leans along it) over points of
/// their bounding edges and of their surfaces at a lattice of parameters, with the surfaces'
/// normals there, those on the trimmed faces. Sampled, so a face that reaches nearer or farther
/// between samples is not seen.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body, a face that is not there, and an axis that is not
/// finite or of no length.
pub fn faces_about_axis(b: &Body, faces: &[usize], on: Vec3, dir: Vec3) -> Result<AxisSpread> {
    let fail = |why: &str| KernelError::Failed(format!("faces about an axis: {why}"));
    if b.is_mesh() {
        return Err(fail("a mesh body"));
    }
    let brep = b.scx()?;
    let tol = brep.resolution().zone().mm();
    let (mut points, mut normals) = (Vec::new(), Vec::new());
    for &face in faces {
        let f = b.face_id(face).ok().and_then(|id| brep.face(id)).ok_or_else(|| fail("no such face"))?;
        let mut seen = Vec::new();
        for u in f.uses() {
            let edge = u.edge();
            if seen.contains(&edge.id()) {
                continue;
            }
            seen.push(edge.id());
            let EdgeShape::Curve { curve, interval } = edge.shape() else {
                points.push(edge.start().point());
                continue;
            };
            let (t0, t1) = (interval.min(), interval.max());
            for i in 0..=SPREAD_EDGE_POINTS {
                points.push(curve.point(t0 + (t1 - t0) * i as f64 / SPREAD_EDGE_POINTS as f64));
            }
        }
        let surface = f.surface();
        let Some(uv) = f.uv_box() else {
            continue;
        };
        let (u0, u1, v0, v1) = (uv.x_min(), uv.x_max(), uv.y_min(), uv.y_max());
        if ![u0, u1, v0, v1].iter().all(|x| x.is_finite()) {
            continue;
        }
        let at = |lo: f64, hi: f64, i: usize| lo + (hi - lo) * i as f64 / SPREAD_GRID as f64;
        for i in 0..=SPREAD_GRID {
            for j in 0..=SPREAD_GRID {
                let q = Point2::new(at(u0, u1, i), at(v0, v1, j));
                let p = surface.point(q);
                if let Some(p) = b.point_lies_on_face(face, of_p(p), tol)? {
                    points.push(p3(p));
                    if let Some(n) = surface.normal(q, [Approach::Above, Approach::Above]) {
                        normals.push(n.as_vec());
                    }
                }
            }
        }
    }
    let axis = xv(dir).normalized().ok_or_else(|| fail("an axis of no length"))?;
    scx_surface::spread_about_axis(p3(on), axis, &points, &normals).ok_or_else(|| fail("an axis or point that is not usable"))
}

/// `count` points `radius` from the line through `on` along `dir`, at `level` along it from
/// `on`, evenly round it ([`scx_surface::points_round_axis`]): where to probe the material round
/// a hole. `None` for a number that is not finite or a `dir` of no length.
#[must_use]
pub fn points_round_axis(on: Vec3, dir: Vec3, level: f64, radius: f64, count: usize) -> Option<Vec<Vec3>> {
    let axis = xv(dir).normalized()?;
    let points = scx_surface::points_round_axis(p3(on), axis, level, radius, count)?;
    Some(points.into_iter().map(of_p).collect())
}

/// The levels where the lines meet `surface` ([`scx_surface::extended_levels::extended_levels`]);
/// a torus gives its true meetings.
fn carried_levels(surface: &FaceSurface, plane: &solidcraft_values::Plane, points: &[Vec3]) -> Vec<f64> {
    let Some(frame) = frame_of(plane) else {
        return Vec::new();
    };
    let Some(analytic) = analytic_of(surface) else {
        return Vec::new();
    };
    let points: Vec<Point3> = points.iter().map(|p| p3(*p)).collect();
    scx_surface::extended_levels::extended_levels(&analytic, &frame, &points)
}

/// `s` as scx's analytic view.
fn analytic_of(s: &FaceSurface) -> Option<Analytic> {
    let unit = |u: UnitVec3| xv(u.vec()).normalized();
    Some(match *s {
        FaceSurface::Plane { normal, point } => Analytic::Plane { point: p3(point), normal: unit(normal)? },
        FaceSurface::Cylinder { origin, axis, radius } => Analytic::Cylinder { origin: p3(origin), axis: unit(axis)?, radius },
        FaceSurface::Cone { apex, axis, half_angle } => Analytic::Cone { apex: p3(apex), axis: unit(axis)?, half_angle },
        FaceSurface::Sphere { center, radius } => Analytic::Sphere { centre: p3(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => Analytic::Torus { centre: p3(center), axis: unit(axis)?, major, minor },
    })
}

/// The axes of the cylinders, cones and tori Offset Face ran on or cut shorter beside the faces it moved
/// to make `b`, each a point on the axis and its unit direction (a bent sheet's end moved across its bends).
/// None for a body another operation made since, and for a body read from a file. A sphere has no
/// axis of its own, so it is not told of.
#[must_use]
pub fn extended_rounds(b: &Body) -> &[([f64; 3], [f64; 3])] {
    b.rounds_extended()
}

/// The axes ([`extended_rounds`]) of the round faces beside the faces `chosen` of `before` that are
/// larger or smaller in `after`, the body Offset Face made of it: the move ran them on or cut them
/// shorter (a bent sheet's end moved out or in). None where `after` has no history to find them by.
///
/// # Errors
/// scx's failure to measure a face.
pub(crate) fn rounds_resized(before: &Body, chosen: &[usize], after: &Body) -> Result<Vec<([f64; 3], [f64; 3])>> {
    use crate::history::FaceOrigin;
    let Some(history) = after.history() else { return Ok(Vec::new()) };
    let beside: std::collections::BTreeSet<usize> = chosen.iter().flat_map(|&f| face_neighbours(before, f)).filter(|f| !chosen.contains(f)).collect();
    let mut out = Vec::new();
    for face in beside {
        let (at, axis) = match face_surface(before, face) {
            Some(
                FaceSurface::Cylinder { origin: at, axis, .. }
                | FaceSurface::Cone { apex: at, axis, .. }
                | FaceSurface::Torus { center: at, axis, .. },
            ) => (at, axis.vec()),
            _ => continue,
        };
        let Some(was) = before.face_area(face)? else { continue };
        let mut now = 0.0;
        for (f, made) in history.faces.iter().enumerate() {
            if made.origins.contains(&FaceOrigin::Face { operand: 0, face }) {
                now += after.face_area(f)?.unwrap_or(0.0);
            }
        }
        // (each area is measured to a relative accuracy far under this)
        if (now - was).abs() > was * 1e-6 {
            out.push((at.into(), axis.into()));
        }
    }
    Ok(out)
}

/// What a terminal face is ([`terminals`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    /// Every boundary edge convex: the end of something that stands out.
    Tip,
    /// Every boundary edge concave: the floor of something cut in.
    Floor,
}

/// A terminal face of a body ([`terminals`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    /// The face, by its index in the body's face order.
    pub face: usize,
    /// Tip or floor.
    pub kind: TerminalKind,
    /// The centroid of the face's area: its centre. On an L-shaped or ring-shaped face it can lie
    /// outside the face.
    pub centroid: [f64; 3],
    /// A point inside the face, anywhere in it: often near an edge.
    pub point: [f64; 3],
    /// The face's outward unit normal at `point`.
    pub normal: [f64; 3],
    /// The face's area, mm².
    pub area: f64,
}

/// The terminal faces of `b` no larger than `max_area` (mm²), in face order: the small flat faces
/// where a wire, a plug or a probe meets a part (main's #32651). A plane face every boundary edge of
/// which is convex is a tip, one every edge of which is concave a floor; scx proves each edge's side
/// over its whole length ([`crate::Query::sharp_edge_side`]). A face with a tangent edge, one that
/// changes side, or one that cannot be read is neither, and is left out, as is a face scx cannot
/// measure.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body or a `max_area` that is not finite or is negative;
/// [`KernelError::Stopped`] for a cancel.
pub fn terminals(b: &Body, max_area: f64) -> Result<Vec<Terminal>> {
    if !max_area.is_finite() || max_area < 0.0 {
        return Err(KernelError::Failed(format!("terminals: the largest area must be a number of mm² from 0, not {max_area}")));
    }
    if b.is_mesh() {
        return Err(KernelError::Failed("terminals: a mesh body has no exact faces".into()));
    }
    // The angle from tangent past which an edge has a side.
    const SHARP: f64 = 1e-3;
    let query = crate::route::query::Query::of(b);
    let mut out = Vec::new();
    for face in 0..b.face_count() {
        if crate::watch::stopped() {
            break;
        }
        if !matches!(face_surface(b, face), Some(FaceSurface::Plane { .. })) {
            continue;
        }
        let Ok(Some(area)) = b.face_area(face) else { continue };
        if area > max_area {
            continue;
        }
        let edges = face_edge_indices(b, face);
        let mut sides = edges.iter().map(|&e| query.sharp_edge_side(e, SHARP, 0.0));
        let Some(Some(convex)) = sides.next() else { continue };
        if !sides.all(|s| s == Some(convex)) {
            continue;
        }
        let Ok(Some((area, centroid))) = b.face_centroid(face) else { continue };
        let Ok(point) = b.point_inside_face(face) else { continue };
        let Ok(Some(normal)) = b.face_normal_at(face, point) else { continue };
        out.push(Terminal {
            face,
            kind: if convex { TerminalKind::Tip } else { TerminalKind::Floor },
            centroid: centroid.into(),
            point: point.into(),
            normal: normal.into(),
            area,
        });
    }
    // (a stop in the middle of a face reads as a face that cannot be measured)
    if crate::watch::stopped() {
        return Err(KernelError::Stopped("terminals cancelled".into()));
    }
    Ok(out)
}

/// How many faces of `b` hold their surface by its definition as a sweep: a modelled thread's
/// flanks, and the exact offsets Offset Face makes of them (#14683), scx's procedural sweeps
/// and normal offsets of them ([`sweep_faces`]). Zero for a mesh body.
#[must_use]
pub fn sweep_face_count(b: &Body) -> usize {
    sweep_faces(b).len()
}

/// The faces of `b` (by index) that hold their surface by its definition as a sweep (main: the
/// record's `Surface::Sweep`): scx's procedural sweep, or a normal offset of one (main keeps the
/// offset in the sweep's definition). None for a mesh body.
#[must_use]
pub fn sweep_faces(b: &Body) -> Vec<usize> {
    (0..b.face_count()).filter(|&f| b.face_exact(f).is_some_and(|s| held_as_sweep(&s))).collect()
}

/// The faces of `b` (by index) that hold their surface as an exact offset of a sweep (main: a
/// `Surface::Sweep` with a normal offset, Offset Face's exact move of a thread's flank, #14683):
/// scx's procedural normal offset of a sweep ([`sweep_faces`]).
#[must_use]
pub fn offset_sweep_faces(b: &Body) -> Vec<usize> {
    let offset_of_sweep = |s: &scx_surface::Surface| match s {
        scx_surface::Surface::Procedural(p) => matches!(p.definition(), scx_surface::Definition::Offset(o) if held_as_sweep(o.base())),
        _ => false,
    };
    (0..b.face_count()).filter(|&f| b.face_exact(f).is_some_and(|s| offset_of_sweep(&s))).collect()
}

/// Whether `s` is held by its definition as a sweep: scx's procedural sweep, or a normal offset
/// of one.
fn held_as_sweep(s: &scx_surface::Surface) -> bool {
    match s {
        scx_surface::Surface::Procedural(p) => match p.definition() {
            scx_surface::Definition::Sweep(_) => true,
            scx_surface::Definition::Offset(o) => held_as_sweep(o.base()),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #38605: a section with a round of radius 20 (its centre at y = z = 20 of the section's
    /// plane, the YZ plane) is swept 30 along X, round a 3 degree bend of radius 40 about the
    /// line through (30, 0, 40) along -Y, and 20 on. The round's face in the bend is a spline.
    ///
    /// Turned with the bend, the round is the section's arc turned about the bend's axis: the
    /// torus about the line through (30, 20, 40) along Y, its ring the round's centre 40 - 20 =
    /// 20 from the axis and its tube 20.
    ///
    /// Kept parallel, the section's circle stays in planes square to X, and these are not the
    /// planes through the axis: it is no torus. Its circles are all of radius 20 and their
    /// centres run on the circle of radius 40 about (30, 20, 60), which read it as that torus
    /// before. The section's point (y, z) = (20, 0) at the bend's end is
    /// (30 + 40 sin 3°, 20, 40 - 40 cos 3°), √((40 sin 3°)² + (20 + 40 cos 3°)²) = 59.98172 from
    /// that torus's axis in its ring's plane: 0.0183 inside its tube.
    #[test]
    fn a_round_swept_along_a_bend_is_a_torus_only_turned_with_the_bend() {
        use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
        let r = 20.0;
        // anticlockwise: round the 2 mm frame, then back up the round from (20, 0) to (0, 20)
        let segs = vec![
            Seg2::Line { a: Vec2::new(0.0, r), b: Vec2::new(-2.0, r) },
            Seg2::Line { a: Vec2::new(-2.0, r), b: Vec2::new(-2.0, -2.0) },
            Seg2::Line { a: Vec2::new(-2.0, -2.0), b: Vec2::new(r, -2.0) },
            Seg2::Line { a: Vec2::new(r, -2.0), b: Vec2::new(r, 0.0) },
            Seg2::Arc { center: Vec2::new(r, r), radius: r, start: 1.5 * std::f64::consts::PI, sweep: -std::f64::consts::FRAC_PI_2 },
        ];
        let section = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let across_start = Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let (bend, centre) = (3.0_f64.to_radians(), Vec3::new(30.0, 0.0, 40.0));
        let end = centre + Vec3::new(40.0 * bend.det_sin(), 0.0, -40.0 * bend.det_cos());
        let path = [
            crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(30.0, 0.0, 0.0) },
            crate::PathSeg::Arc { a: Vec3::new(30.0, 0.0, 0.0), center: centre, axis: Vec3::new(0.0, -1.0, 0.0), angle: bend },
            crate::PathSeg::Line { a: end, b: end + Vec3::new(bend.det_cos(), 0.0, bend.det_sin()) * 20.0 },
        ];
        let tori = |orientation| {
            let options = crate::SweepControl { orientation, ..crate::SweepControl::default() };
            let body = crate::sweep_with(&across_start, &section, &path, &options).unwrap();
            (0..body.face_count()).filter_map(|f| face_surface(&body, f)).filter(|s| matches!(s, FaceSurface::Torus { .. })).collect::<Vec<_>>()
        };
        let parallel = tori(crate::SweepOrientation::Parallel);
        assert!(parallel.is_empty(), "a round kept parallel round a bend is no torus: {parallel:?}");
        let turned = tori(crate::SweepOrientation::Perpendicular);
        let [FaceSurface::Torus { center, axis, major, minor }] = turned[..] else { panic!("one torus turned with the bend: {turned:?}") };
        assert!((major - 20.0).abs() < 1e-9 && (minor - 20.0).abs() < 1e-9, "{major} {minor}");
        assert!(
            center.dist(Vec3::new(30.0, 20.0, 40.0)) < 1e-9 && axis.vec().dot(Vec3::new(0.0, 1.0, 0.0)).abs() > 1.0 - 1e-12,
            "{center:?} {axis:?}"
        );
    }

    /// The wall of `tests/step-regressions/swept_tube_last_wall.step` is a circle of radius 5 swept
    /// along a 38-point 3D spline (#21379), a tube about a spine that is no circle: no torus. The
    /// sampled fit this replaced read its iso-circles' centres as a ring of 6.8e6 mm and named it
    /// a torus. The kernel fits about the axis the wall's normals meet, the tube's own: no torus
    /// about it holds the wall within the zone tolerance, so it is a spline, and its two caps
    /// planes.
    #[test]
    fn a_tube_swept_along_a_nearly_straight_spline_is_no_torus() {
        let imp = crate::step_import(include_str!("../../../tests/step-regressions/swept_tube_last_wall.step")).unwrap();
        let body = &imp.bodies[0].body;
        let kinds: Vec<FaceSurfaceKind> = (0..body.face_count()).map(|f| face_surface_kind(body, f)).collect();
        let splines = kinds.iter().filter(|k| **k == FaceSurfaceKind::Spline).count();
        let planes = kinds.iter().filter(|k| matches!(k, FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }))).count();
        assert_eq!((kinds.len(), splines, planes), (3, 1, 2), "{kinds:?}");
    }

    /// #34092: only a torus whose ring radius is negative is a lemon; a torus with a positive ring
    /// radius and every other surface is not.
    #[test]
    fn only_a_torus_with_a_negative_ring_radius_is_a_lemon() {
        let (z, x) = (UnitVec3::Z, UnitVec3::X);
        let torus = |major: f64| FaceSurface::Torus { center: Vec3::ZERO, axis: z, major, minor: 24.0 };
        assert!(torus(-10.0).is_lemon());
        assert!(!torus(10.0).is_lemon() && !torus(0.0).is_lemon());
        for s in [
            FaceSurface::Plane { normal: z, point: Vec3::ZERO },
            FaceSurface::Cylinder { origin: Vec3::ZERO, axis: z, radius: 5.0 },
            FaceSurface::Cone { apex: Vec3::ZERO, axis: x, half_angle: 0.3 },
            FaceSurface::Sphere { center: Vec3::ZERO, radius: 5.0 },
        ] {
            assert!(!s.is_lemon(), "{s:?}");
        }
    }

    fn near(a: Option<Vec3>, b: Vec3) -> bool {
        a.is_some_and(|a| a.dist(b) < 1e-12)
    }

    /// Each surface's nearest point, worked out by hand.
    #[test]
    fn the_nearest_point_of_each_surface() {
        let plane = FaceSurface::Plane { normal: UnitVec3::Z, point: Vec3::new(0.0, 0.0, 4.0) };
        assert!(near(plane.nearest(Vec3::new(3.0, 5.0, 9.0)), Vec3::new(3.0, 5.0, 4.0)));
        // A cylinder of radius 5 about the line x = 1, y = 2: (7, 10, 3) is 10 from it along (3, 4)/5.
        let cylinder = FaceSurface::Cylinder { origin: Vec3::new(1.0, 2.0, 0.0), axis: UnitVec3::Z, radius: 5.0 };
        assert!(near(cylinder.nearest(Vec3::new(7.0, 10.0, 3.0)), Vec3::new(4.0, 6.0, 3.0)));
        assert!(cylinder.nearest(Vec3::new(1.0, 2.0, 3.0)).is_none(), "on the axis every direction is as near");
        let sphere = FaceSurface::Sphere { center: Vec3::new(1.0, 2.0, 3.0), radius: 5.0 };
        assert!(near(sphere.nearest(Vec3::new(1.0, 2.0, 13.0)), Vec3::new(1.0, 2.0, 8.0)));
        // A torus of ring radius 10 and tube radius 2 about Z: (14, 0, 0) is 2 beyond the tube's outside.
        let torus = FaceSurface::Torus { center: Vec3::ZERO, axis: UnitVec3::Z, major: 10.0, minor: 2.0 };
        assert!(near(torus.nearest(Vec3::new(14.0, 0.0, 0.0)), Vec3::new(12.0, 0.0, 0.0)));
        // A cone of half-angle 45 degrees: (2, 0, 0) is √2 along its line (1, 0, 1)/√2.
        let cone = FaceSurface::Cone { apex: Vec3::ZERO, axis: UnitVec3::Z, half_angle: std::f64::consts::FRAC_PI_4 };
        assert!(cone.nearest(Vec3::new(2.0, 0.0, 0.0)).is_some_and(|q| q.dist(Vec3::new(1.0, 0.0, 1.0)) < 1e-12));
        assert!(plane.nearest(Vec3::new(f64::NAN, 0.0, 0.0)).is_none());
    }

    /// A cylinder's side lies at its radius from its axis and right round it; its end cap reaches
    /// in to the axis.
    #[test]
    fn a_cylinders_faces_about_its_axis() {
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let kinds: Vec<_> = (0..cyl.face_count()).map(|i| face_surface(&cyl, i)).collect();
        let side = kinds.iter().position(|k| matches!(k, Some(FaceSurface::Cylinder { .. }))).unwrap();
        let cap = kinds.iter().position(|k| matches!(k, Some(FaceSurface::Plane { .. }))).unwrap();
        let s = faces_about_axis(&cyl, &[side], Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 2.0)).unwrap();
        assert!((s.near - 5.0).abs() < 1e-9 && (s.far - 5.0).abs() < 1e-9 && s.gap < 0.2, "{s:?}");
        let s = faces_about_axis(&cyl, &[cap], Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        assert!(s.near < 1.0 && (s.far - 5.0).abs() < 1e-9, "{s:?}");
        // The side's normal is square to the axis: it does not lean along it.
        assert!(faces_about_axis(&cyl, &[side], Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)).unwrap().lean < 1e-9);
        // About a line 10 off the axis, the side is seen from one side only (to within the
        // samples' spacing: its nearest and farthest points fall between them).
        let s = faces_about_axis(&cyl, &[side], Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        assert!((s.near - 5.0).abs() < 0.02 && (s.far - 15.0).abs() < 0.02 && s.gap > 4.0, "{s:?}");
    }

    /// Two like through holes of a plate are one group, a bigger one its own.
    #[test]
    fn a_plate_s_like_holes_are_one_group() {
        let mut plate = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 6.0)).unwrap();
        for (x, r) in [(8.0, 2.0), (20.0, 3.0), (32.0, 2.0)] {
            let tool = crate::cylinder(Vec3::new(x, 10.0, -1.0), Vec3::new(0.0, 0.0, 1.0), r, 8.0).unwrap();
            plate = crate::boolean(&plate, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        }
        let groups = like_features(&plate).unwrap();
        let mut counts: Vec<_> = groups.iter().map(|g| (g.len(), (g[0].radius * 1e3).round() as i64, g[0].inward)).collect();
        counts.sort_unstable();
        assert_eq!(counts, [(1, 3000, true), (2, 2000, true)]);
    }

    /// #11876: A constant-radius fillet (held as a NURBS surface) is recognized as a
    /// torus by face_surface so Quick Measure and Measure report its radius and diameter.
    #[test]
    fn a_fillet_face_is_recognized_as_a_torus() {
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let rounded = crate::fillet(&cyl, &[Vec3::new(5.0, 0.0, 10.0)], 2.0).unwrap();
        let tori: Vec<_> = (0..rounded.face_count())
            .filter_map(|i| match face_surface(&rounded, i) {
                Some(FaceSurface::Torus { major, minor, .. }) => Some((major, minor)),
                _ => None,
            })
            .collect();
        assert_eq!(tori.len(), 1, "found: {tori:?}");
        assert!((tori[0].0 - 3.0).abs() < 1e-3, "major radius: {:?}", tori[0].0);
        assert!((tori[0].1 - 2.0).abs() < 1e-3, "minor radius: {:?}", tori[0].1);
    }

    /// #24340: a cylinder's faces are one cylinder of its radius and two planes; a face past the
    /// body's is `Other`, not a refusal.
    #[test]
    fn face_surface_kind_names_a_cylinders_faces() {
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let kinds: Vec<FaceSurfaceKind> = (0..cyl.face_count()).map(|i| face_surface_kind(&cyl, i)).collect();
        let planes = kinds.iter().filter(|k| matches!(k, FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }))).count();
        let radii: Vec<f64> = kinds
            .iter()
            .filter_map(|k| match k {
                FaceSurfaceKind::Analytic(FaceSurface::Cylinder { radius, .. }) => Some(*radius),
                _ => None,
            })
            .collect();
        assert_eq!((planes, radii, kinds.len()), (2, vec![5.0], 3), "{kinds:?}");
        assert_eq!(face_surface_kind(&cyl, cyl.face_count()), FaceSurfaceKind::Other);
    }

    /// #24340: with no analytic surface found, a face held as a NURBS surface is `Spline` (a flat
    /// one too: the kind it is held as is read, not its shape); a mesh body's face and an index
    /// past the faces are `Other`.
    #[test]
    fn a_face_with_no_analytic_surface_is_spline_only_when_held_as_one() {
        use solidcraft_geom::bspline::NurbsSurface as GeomNurbs;
        let knots = || [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let flat = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
        let bent = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 1.0)];
        for (name, points, weights) in [("flat", flat, [1.0; 4]), ("bent", bent, [1.0; 4]), ("rational", bent, [1.0, 2.0, 1.0, 1.0])] {
            let surface = GeomNurbs::new([1, 1], knots(), &points, &weights).unwrap();
            let sheet = crate::tspline::nurbs_sheet(&surface).unwrap();
            assert_eq!(face_surface_kind(&sheet, 0), FaceSurfaceKind::Spline, "{name}");
            assert_eq!(face_label(&sheet, 0), FaceLabel::Spline, "{name}");
            assert_eq!(face_surface_kind(&sheet, 1), FaceSurfaceKind::Other, "{name}: past the faces");
        }
    }

    /// #24340: an analytic surface with a number that is not finite or out of range is `Other`,
    /// so a reply never writes `null` for one of its numbers: a cone of half-angle 0 (its apex
    /// at infinity) or of a right angle, a sphere of radius 0, a torus of minor radius -1, a
    /// cylinder whose origin is not finite. The same surfaces with good numbers are analytic.
    #[test]
    fn an_analytic_surface_with_a_bad_number_is_other() {
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let kind = |s: FaceSurface| FaceSurfaceKind::of_found(&cyl, 0, Some(s));
        let cone = |apex: Vec3, half_angle: f64| FaceSurface::Cone { apex, axis: UnitVec3::Z, half_angle };
        let good = [
            cone(Vec3::new(0.0, 0.0, 15.0), 0.5),
            FaceSurface::Sphere { center: Vec3::ZERO, radius: 2.0 },
            FaceSurface::Torus { center: Vec3::ZERO, axis: UnitVec3::Z, major: 10.0, minor: 2.0 },
            FaceSurface::Cylinder { origin: Vec3::ZERO, axis: UnitVec3::Z, radius: 4.0 },
        ];
        for s in good {
            assert_eq!(kind(s), FaceSurfaceKind::Analytic(s));
        }
        let bad = [
            cone(Vec3::new(0.0, 0.0, f64::INFINITY), 0.0),
            cone(Vec3::ZERO, 0.0),
            cone(Vec3::ZERO, std::f64::consts::FRAC_PI_2),
            FaceSurface::Sphere { center: Vec3::ZERO, radius: 0.0 },
            FaceSurface::Torus { center: Vec3::ZERO, axis: UnitVec3::Z, major: 10.0, minor: -1.0 },
            FaceSurface::Cylinder { origin: Vec3::new(f64::NAN, 0.0, 0.0), axis: UnitVec3::Z, radius: 4.0 },
        ];
        for s in bad {
            assert_eq!(kind(s), FaceSurfaceKind::Other, "{s:?}");
        }
    }

    /// A 2 × 2 bilinear net on the knots `u`, rational with `weights`.
    fn net(u: [f64; 4], points: [[f64; 3]; 4], weights: Option<[f64; 4]>) -> XSurface {
        let kv = |k: [f64; 4]| scx_nurbs::KnotVector::new(1, k.to_vec()).unwrap();
        let points = scx_nurbs_surface::Net::new(2, 2, points.to_vec()).unwrap();
        let weights = weights.map(|w| scx_nurbs_surface::Net::new(2, 2, w.to_vec()).unwrap());
        XSurface::Nurbs(std::sync::Arc::new(NurbsSurface::new(kv(u), kv([0.0, 0.0, 1.0, 1.0]), points, weights).unwrap()))
    }

    #[test]
    fn same_record_surface_accepts_spline_rounding_and_rejects_shifted_spline() {
        let k = [0.0, 0.0, 1.0, 1.0];
        let base = net(k, [[-1200.0, 0.0, 0.0], [-1200.0, -2.0, 0.0], [-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]], None);
        let rounded =
            net(k, [[-1200.0, 1.776e-15, 0.0], [-1200.0, -2.0 + 1.776e-15, 0.0], [-1204.0, -4.0, 3.0 - 1.776e-15], [-1202.0, -4.0, 3.0]], None);
        let shifted = net(k, [[-1200.0, 1e-3, 0.0], [-1200.0, -2.0, 0.0], [-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]], None);
        let diff_knots = net([0.0, 0.0, 2.0, 2.0], [[-1200.0, 0.0, 0.0], [-1200.0, -2.0, 0.0], [-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]], None);
        assert!(same_record_surface(&base, &rounded, 1e-6));
        assert!(same_record_surface(&rounded, &base, 1e-6));
        assert!(!same_record_surface(&base, &rounded, 0.0));
        assert!(!same_record_surface(&base, &shifted, 1e-6));
        assert!(!same_record_surface(&base, &diff_knots, 1e-6));
        assert!(!same_record_surface(&base, &base, -1.0));
        assert!(!same_record_surface(&base, &base, f64::NAN));

        let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let rat_a = net(k, pts, Some([1.0, 2.0, 1.0, 2.0]));
        let rat_rounded = net(k, [[0.0, 1e-15, 0.0], [1.0 + 1e-15, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]], Some([1.0, 2.0, 1.0, 2.0]));
        let rat_diff_weight = net(k, pts, Some([1.0, 1.0, 1.0, 2.0]));
        assert!(same_record_surface(&rat_a, &rat_rounded, 1e-6));
        assert!(!same_record_surface(&rat_a, &rat_diff_weight, 1e-6));
    }

    /// A tube turned a whole turn about the line through `(0, axis_y)` along x, from its section
    /// (x along the axis, y radial) in the XY plane.
    fn tube(corners: &[(f64, f64)], axis_y: f64) -> Body {
        use solidcraft_values::{Loop2, Plane, Region2, Vec2};
        let pts: Vec<Vec2> = corners.iter().map(|&(x, y)| Vec2::new(x, y + axis_y)).collect();
        let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
        let mut made = crate::revolve(&Plane::XY, &[region], Vec2::new(0.0, axis_y), Vec2::new(1.0, 0.0), std::f64::consts::TAU).unwrap();
        assert_eq!(made.len(), 1);
        made.remove(0)
    }

    /// Two tubes end to end (bore 40, wall 8): a 60° V, a land 2 and a gap 2, the right tube's
    /// axis `lift` above the left one's.
    fn v_tubes(lift: f64) -> (Body, Body) {
        let o = 6.0 * 30.0_f64.to_radians().det_tan();
        let left = tube(&[(-30.0, 40.0), (-1.0, 40.0), (-1.0, 42.0), (-1.0 - o, 48.0), (-30.0, 48.0)], 0.0);
        let right = tube(&[(1.0, 40.0), (30.0, 40.0), (30.0, 48.0), (1.0 + o, 48.0), (1.0, 42.0)], lift);
        (left, right)
    }

    fn every_face<'a>(bodies: &[&'a Body]) -> Vec<(&'a Body, usize)> {
        bodies.iter().flat_map(|b| (0..b.face_count()).map(move |f| (*b, f))).collect()
    }

    /// Two tubes' cylinders, bevel cones, lands and end planes share the tube's axis; a right
    /// tube 0.01 off it is named; planes alone give none (T49, #18500).
    #[test]
    fn faces_of_two_tubes_share_their_axis() {
        let (left, right) = v_tubes(0.0);
        let faces = every_face(&[&left, &right]);
        match common_axis(&faces).unwrap() {
            CommonAxis::About { origin, axis, .. } => {
                assert!(origin.y.abs() < 1e-9 && origin.z.abs() < 1e-9, "{origin:?}");
                assert!((axis.as_vec().x.abs() - 1.0).abs() < 1e-12, "{axis:?}");
            }
            other => panic!("{other:?}"),
        }
        let (left, right) = v_tubes(0.01);
        let left_faces = left.face_count();
        match common_axis(&every_face(&[&left, &right])).unwrap() {
            CommonAxis::NotAbout { face } => assert!(face >= left_faces, "a right tube's face: {face}"),
            other => panic!("{other:?}"),
        }
        let planes: Vec<(&Body, usize)> =
            every_face(&[&left]).into_iter().filter(|&(b, f)| matches!(face_surface(b, f), Some(FaceSurface::Plane { .. }))).collect();
        assert_eq!(planes.len(), 2, "the land and the far end");
        assert_eq!(common_axis(&planes).unwrap(), CommonAxis::Undetermined);
        assert!(common_axis(&[(&left, 99)]).is_err());
    }

    /// A tube's land (a plane square to its axis) cut by a plane through the axis:
    /// `axial_face_section` leaves planes to its caller, `revolved_face_section` cuts the land
    /// along the line the two planes share (its contract since planes were taken, 511ab09792),
    /// and a plane through the land's own plane gives none.
    #[test]
    fn a_plane_face_square_to_the_axis_is_cut_along_the_shared_line() {
        let (left, _) = v_tubes(0.0);
        let land = (0..left.face_count())
            .find(|&f| matches!(face_surface(&left, f), Some(FaceSurface::Plane { point, normal }) if (point.dot(normal.vec()).abs() - 1.0).abs() < 1e-9))
            .unwrap();
        let plane = solidcraft_values::Plane::XY;
        assert!(axial_face_section(&left, land, &plane).unwrap().is_none());
        let cut = revolved_face_section(&left, land, &plane).unwrap();
        assert!(cut.as_ref().is_some_and(|pieces| !pieces.is_empty()), "{cut:?}");
        let along = solidcraft_values::Plane { origin: Vec3::new(-1.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        assert!(revolved_face_section(&left, land, &along).unwrap().is_none());
    }

    /// A tube's bore cut by a plane through its axis gives two lines along it.
    #[test]
    fn a_bore_gives_its_two_lines() {
        let (left, _) = v_tubes(0.0);
        let bore = (0..left.face_count())
            .find(|&f| matches!(face_surface(&left, f), Some(FaceSurface::Cylinder { radius, .. }) if (radius - 40.0).abs() < 1e-9))
            .unwrap();
        let pieces = revolved_face_section(&left, bore, &solidcraft_values::Plane::XY).unwrap().unwrap();
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        for p in pieces {
            match p {
                AxialPiece::Line { start, end } => {
                    assert!((start.y.abs() - 40.0).abs() < 1e-6 && (end.y.abs() - 40.0).abs() < 1e-6, "{start:?} {end:?}")
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

/// The draft a loft end on the planar face `face` of `b` follows the faces beside it with
/// (#20545): `Some(Some(a))` when they are all straight walls square to it (`a` 0) or all planes
/// and cones about its normal leaning by one angle `a` (radians; positive outward from the face on
/// the way out of the material), the drafted extrusion of its outline that a drafted loft end
/// meets with G1, G2 and G3 exactly; `Some(None)` when they are not, or scx cannot read a wall.
/// scx decides (`scx_bodyq::walls_draft`). `None` when `face` is not a plane (or out of range,
/// or of a mesh body).
pub fn walls_draft_to(b: &Body, face: usize) -> Option<Option<f64>> {
    if b.is_mesh() {
        return None;
    }
    let (brep, id) = (b.scx().ok()?, b.face_id(face).ok()?);
    let (mut budget, stop) = crate::body::work();
    match scx_bodyq::walls_draft(brep, id, &mut budget, &stop) {
        Ok(scx_bodyq::Draft::Along { angle }) => Some(Some(angle)),
        Ok(_) => Some(None),
        Err(scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::WrongSurface { .. } | scx_bodyq::BodyqRefusal::NoEntity { .. })) => None,
        Err(_) => Some(None),
    }
}

/// A whole round hole or boss of a body, as [`like_features`] groups them.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundFeature {
    /// Its faces (the body's face indices), ascending.
    pub faces: Vec<usize>,
    /// Its rims (the body's edge indices), ascending: the circles at its two levels, as many
    /// pieces as they are split into. A seam and an edge between two of its walls are not rims.
    pub rims: Vec<usize>,
    /// The axis point at its lower level along `axis`.
    pub origin: Vec3,
    /// The unit axis.
    pub axis: Vec3,
    /// The radius (its most accurate wall's, the farthest reaching of those).
    pub radius: f64,
    /// The distance between its two levels.
    pub length: f64,
    /// A hole (its walls face the axis) rather than a boss.
    pub inward: bool,
}

/// The whole round holes and bosses of `b`, grouped into like features: the same way, radius and
/// length within the body's tolerance ([`scx_bodyq::like_features`]), wherever they are and
/// whichever way they point. A counterbored hole is two features; a slot's end, a hole cut by a
/// slanted face and one another hole breaks into are none.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body; what scx refuses or cannot decide otherwise.
pub fn like_features(b: &Body) -> Result<Vec<Vec<RoundFeature>>> {
    if b.is_mesh() {
        return Err(KernelError::Failed("like features: a mesh body".into()));
    }
    let (mut budget, stop) = crate::body::work();
    let groups = scx_bodyq::like_features(b.scx()?, &mut budget, &stop).map_err(|e| crate::body::bodyq_error("like features", e))?;
    let topology = b.topology();
    let feature = |f: scx_bodyq::RoundFeature| {
        let index = |id: &_| b.face_index(*id).ok_or_else(|| KernelError::Internal(format!("like features: no index for face {id:?}")));
        // The body's face order need not be the order of scx's ids.
        let mut faces = f.faces.iter().map(index).collect::<Result<Vec<usize>>>()?;
        faces.sort_unstable();
        // The edges its walls use once: a seam is used twice by one wall, and an edge between two
        // of its walls once by each.
        let mut uses: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        for (e, _) in faces.iter().filter_map(|&f| topology.face_edge_loops(f)).flatten().flatten() {
            *uses.entry(e as usize).or_default() += 1;
        }
        let rims = uses.into_iter().filter(|&(_, n)| n == 1).map(|(e, _)| e).collect();
        Ok(RoundFeature {
            faces,
            rims,
            origin: Vec3::new(f.origin.x, f.origin.y, f.origin.z),
            axis: Vec3::new(f.axis.x, f.axis.y, f.axis.z),
            radius: f.radius,
            length: f.length,
            inward: f.inward,
        })
    };
    groups.into_iter().map(|group| group.into_iter().map(feature).collect()).collect()
}
