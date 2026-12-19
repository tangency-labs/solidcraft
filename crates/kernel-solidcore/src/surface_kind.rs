//! What surface a face lies on (plane, cylinder, cone, sphere, torus), for construction
//! geometry: axes through round faces, centres of spheres and tori.

use cad_geom::det::DetMath;

pub use solidcore_ops::axial_section::AxialPiece;
use solidcore_ops::axial_section::Revolved;
use solidcore_ops::eval_surface::ExactSurface as RecordSurfaceEval;
use solidcore_ops::face_surface::{Exact, FaceSurface as ExactSurface};
use solidcore_record::Vec3;
use solidcore_record::brep::blend::{BlendDefinition, ExactClassRecord};
use solidcore_record::brep::{Brep, Curve, Face, Surface};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::HeldSurface;

use crate::offset::{Surf, surf_of};
use crate::{Body, KernelError, Result};

pub use solidcraft_kernel_api::face_surface::FaceSurface;

/// The surface of face `face` (in face order), if it is one of the analytic kinds.
pub fn face_surface(b: &Body, face: usize) -> Option<FaceSurface> {
    if b.is_mesh() {
        return None;
    }
    if let Some(held) = b.held_face_surface(face) {
        return FaceSurface::from_held(held);
    }
    surface_of(b.record(), face).or_else(|| torus_of_face(b, face))
}

/// `s` as a held body's kernel gives it ([`HeldSurface`]), for the loopback kernel.
#[cfg(any(test, feature = "backend-loopback"))]
pub(crate) fn to_held(s: FaceSurface) -> HeldSurface {
    let arr = |v: Vec3| [v.x, v.y, v.z];
    match s {
        FaceSurface::Plane { normal, point } => HeldSurface::Plane { point: arr(point), normal: arr(normal.vec()) },
        FaceSurface::Cylinder { origin, axis, radius } => HeldSurface::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => HeldSurface::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => HeldSurface::Sphere { center: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => HeldSurface::Torus { center: arr(center), axis: arr(axis.vec()), major, minor },
    }
}

/// What the record labels face `face` of `b` when no analytic surface was found on it, as a
/// held body's kernel gives it: [`HeldSurface::Spline`] or [`HeldSurface::Other`].
#[cfg(any(test, feature = "backend-loopback"))]
pub(crate) fn held_label(b: &Body, face: usize) -> HeldSurface {
    match b.record().faces.get(face).map(|f| label_kind(&f.surface)) {
        Some(FaceSurfaceKind::Spline) => HeldSurface::Spline,
        _ => HeldSurface::Other,
    }
}

/// What kind of surface a face lies on, with the defining data of an analytic one
/// ([`face_surface_kind`]): kernel-api's value, so every build names it.
pub use solidcraft_kernel_api::face_surface::FaceSurfaceKind;

/// The kind of face `face` of `b`, given what [`face_surface`] found for it (so a caller that
/// already asked it does not ask again): [`FaceSurfaceKind::Analytic`] for a surface whose
/// numbers are all finite and in range (a radius more than 0, a cone's half-angle more than
/// 0 and less than a right angle), [`FaceSurfaceKind::Other`] for one that is not; when it
/// found none, [`FaceSurfaceKind::Spline`] for a face the record holds as a B-spline or NURBS
/// surface, else [`FaceSurfaceKind::Other`].
#[must_use]
pub fn face_surface_kind_of_found(b: &Body, face: usize, found: Option<FaceSurface>) -> FaceSurfaceKind {
    match found {
        Some(surface) if surface.well_formed() => FaceSurfaceKind::Analytic(surface),
        Some(_) => FaceSurfaceKind::Other,
        None if b.is_mesh() => FaceSurfaceKind::Other,
        None => match b.held_face_surface(face) {
            Some(HeldSurface::Spline) => FaceSurfaceKind::Spline,
            Some(_) => FaceSurfaceKind::Other,
            None => b.record().faces.get(face).map_or(FaceSurfaceKind::Other, |f| label_kind(&f.surface)),
        },
    }
}

/// The kind of a face the record labels `surface` when [`face_surface`] found no analytic
/// surface on it. Every label is listed, so a new one must be placed here.
fn label_kind(surface: &Surface) -> FaceSurfaceKind {
    match surface {
        Surface::Spline { .. } | Surface::RationalSpline { .. } => FaceSurfaceKind::Spline,
        // an analytic label whose outward side or frame the kernel could not read
        Surface::Plane { .. }
        | Surface::PlaneThrough { .. }
        | Surface::Cylinder { .. }
        | Surface::Cone { .. }
        | Surface::Sphere { .. }
        | Surface::BallPatch { .. }
        | Surface::Torus { .. } => FaceSurfaceKind::Other,
        Surface::PlacedRevolution { .. } | Surface::Blend { .. } | Surface::Sweep { .. } => FaceSurfaceKind::Other,
    }
}

pub use solidcraft_kernel_api::body_values::FaceLabel;

/// The label of face `face` of `b` ([`FaceLabel`]). A body another kernel holds gives it
/// ([`solidcraft_kernel_api::HeldBody::face_surface`]) with no record read when its kernel
/// answers; a body solidcore holds reads its record's label (a plane given by a frame or by
/// three points).
pub fn face_label(b: &Body, face: usize) -> FaceLabel {
    if b.is_mesh() {
        return FaceLabel::Other;
    }
    if let Some(held) = b.held_face_surface(face) {
        return match held {
            HeldSurface::Plane { .. } => FaceLabel::Plane,
            HeldSurface::Spline => FaceLabel::Spline,
            _ => FaceLabel::Other,
        };
    }
    match b.record().faces.get(face).map(|f| &f.surface) {
        Some(Surface::Plane { .. } | Surface::PlaneThrough { .. }) => FaceLabel::Plane,
        Some(Surface::Spline { .. } | Surface::RationalSpline { .. }) => FaceLabel::Spline,
        _ => FaceLabel::Other,
    }
}

/// What kind of surface face `face` (in face order) of `b` lies on ([`FaceSurfaceKind`]).
#[must_use]
pub fn face_surface_kind(b: &Body, face: usize) -> FaceSurfaceKind {
    // A held body's kernel is asked once, not again for the label of a face with no analytic
    // surface.
    if let Some(held) = (!b.is_mesh()).then(|| b.held_face_surface(face)).flatten() {
        return match (FaceSurface::from_held(held), held) {
            (Some(surface), _) if surface.well_formed() => FaceSurfaceKind::Analytic(surface),
            (None, HeldSurface::Spline) => FaceSurfaceKind::Spline,
            _ => FaceSurfaceKind::Other,
        };
    }
    face_surface_kind_of_found(b, face, face_surface(b, face))
}

/// How many faces of `b` its record holds by their definition as a sweep: a modelled thread's
/// flanks, and the exact offsets Offset Face makes of them (#14683). Zero for a mesh body, or a
/// body another kernel holds.
#[must_use]
pub fn sweep_face_count(b: &Body) -> usize {
    if b.is_mesh() || b.held_body().is_some() {
        return 0;
    }
    b.record().faces.iter().filter(|f| matches!(f.surface, Surface::Sweep { .. })).count()
}

/// Whether `a` and `b` are one surface within `tol` inside `region`, the box of the faces
/// compared ([`solidcore_ops::face_surface::same_surface`]). A surface or box the kernel
/// refuses (a number that is not finite, an empty box) is not one surface with any.
pub fn same_surface(a: &FaceSurface, b: &FaceSurface, tol: f64, region: &solidcraft_geom::Aabb3) -> bool {
    use solidcore_ops::face_surface::{Analytic, same_surface};
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let ops = |s: &FaceSurface| match *s {
        FaceSurface::Plane { normal, point } => Analytic::Plane { point: arr(point), normal: arr(normal.vec()) },
        FaceSurface::Cylinder { origin, axis, radius } => Analytic::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => Analytic::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => Analytic::Sphere { centre: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => Analytic::Torus { centre: arr(center), axis: arr(axis.vec()), major, minor },
    };
    same_surface(ops(a), ops(b), tol, arr(region.min), arr(region.max)).unwrap_or(false)
}

/// Whether two non-analytic face records lie on one surface within `tol`: identical definitions,
/// or tensor-product B-spline / NURBS nets with matching knots (and weights, for rational nets)
/// whose control points agree within `tol` everywhere. By the non-negative partition-of-unity
/// property of B-spline basis functions, control-point agreement within `tol` bounds the surface
/// distance over the entire parameter domain by `tol`, absorbing the last-bit rounding when a
/// boolean shifts operands far from the origin to the origin and back without conflating distinct
/// surfaces. For `Surface::Blend` and `Surface::Sweep` faces, falls back to comparing their certified
/// `nurbs` nets.
pub fn same_face_record_surface(a: &Face, b: &Face, tol: f64) -> bool {
    same_face_surface((&a.surface, a.nurbs.as_ref()), (&b.surface, b.nurbs.as_ref()), tol)
}

/// [`same_face_record_surface`] on two faces' exact surfaces ([`crate::Body::face_exact`]), of
/// bodies any kernel holds.
pub fn same_exact_surface(a: &solidcraft_kernel_api::FaceExact, b: &solidcraft_kernel_api::FaceExact, tol: f64) -> bool {
    same_face_surface((&a.surface, a.form.as_ref()), (&b.surface, b.form.as_ref()), tol)
}

/// A face's surface and its NURBS form, compared as [`same_face_record_surface`] says.
fn same_face_surface(a: (&Surface, Option<&Surface>), b: (&Surface, Option<&Surface>), tol: f64) -> bool {
    same_record_surface(a.0, b.0, tol)
        || (matches!((a.0, b.0), (Surface::Blend { .. }, Surface::Blend { .. }) | (Surface::Sweep { .. }, Surface::Sweep { .. }))
            && matches!((a.1, b.1), (Some(na), Some(nb)) if same_record_surface(na, nb, tol)))
}

/// Whether two record surfaces `a` and `b` are bit-for-bit identical or represent the same
/// B-spline / NURBS surface within `tol`.
pub fn same_record_surface(a: &Surface, b: &Surface, tol: f64) -> bool {
    if !(tol.is_finite() && tol >= 0.0) {
        return false;
    }
    if a == b {
        return true;
    }
    match (a, b) {
        (Surface::Spline { u_knots: ua, v_knots: va, points: pa }, Surface::Spline { u_knots: ub, v_knots: vb, points: pb }) => {
            knots_close(ua, ub)
                && knots_close(va, vb)
                && pa.len() == pb.len()
                && pa.iter().zip(pb).all(|(ra, rb)| ra.len() == rb.len() && ra.iter().zip(rb).all(|(p, q)| point_within(*p, *q, tol)))
        }
        (
            Surface::RationalSpline { u_knots: ua, v_knots: va, homogeneous: ha },
            Surface::RationalSpline { u_knots: ub, v_knots: vb, homogeneous: hb },
        ) => {
            knots_close(ua, ub)
                && knots_close(va, vb)
                && ha.len() == hb.len()
                && ha.iter().zip(hb).all(|(ra, rb)| ra.len() == rb.len() && ra.iter().zip(rb).all(|(p, q)| rational_point_within(*p, *q, tol)))
        }
        _ => false,
    }
}

fn knots_close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| x.is_finite() && y.is_finite() && (x - y).abs() <= 1e-12 * (1.0 + x.abs().max(y.abs())))
}

fn point_within(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    if !(a[0].is_finite() && a[1].is_finite() && a[2].is_finite() && b[0].is_finite() && b[1].is_finite() && b[2].is_finite()) {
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

fn rational_point_within(a: [f64; 4], b: [f64; 4], tol: f64) -> bool {
    let (wa, wb) = (a[3], b[3]);
    if !(wa.is_finite() && wb.is_finite() && wa > 0.0 && wb > 0.0) {
        return false;
    }
    if !((wa - wb).abs() <= 1e-12 * wa.max(wb)) {
        return false;
    }
    point_within([a[0] / wa, a[1] / wa, a[2] / wa], [b[0] / wb, b[1] / wb, b[2] / wb], tol)
}

/// What torus face `face` lies on, if its surface is a torus held as a spline (such as a
/// constant-radius fillet).
fn torus_of_face(b: &Body, face: usize) -> Option<FaceSurface> {
    let rec = b.record();
    let f = rec.faces.get(face)?;
    match &f.surface {
        solidcore_record::brep::Surface::RationalSpline { .. } | solidcore_record::brep::Surface::Spline { .. } => {}
        _ => return None,
    }
    let eval = RecordSurfaceEval::new(f.parameters()).ok()?;
    let [ru, rv] = f.domain;
    if !(ru[0].is_finite() && ru[1].is_finite() && rv[0].is_finite() && rv[1].is_finite()) {
        return None;
    }
    let (u0, u1) = (ru[0], ru[1]);
    let (v0, v1) = (rv[0], rv[1]);
    if u0 >= u1 || v0 >= v1 {
        return None;
    }
    let tol = (b.size() * 1e-6).max(1e-7) * 100.0;
    find_torus(&eval, u0, u1, v0, v1, tol, false).or_else(|| find_torus(&eval, u0, u1, v0, v1, tol, true))
}

/// Test if iso-curves in one parameter at stations of the other are circles of equal radius whose
/// centers lie on a circular axis of the torus.
fn find_torus(eval: &RecordSurfaceEval, u0: f64, u1: f64, v0: f64, v1: f64, tol: f64, swapped: bool) -> Option<FaceSurface> {
    const N_STATIONS: usize = 5;
    const N_ARC: usize = 16;
    let (s0, s1, t0, t1) = if swapped { (v0, v1, u0, u1) } else { (u0, u1, v0, v1) };
    let point_at = |s: f64, t: f64| -> Option<Vec3> {
        let (u, v) = if swapped { (t, s) } else { (s, t) };
        eval.derivs(u, v).map(|(p, _, _)| p)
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

/// The analytic surface of face `face` of the record `b`, as the record holds it; a round kept
/// as its definition is the torus that definition gives, when it is one.
pub(crate) fn surface_of(b: &Brep, face: usize) -> Option<FaceSurface> {
    if let Surface::Blend { definition } = &b.faces.get(face)?.surface {
        // Only a round of the exact circle class is ever a torus
        // (`solidcore::surface::face_evaluation::circle_round_torus`). Any other blend has no
        // analytic surface, and building it only to say so proves its net against its definition
        // again, seconds of work for a complex fillet (#30787).
        if !matches!(definition.as_ref(), BlendDefinition::ExactRound(round) if round.class == ExactClassRecord::Circle) {
            return None;
        }
        #[cfg(test)]
        tests::BLENDS_BUILT.with(|n| n.set(n.get() + 1));
        return match *ExactSurface::of(b, face).ok()?.exact() {
            Exact::Torus { centre, axis, major, minor } => {
                Some(FaceSurface::Torus { center: Vec3::from(centre), axis: Vec3::from(axis).unit()?, major, minor })
            }
            _ => None,
        };
    }
    Some(match surf_of(b, face)? {
        Surf::Plane { n, d } => FaceSurface::Plane { normal: n.unit()?, point: n * d },
        Surf::Cylinder { o, a, r, .. } => FaceSurface::Cylinder { origin: o, axis: a.unit()?, radius: r },
        Surf::Cone { v, a, half, .. } => FaceSurface::Cone { apex: v, axis: a.unit()?, half_angle: half },
        Surf::Sphere { c, r, .. } => FaceSurface::Sphere { center: c, radius: r },
        Surf::Torus { o, a, big, h, r, .. } => FaceSurface::Torus { center: o + a * h, axis: a.unit()?, major: big, minor: r },
    })
}

/// Whether the record surface `surface` is one of revolution about the line through `origin`
/// along `axis`: a cylinder, cone, sphere or torus whose frame's z, or a placed revolution
/// whose axis mapped by its matrix (the axis its seam is a profile about), is that line within
/// `tol` over `reach`
/// ([`solidcore_ops::axial_section::turns_about`]).
pub fn turns_about(surface: &Surface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool {
    solidcore_ops::axial_section::turns_about(surface, [origin.x, origin.y, origin.z], [axis.x, axis.y, axis.z], tol, reach)
}

/// The section of face `face` of `b` by `plane` when the face's surface is one of revolution
/// as the record holds it (an analytic cylinder, cone, sphere or torus, not a spline that only
/// follows one) and the plane holds its axis wherever the axis passes the body's exact box
/// ([`solidcore_ops::axial_section::holds_axis`]): the surface's meridians in closed form
/// (lines, arcs and circles), cut where the face's edges cross the plane
/// ([`solidcore_ops::curve::plane_crossings`]) and kept where they lie on the face
/// ([`Body::point_lies_on_face`]), all at the body's model tolerance
/// ([`solidcore_ops::axial_section::axial_section`]). `Ok(None)` for any other face or plane, a
/// face with an edge held as the intersection of two surfaces (whose crossings are not exact),
/// a mesh body or an index out of range; `Ok(Some(vec![]))` when the plane misses the face.
///
/// # Errors
///
/// The kernel's failure to box the body, to cross an edge with the plane or to place a point on
/// the face.
pub fn axial_face_section(b: &Body, face: usize, plane: &solidcore_record::Plane) -> Result<Option<Vec<AxialPiece>>> {
    // a plane face is left to the caller's own section (the sketch's), as before planes were read
    if b.is_mesh() || matches!(surface_of(b.record(), face), Some(FaceSurface::Plane { .. })) {
        return Ok(None);
    }
    revolved_face_section(b, face, plane)
}

/// [`axial_face_section`], and a plane face too: the line where `plane` meets it, when its normal
/// lies in `plane` (it leans across `plane` by no more than the model tolerance over the body's
/// box), cut and kept as the other faces' meridians are. For a face that is square to an axis
/// `plane` holds (a pipe's land, a square end), its section through that axis.
///
/// # Errors
///
/// As [`axial_face_section`].
pub fn revolved_face_section(b: &Body, face: usize, plane: &solidcore_record::Plane) -> Result<Option<Vec<AxialPiece>>> {
    Ok(revolved_face_section_edges(b, face, plane)?.map(|found| found.into_iter().map(|(piece, _)| piece).collect()))
}

/// The edges of the body (indices into its record's edges, sorted, each once) an end of a section
/// piece lies on: the edges of the face the plane crosses at that end, one where it is crossed on
/// one edge and several where edges of the face meet at a corner. Empty for an end no crossing
/// made (a cone's base, every end of a whole circle) and for an end an edge lying in the plane
/// meets, which the crossings do not tell of.
pub type SectionEnd = Vec<usize>;

/// [`revolved_face_section`] with, for each piece, the edge each of its two ends lies on
/// ([`SectionEnd`]), in the order `[start, end]`. A line or an arc has both ends; a circle has
/// none. This is the one implementation of the section: [`revolved_face_section`] drops the edges.
///
/// # Errors
///
/// As [`revolved_face_section`].
pub fn revolved_face_section_edges(b: &Body, face: usize, plane: &solidcore_record::Plane) -> Result<Option<Vec<(AxialPiece, [SectionEnd; 2])>>> {
    if b.is_mesh() {
        return Ok(None);
    }
    let record = b.record();
    let Some(on) = revolved(surface_of(record, face)) else {
        return Ok(None);
    };
    let tol = record.tolerance;
    let (origin, normal) = (arr(plane.origin), arr(plane.normal()));
    let corners = box_corners(b)?;
    if !solidcore_ops::axial_section::holds_axis(&on, origin, normal, &corners, tol) {
        return Ok(None);
    }
    if face_edge_indices(b, face).into_iter().filter_map(|e| record.edges.get(e)).any(|edge| matches!(edge.curve, Curve::SurfaceIntersection { .. }))
    {
        return Ok(None);
    }
    let mut cuts = Vec::new();
    // The record edge each cut was found on, in step with `cuts`.
    let mut cut_edges: Vec<usize> = Vec::new();
    let mut in_plane_edges: Vec<usize> = Vec::new();
    for (index, edge) in face_edge_indices(b, face).into_iter().filter_map(|e| record.edges.get(e).map(|edge| (e, edge))) {
        let (hits, lies_in) = match solidcore_ops::curve::plane_section(edge.parameters(), edge.interval, plane)
            .map_err(|err| KernelError::Failed(format!("where an edge of face {face} crosses the sketch plane: {err}")))?
        {
            solidcore_ops::curve::PlaneSection::InPlane => (Vec::new(), true),
            solidcore_ops::curve::PlaneSection::Meets { points, in_plane } => (points, !in_plane.is_empty()),
        };
        // An edge lying in the plane (all or a part of it) gives no crossing, but it still meets
        // the section where it ends: it is a rival for the ends there, unless it is a seam (used
        // twice, by this face alone). A free edge of an open sheet, used once, is a rival.
        let seam = edge.uses.len() > 1 && edge.uses.iter().all(|u| u.face as usize == face);
        if lies_in && !seam {
            in_plane_edges.push(index);
        }
        cut_edges.extend(hits.iter().map(|_| index));
        cuts.extend(hits.into_iter().map(|p| arr(plane.to_world(p))));
    }
    let mut rivals: Vec<([f64; 3], usize)> = Vec::new();
    if !in_plane_edges.is_empty() {
        let ends = b.edge_ends(tol)?;
        for index in in_plane_edges {
            for end in ends.get(index).into_iter().flatten() {
                rivals.push(([end.x, end.y, end.z], index));
            }
        }
    }
    let on_face = |[x, y, z]: [f64; 3]| b.point_lies_on_face(face, Vec3::new(x, y, z), tol).map(|found| found.is_some());
    let Some(pieces) = solidcore_ops::axial_section::axial_section_owned(&on, origin, normal, &corners, tol, &cuts, on_face)? else {
        return Ok(None);
    };
    // An end belongs to an edge when every crossing it is made of is that edge's, by the
    // crossings' identity ([`solidcore_ops::axial_section::axial_section_owned`]). An end no
    // crossing made (a cone's base) has none. An edge lying in the plane has no crossings, and
    // is a rival for the ends within a few tolerances of its own ends: that only refuses.
    let reach = SECTION_WELD * tol;
    let owner = |end: [f64; 3], made_of: &[usize]| {
        let edges: Option<std::collections::BTreeSet<usize>> = made_of.iter().map(|c| cut_edges.get(*c).copied()).collect();
        let edges = edges.unwrap_or_default();
        let near = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]).dist(Vec3::new(end[0], end[1], end[2])) <= reach;
        if rivals.iter().any(|(p, _)| near(p)) { Vec::new() } else { edges.into_iter().collect() }
    };
    Ok(Some(
        pieces
            .into_iter()
            .map(|(piece, made)| {
                let ends = match piece {
                    AxialPiece::Line { start, end } | AxialPiece::Arc { start, end, .. } => [owner(start, &made[0]), owner(end, &made[1])],
                    AxialPiece::Circle { .. } => [Vec::new(), Vec::new()],
                };
                (piece, ends)
            })
            .collect(),
    ))
}

/// How many model tolerances apart two ends of section pieces of one body may be and still be
/// one point: two crossings of one vertex, found from each of its edges, can differ by a few
/// tolerances.
const SECTION_WELD: f64 = 16.0;

/// Gives the ends of `pieces`, the [`revolved_face_section`]s of `b`'s faces by one plane, that
/// lie within [`SECTION_WELD`] model tolerances of each other one shared point, in place
/// ([`solidcore_ops::axial_section::weld_piece_ends`]): an arc's end when there is one, else
/// where the two exact lines meet, else the first end. Two faces find the vertex they share each
/// from its own edge; where that edge is held as an approximation of the curve the faces meet in,
/// the two ends land apart (by 1.8e-6 on a groove's cone meeting a tube's wall), and a sketch
/// would weld them or not as a parameter moves them, so the section's lines would change ids.
/// A mesh body moves nothing.
pub fn weld_section_ends(b: &Body, pieces: &mut [AxialPiece]) {
    if b.is_mesh() {
        return;
    }
    solidcore_ops::axial_section::weld_piece_ends(pieces, SECTION_WELD * b.record().tolerance);
}

pub use solidcore_ops::axial_section::CommonAxis;

/// The axis faces `faces` (each a body and a record face index of it; several bodies may take
/// part) are all revolved about, within the zone tolerance over each body's exact box
/// ([`solidcore_ops::axial_section::common_axis`]): a cylinder's, cone's or torus's axis that
/// every face's axis lies within the tolerance of, every sphere's centre and every plane's normal
/// along it. [`CommonAxis::Unproved`] names a face that is no plane or analytic surface of
/// revolution (a spline that only follows one).
///
/// # Errors
///
/// [`KernelError::Invalid`] for an index past a body's faces; [`KernelError::Failed`] for a mesh
/// body, the zone tolerance and the kernel's failure to box a body.
pub fn common_axis(faces: &[(&Body, usize)]) -> Result<CommonAxis> {
    let tol = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("common axis: zone tolerance: {e}")))?;
    let mut surfaces = Vec::with_capacity(faces.len());
    for &(b, face) in faces {
        if b.is_mesh() {
            return Err(KernelError::Failed("common axis: a mesh body".into()));
        }
        if face >= b.record().faces.len() {
            return Err(KernelError::Invalid(format!("common axis: the body has no face {face}")));
        }
        surfaces.push((revolved(surface_of(b.record(), face)), box_corners(b)?));
    }
    Ok(solidcore_ops::axial_section::common_axis(&surfaces, tol))
}

/// The axis `b` is a whole solid of revolution about, as a point on it and its unit direction
/// ([`solidcore_ops::axial_section::whole_revolution`]): every face turned about it or a plane
/// square to it, and the shell closed. `Ok(None)` for any other body: one turned only part of
/// the way round, a sheet, a body with a face of another shape.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body, the zone tolerance and the kernel's failure to box
/// the body.
pub fn revolution_axis(b: &Body) -> Result<Option<([f64; 3], [f64; 3])>> {
    if b.is_mesh() {
        return Err(KernelError::Failed("revolution axis: a mesh body".into()));
    }
    let tol = solidcore_ops::sweep::zone_tolerance().map_err(|e| KernelError::Failed(format!("revolution axis: zone tolerance: {e}")))?;
    let corners = box_corners(b)?;
    let record = b.record();
    let faces: Vec<(Option<Revolved>, Vec<[f64; 3]>)> =
        (0..record.faces.len()).map(|face| (revolved(surface_of(record, face)), corners.clone())).collect();
    Ok(solidcore_ops::axial_section::whole_revolution(&faces, !b.is_surface(), tol))
}

/// A whole round hole or boss of a body: kernel-api's plain value of solidcore's
/// [`solidcore_ops::like_features::RoundFeature`], its faces the body's face indices.
pub use solidcraft_kernel_api::step_export::RoundFeature;

/// The whole round holes and bosses of `b`, grouped into like features (same way, radius and
/// length within the body's tolerance): solidcore's [`solidcore_ops::like_features::like_features`],
/// whose documentation gives the rules. Groups are in face order; a group of one is a feature no
/// other is like.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body and the kernel's refusals.
pub fn like_features(b: &Body) -> Result<Vec<Vec<RoundFeature>>> {
    if b.is_mesh() {
        return Err(KernelError::Failed("like features: a mesh body".into()));
    }
    let groups = solidcore_ops::like_features::like_features(b.record()).map_err(|e| KernelError::Failed(format!("like features: {e}")))?;
    Ok(groups
        .into_iter()
        .map(|g| {
            g.into_iter()
                .map(|f| RoundFeature { faces: f.faces, origin: f.origin, axis: f.axis, radius: f.radius, length: f.length, inward: f.inward })
                .collect()
        })
        .collect())
}

/// A face's analytic surface as ops' surface of revolution (a plane included).
fn revolved(surface: Option<FaceSurface>) -> Option<Revolved> {
    Some(match surface? {
        FaceSurface::Cylinder { origin, axis, radius } => Revolved::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => Revolved::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => Revolved::Sphere { centre: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => Revolved::Torus { centre: arr(center), axis: arr(axis.vec()), major, minor },
        FaceSurface::Plane { normal, point } => Revolved::Plane { point: arr(point), normal: arr(normal.vec()) },
    })
}

/// The eight corners of `b`'s exact box.
fn box_corners(b: &Body) -> Result<Vec<[f64; 3]>> {
    let bounds = b.exact_bounds()?;
    let (lo, hi) = (bounds.min, bounds.max);
    Ok([lo.x, hi.x].into_iter().flat_map(|x| [lo.y, hi.y].into_iter().flat_map(move |y| [lo.z, hi.z].into_iter().map(move |z| [x, y, z]))).collect())
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

pub use solidcraft_kernel_api::picks::EdgeCircle;

/// The record edges that bound face `face` of `b` (none for a face out of range).
pub fn face_edge_indices(b: &Body, face: usize) -> Vec<usize> {
    crate::offset::face_edges(b.record(), face).into_iter().map(|e| e as usize).collect()
}

/// The faces that share an edge with face `face` of `b`, each once, in face order (none for a face
/// out of range, and never `face` itself): read off the record's edge uses, so the cost is the
/// face's own, not the body's.
pub fn face_neighbours(b: &Body, face: usize) -> Vec<usize> {
    if b.is_mesh() {
        return Vec::new();
    }
    let record = b.record();
    let mut out: Vec<usize> = face_edge_indices(b, face)
        .into_iter()
        .filter_map(|e| record.edges.get(e))
        .flat_map(crate::history::faces_of)
        .filter(|f| *f != face)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The draft a loft end on the planar face `face` of `b` follows the faces beside it with
/// (#20545): `Some(Some(a))` when they are all straight walls square to it (`a` 0) or all
/// planes and cones about its normal leaning by one angle `a` (radians; positive outward from
/// the face on the way out of the material), the drafted extrusion of its outline that a
/// drafted loft end meets with G1, G2 and G3 exactly; `Some(None)` when they are not. solidcore
/// decides (`solidcore_ops::face_surface::walls_draft_to`). `None` when `face` is not a plane
/// (or out of range, or of a mesh body).
pub fn walls_draft_to(b: &Body, face: usize) -> Option<Option<f64>> {
    if b.is_mesh() {
        return None;
    }
    let form = b.ops_body()?;
    let (ops, order) = &*form;
    match solidcore_ops::face_surface::walls_draft_to(ops, order, b.record(), face)? {
        solidcore_ops::face_surface::Draft::Along(a) => Some(Some(a)),
        solidcore_ops::face_surface::Draft::Other => Some(None),
    }
}

/// The circle edge `edge` (in the order of [`Body::edges`] and the tessellated mesh's edges)
/// lies on, if its curve is a circle or an arc of one: exactly from a circle record, and for any
/// other curve when its points all lie on one circle (a circle held as a rational spline). `None`
/// for other curves, mesh bodies and an index out of range.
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
    let tol = crate::body::round_edge_tolerance_at(b.size());
    let samples: Vec<Vec3> = (0..=24).map(|i| c.point(t0 + (t1 - t0) * f64::from(i) / 24.0)).collect::<Option<_>>()?;
    circle_through(&samples, tol)
}

/// A circular edge with its axis out of the body ([`rim_circle`]): kernel-api's value.
pub use solidcraft_kernel_api::body_values::RimCircle;

/// The circular edge of `b` (in the order of [`Body::edges`]) point `p` picks, of the edges in
/// `among` (every edge when it is empty), with its distance: on the edge or at its circle's
/// centre, within `reach` (`solidcore_ops::Body::circle_edge_at`). `None` for none, and for a
/// mesh body.
pub fn circle_edge_at(b: &Body, p: Vec3, reach: f64, among: &[usize]) -> Result<Option<(usize, f64)>> {
    let Some(form) = b.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    ops.circle_edge_at(order, [p.x, p.y, p.z], reach, among).map_err(|e| KernelError::Failed(format!("circle edge at a point: {e}")))
}

/// Edge `edge`'s circle with its axis pointing out of the body (`solidcore_ops::Body::rim_circle`):
/// out of a hole's or a boss's cap. `None` for an edge that is no circle, a circle between two
/// walls and a mesh body.
pub fn rim_circle(b: &Body, edge: usize) -> Result<Option<RimCircle>> {
    let Some(form) = b.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    let rim = ops.rim_circle(order, edge).map_err(|e| KernelError::Failed(format!("a rim's circle: {e}")))?;
    Ok(rim.and_then(|r| {
        let axis = Vec3::from(r.axis).unit()?;
        Some(RimCircle { center: Vec3::from(r.center), axis, radius: r.radius })
    }))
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

/// The levels along `plane`'s normal where the line through each of `points` (in the plane) along
/// it meets `surface` carried on without end (a torus: the span of its bounding sphere, which
/// holds every meeting): where an extrusion over those points must run to reach it
/// ([`solidcore_ops::extended_levels::extended_levels`]). Empty for a plane that spans none.
#[must_use]
pub fn extended_levels(surface: &FaceSurface, plane: &solidcore_record::Plane, points: &[Vec3]) -> Vec<f64> {
    carried_levels(surface, plane, points, false)
}

/// Where the line through each of `points` along `plane`'s normal truly meets `surface` carried on
/// without end: as [`extended_levels`], and for a torus the meetings with its tube (up to four a
/// line) in place of its bounding span. Empty for a plane that spans none.
#[must_use]
pub fn meeting_levels(surface: &FaceSurface, plane: &solidcore_record::Plane, points: &[Vec3]) -> Vec<f64> {
    carried_levels(surface, plane, points, true)
}

/// [`meeting_levels`] for the single line through `on` along `dir`: the levels along `dir`, from
/// `on`, where it truly meets `surface` carried on without end. `None` for a `dir` that is no
/// direction (zero, or not finite).
#[must_use]
pub fn meeting_levels_on_axis(surface: &FaceSurface, on: Vec3, dir: Vec3) -> Option<Vec<f64>> {
    let plane = solidcore_record::Plane::from_normal(on, dir)?;
    Some(meeting_levels(surface, &plane, &[on]))
}

pub use solidcore_ops::axial_section::AxisSpread;

/// Points sampled on each bounding edge by [`faces_about_axis`], ends included.
const SPREAD_EDGE_POINTS: usize = 96;
/// The lattice of surface parameters [`faces_about_axis`] samples, a side.
const SPREAD_GRID: usize = 12;

/// How faces `faces` of `b` lie about the line through `on` along `dir`: solidcore's
/// [`solidcore_ops::axial_section::spread_about_axis`] (their least and greatest distance from it,
/// the widest turn about it they leave empty, and the most their normal leans along it) over
/// points of their exact bounding edges and of their exact surfaces at a lattice of parameters,
/// with the surfaces' normals there, those on the trimmed faces. Sampled, so a face that reaches
/// nearer or farther between samples is not seen.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body, a face that is not there, an edge or surface that
/// does not evaluate, and an axis that is not finite or of no length.
pub fn faces_about_axis(b: &Body, faces: &[usize], on: Vec3, dir: Vec3) -> Result<AxisSpread> {
    let fail = |why: &str| KernelError::Failed(format!("faces about an axis: {why}"));
    if b.is_mesh() {
        return Err(fail("a mesh body"));
    }
    let tol = b.record().tolerance;
    let (mut points, mut normals) = (Vec::new(), Vec::new());
    for &face in faces {
        if face >= b.record().faces.len() {
            return Err(fail("no such face"));
        }
        for edge in face_edge_indices(b, face) {
            let curve = b.edge_curve(edge).ok_or_else(|| fail("an edge with no curve"))?;
            let [t0, t1] = curve.interval();
            for i in 0..=SPREAD_EDGE_POINTS {
                let t = t0 + (t1 - t0) * i as f64 / SPREAD_EDGE_POINTS as f64;
                points.push(arr(curve.point(t).ok_or_else(|| fail("an edge that does not evaluate"))?));
            }
        }
        let surface = ExactSurface::of(b.record(), face).map_err(|e| fail(&e.to_string()))?;
        let [[u0, u1], [v0, v1]] = surface.domain();
        if ![u0, u1, v0, v1].iter().all(|x| x.is_finite()) {
            continue;
        }
        let at = |lo: f64, hi: f64, i: usize| lo + (hi - lo) * i as f64 / SPREAD_GRID as f64;
        for i in 0..=SPREAD_GRID {
            for j in 0..=SPREAD_GRID {
                let uv = [at(u0, u1, i), at(v0, v1, j)];
                let [x, y, z] = surface.point(uv).map_err(|e| fail(&e.to_string()))?;
                if let Some(p) = b.point_lies_on_face(face, Vec3::new(x, y, z), tol)? {
                    points.push(arr(p));
                    if let Ok(n) = surface.normal(uv) {
                        normals.push(n);
                    }
                }
            }
        }
    }
    solidcore_ops::axial_section::spread_about_axis(arr(on), arr(dir), &points, &normals).ok_or_else(|| fail("an axis or point that is not usable"))
}

/// `count` points `radius` from the line through `on` along `dir`, at `level` along it from
/// `on`, evenly round it (solidcore's [`solidcore_ops::axial_section::points_round_axis`]): where
/// to probe the material round a hole. `None` for a number that is not finite or a `dir` of no
/// length.
#[must_use]
pub fn points_round_axis(on: Vec3, dir: Vec3, level: f64, radius: f64, count: usize) -> Option<Vec<Vec3>> {
    let points = solidcore_ops::axial_section::points_round_axis(arr(on), arr(dir), level, radius, count)?;
    Some(points.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect())
}

fn carried_levels(surface: &FaceSurface, plane: &solidcore_record::Plane, points: &[Vec3], exact: bool) -> Vec<f64> {
    use solidcore_ops::extended_levels::{Carried, extended_levels};
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let unit = |u: UnitVec3| arr(u.vec());
    let carried = match *surface {
        FaceSurface::Plane { normal, point } => Carried::Plane { point: arr(point), normal: unit(normal) },
        FaceSurface::Cylinder { origin, axis, radius } => Carried::Cylinder { origin: arr(origin), axis: unit(axis), radius },
        FaceSurface::Cone { apex, axis, half_angle } => Carried::Cone { apex: arr(apex), axis: unit(axis), half_angle },
        FaceSurface::Sphere { center, radius } => Carried::Sphere { center: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } if exact => Carried::TorusAbout { center: arr(center), axis: unit(axis), major, minor },
        FaceSurface::Torus { center, major, minor, .. } => Carried::Torus { center: arr(center), major, minor },
    };
    let points: Vec<[f64; 3]> = points.iter().map(|p| arr(*p)).collect();
    extended_levels(&carried, arr(plane.origin), arr(plane.x), arr(plane.y), &points).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    thread_local! {
        /// How many blends [`surface_of`] built from their definitions on this thread.
        pub(super) static BLENDS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Asking a fillet's surface builds it only where it can be a torus (#30787): a round between
    /// crossing cylinders, whose ball's centre runs on no circle, has no analytic surface, and
    /// building it proves its net against its definition again. The answer is the one building
    /// every blend gives.
    #[test]
    fn only_a_round_that_can_be_a_torus_is_built_to_name_its_surface() {
        let pipe = crate::cylinder(Vec3::new(-30.0, 0.0, 0.0), Vec3::X, 10.0, 60.0).unwrap();
        let boss = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 25.0).unwrap();
        let joined = crate::boolean(&pipe, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let crossing = crate::fillet(&joined, &[Vec3::new(5.0, 0.0, 10.0)], 1.0).unwrap();
        let body = crate::fillet(&crossing, &[Vec3::new(5.0, 0.0, 25.0)], 1.0).unwrap();
        let record = body.record();
        let (mut tori, mut others) = (0, 0);
        for face in 0..record.faces.len() {
            let Surface::Blend { definition } = &record.faces[face].surface else { continue };
            let built = match ExactSurface::of(record, face).ok().map(|s| s.exact().clone()) {
                Some(Exact::Torus { centre, axis, major, minor }) => {
                    Some(FaceSurface::Torus { center: Vec3::from(centre), axis: Vec3::from(axis).unit().unwrap(), major, minor })
                }
                _ => None,
            };
            let before = BLENDS_BUILT.with(std::cell::Cell::get);
            assert_eq!(face_surface(&body, face), built, "face {face}: {definition:?}");
            let made = BLENDS_BUILT.with(std::cell::Cell::get) - before;
            assert_eq!(made, usize::from(built.is_some()), "face {face}: {definition:?}");
            if built.is_some() {
                tori += 1;
            } else {
                others += 1;
            }
        }
        assert!(tori > 0 && others > 0, "{tori} tori, {others} other blends");
    }

    /// The section of a tube's wall by a plane through its axis has two ends, one on each rim, and
    /// each end names the rim edge it lies on: two different edges of the wall, each shared with
    /// one end face. `revolved_face_section` answers with the same pieces.
    #[test]
    fn each_end_of_a_wall_section_names_the_rim_edge_it_lies_on() {
        let tube = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 12.0).unwrap();
        let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let wall = (0..tube.record().faces.len()).find(|f| matches!(face_surface(&tube, *f), Some(FaceSurface::Cylinder { .. }))).unwrap();
        let found = revolved_face_section_edges(&tube, wall, &plane).unwrap().unwrap();
        assert_eq!(found.len(), 2, "one line each side of the axis: {found:?}");
        let plain = revolved_face_section(&tube, wall, &plane).unwrap().unwrap();
        assert_eq!(plain, found.iter().map(|(p, _)| *p).collect::<Vec<_>>());
        let wall_edges = face_edge_indices(&tube, wall);
        for (piece, [a, b]) in &found {
            let ([a], [b]) = (a.as_slice(), b.as_slice()) else { panic!("an end has not one edge: {piece:?}") };
            let (a, b) = (*a, *b);
            assert_ne!(a, b, "the two ends are on different rims");
            for e in [a, b] {
                assert!(wall_edges.contains(&e), "edge {e} bounds the wall");
                let faces: Vec<usize> = (0..tube.record().faces.len()).filter(|f| *f != wall && face_edge_indices(&tube, *f).contains(&e)).collect();
                assert_eq!(faces.len(), 1, "edge {e} is shared with one end face");
            }
        }
        // Each line has one end on each rim: the end at the lower height is on the lower rim, on
        // both sides of the axis, and the two lines name the same two edges.
        let rim_of = |piece: &AxialPiece, low: bool| {
            let AxialPiece::Line { start, end } = *piece else { panic!("a line: {piece:?}") };
            let (low_end, high_end) = if start[2] < end[2] { (0, 1) } else { (1, 0) };
            (if low { low_end } else { high_end }, start[2].min(end[2]))
        };
        let [first, second] = [&found[0], &found[1]];
        for low in [true, false] {
            let (a, _) = rim_of(&first.0, low);
            let (b, _) = rim_of(&second.0, low);
            assert_eq!(first.1[a], second.1[b], "the same rim on both sides, low: {low}");
        }
        let (a, _) = rim_of(&first.0, true);
        let (b, _) = rim_of(&first.0, false);
        assert_ne!(first.1[a], first.1[b]);
    }

    /// A plane that holds a boundary edge of a face gives no crossing on that edge: the section
    /// runs along it, and its ends are where the face's other edges meet it, which that edge ends
    /// at too. No single edge owns those ends.
    #[test]
    fn an_end_at_a_corner_where_the_plane_holds_an_edge_has_no_owner() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 6.0)).unwrap();
        let record = block.record();
        let bottom = (0..record.faces.len())
            .find(|f| matches!(face_surface(&block, *f), Some(FaceSurface::Plane { normal, point }) if normal.z.abs() > 0.5 && point.z.abs() < 1e-9))
            .unwrap();
        // y = 0 holds the bottom's edge along x.
        let plane = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let found = revolved_face_section_edges(&block, bottom, &plane).unwrap().expect("a plane face the plane holds the normal of");
        assert!(!found.is_empty(), "the section runs along the edge");
        for (piece, ends) in &found {
            assert_eq!(*ends, [Vec::<usize>::new(), Vec::new()], "{piece:?}");
        }
    }

    /// The same on an open sheet: a rectangle whose free edge (one use, by this face) lies in the
    /// plane is not a seam, and its corners have no owner either.
    #[test]
    fn an_end_at_a_corner_of_an_open_sheets_free_edge_has_no_owner() {
        use solidcore_record::{Loop2, Region2, Vec2};
        let plane = solidcore_record::Plane::named("XY").unwrap();
        let corners = [Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), Vec2::new(0.0, 10.0)];
        let region = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
        let sheet = Body::from_record(crate::planar_face_record(&plane, &region).unwrap()).unwrap();
        let cut = solidcore_record::Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let found = revolved_face_section_edges(&sheet, 0, &cut).unwrap().expect("a plane face the plane holds the normal of");
        assert!(!found.is_empty(), "the section runs along the free edge");
        for (piece, ends) in &found {
            assert_eq!(*ends, [Vec::<usize>::new(), Vec::new()], "{piece:?}");
        }
    }

    fn near(a: Option<Vec3>, b: Vec3) -> bool {
        a.is_some_and(|a| a.dist(b) < 1e-12)
    }

    /// Each surface's nearest point, worked out by hand.
    /// The nearest point as the adapter computed it before `FaceSurface` moved to kernel-api,
    /// verbatim: the oracle the moved method is pinned to.
    fn old_nearest(s: &FaceSurface, p: Vec3) -> Option<Vec3> {
        if !p.is_finite() {
            return None;
        }
        match *s {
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

    /// kernel-api's `FaceSurface::nearest` is the adapter's old arithmetic, bit for bit, on every
    /// kind of surface over 4,000 points (and points that are not finite, or on an axis).
    #[test]
    fn the_moved_nearest_point_is_the_old_one_bit_for_bit() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 40.0 - 20.0
        };
        let tilted = UnitVec3::new(Vec3::new(0.3, -0.4, 0.86)).unwrap();
        let surfaces = [
            FaceSurface::Plane { normal: tilted, point: Vec3::new(1.0, -2.0, 4.0) },
            FaceSurface::Cylinder { origin: Vec3::new(1.0, 2.0, 0.0), axis: tilted, radius: 5.0 },
            FaceSurface::Cone { apex: Vec3::new(0.5, 0.0, -1.0), axis: tilted, half_angle: 0.6 },
            FaceSurface::Sphere { center: Vec3::new(1.0, 2.0, 3.0), radius: 5.0 },
            FaceSurface::Torus { center: Vec3::new(-1.0, 0.0, 2.0), axis: tilted, major: 10.0, minor: 2.0 },
        ];
        let bits = |v: Option<Vec3>| v.map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]);
        for s in &surfaces {
            for _ in 0..800 {
                let p = Vec3::new(next(), next(), next());
                assert_eq!(bits(s.nearest(p)), bits(old_nearest(s, p)), "{s:?} at {p:?}");
            }
            for p in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(1.0, 2.0, 0.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(-1.0, 0.0, 2.0)] {
                assert_eq!(bits(s.nearest(p)), bits(old_nearest(s, p)), "{s:?} at {p:?}");
            }
        }
    }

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

    /// #11876: A constant-radius fillet (held as a rational spline from SMLib) is recognized as a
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

    /// #24340: with no analytic surface found, a face the record holds as a B-spline or NURBS
    /// surface is `Spline`; a placed revolution (here a line parallel to the axis, which is a
    /// cylinder's shape) and an analytic label the kernel could not read are `Other`.
    #[test]
    fn a_face_with_no_analytic_surface_is_spline_only_when_held_as_one() {
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let spline = Surface::Spline {
            u_knots: knots.clone(),
            v_knots: knots.clone(),
            points: vec![vec![[0.0; 3], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]],
        };
        let rational = Surface::RationalSpline {
            u_knots: knots.clone(),
            v_knots: knots,
            homogeneous: vec![vec![[0.0, 0.0, 0.0, 1.0], [0.0, 2.0, 0.0, 2.0]], vec![[1.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0]]],
        };
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let revolution = Surface::PlacedRevolution {
            profile: Box::new(Curve::Line { start: [5.0, 0.0, 0.0], end: [5.0, 0.0, 10.0] }),
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            matrix: identity,
            forward: true,
        };
        let plane = Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let ball = Surface::BallPatch { center: [0.0; 3], radius: 2.0 };
        let kinds: Vec<FaceSurfaceKind> = [&spline, &rational, &revolution, &plane, &ball].into_iter().map(label_kind).collect();
        use FaceSurfaceKind::{Other, Spline};
        assert_eq!(kinds, [Spline, Spline, Other, Other, Other]);
    }

    /// #24340: an analytic surface with a number that is not finite or out of range is `Other`,
    /// so a reply never writes `null` for one of its numbers: a cone of half-angle 0 (its apex
    /// at infinity) or of a right angle, a sphere of radius 0, a torus of minor radius -1, a
    /// cylinder whose origin is not finite. The same surfaces with good numbers are analytic.
    #[test]
    fn an_analytic_surface_with_a_bad_number_is_other() {
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 10.0).unwrap();
        let kind = |s: FaceSurface| face_surface_kind_of_found(&cyl, 0, Some(s));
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

    #[test]
    fn same_record_surface_accepts_spline_rounding_and_rejects_shifted_spline() {
        let base = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![[-1200.0, 0.0, 0.0], [-1200.0, -2.0, 0.0]], vec![[-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]]],
        };
        let rounded = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![
                vec![[-1200.0, 1.776e-15, 0.0], [-1200.0, -2.0 + 1.776e-15, 0.0]],
                vec![[-1204.0, -4.0, 3.0 - 1.776e-15], [-1202.0, -4.0, 3.0]],
            ],
        };
        let shifted = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![[-1200.0, 1e-3, 0.0], [-1200.0, -2.0, 0.0]], vec![[-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]]],
        };
        let diff_knots = Surface::Spline {
            u_knots: vec![0.0, 0.0, 2.0, 2.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![[-1200.0, 0.0, 0.0], [-1200.0, -2.0, 0.0]], vec![[-1204.0, -4.0, 3.0], [-1202.0, -4.0, 3.0]]],
        };
        assert!(same_record_surface(&base, &rounded, 1e-6));
        assert!(same_record_surface(&rounded, &base, 1e-6));
        assert!(!same_record_surface(&base, &rounded, 0.0));
        assert!(!same_record_surface(&base, &shifted, 1e-6));
        assert!(!same_record_surface(&base, &diff_knots, 1e-6));
        assert!(!same_record_surface(&base, &base, -1.0));
        assert!(!same_record_surface(&base, &base, f64::NAN));

        let face = |surface: Surface| Face { surface, nurbs: None, domain: [[0.0, 1.0], [0.0, 1.0]], loops: Vec::new() };
        assert!(same_face_record_surface(&face(base.clone()), &face(rounded), 1e-6));
        assert!(!same_face_record_surface(&face(base), &face(shifted), 1e-6));

        let rat_a = Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![vec![[0.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 2.0]], vec![[0.0, 1.0, 0.0, 1.0], [2.0, 2.0, 0.0, 2.0]]],
        };
        let rat_rounded = Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![vec![[0.0, 1e-15, 0.0, 1.0], [2.0 + 2e-15, 0.0, 0.0, 2.0]], vec![[0.0, 1.0, 0.0, 1.0], [2.0, 2.0, 0.0, 2.0]]],
        };
        let rat_diff_weight = Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]], vec![[0.0, 1.0, 0.0, 1.0], [2.0, 2.0, 0.0, 2.0]]],
        };
        assert!(same_record_surface(&rat_a, &rat_rounded, 1e-6));
        assert!(!same_record_surface(&rat_a, &rat_diff_weight, 1e-6));
    }

    /// A tube turned a whole turn about the line through `(0, axis_y)` along x, from its section
    /// (x along the axis, y radial) in the XY plane.
    fn tube(corners: &[(f64, f64)], axis_y: f64) -> Body {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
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
        bodies.iter().flat_map(|b| (0..b.record().faces.len()).map(move |f| (*b, f))).collect()
    }

    /// Two tubes' cylinders, bevel cones, lands and end planes share the tube's axis; a right
    /// tube 0.01 off it is named; planes alone give none (T49, #18500).
    #[test]
    fn faces_of_two_tubes_share_their_axis() {
        let (left, right) = v_tubes(0.0);
        let faces = every_face(&[&left, &right]);
        match common_axis(&faces).unwrap() {
            CommonAxis::About { origin, axis, .. } => {
                assert!(origin[1].abs() < 1e-9 && origin[2].abs() < 1e-9, "{origin:?}");
                assert!((axis[0].abs() - 1.0).abs() < 1e-12, "{axis:?}");
            }
            other => panic!("{other:?}"),
        }
        let (left, right) = v_tubes(0.01);
        let left_faces = left.record().faces.len();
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

    /// A tube turned a whole turn is whole about its axis; the same section turned half a turn
    /// (its two end faces planes through the axis) is not, though its other faces share the axis.
    #[test]
    fn only_a_tube_turned_all_round_has_a_revolution_axis() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        let turned = |angle: f64| {
            let pts = [Vec2::new(0.0, 20.0), Vec2::new(30.0, 20.0), Vec2::new(30.0, 28.0), Vec2::new(0.0, 28.0)];
            let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
            let mut made = crate::revolve(&Plane::XY, &[region], Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), angle).unwrap();
            assert_eq!(made.len(), 1);
            made.remove(0)
        };
        match revolution_axis(&turned(std::f64::consts::TAU)).unwrap() {
            Some((origin, axis)) => {
                assert!(origin[1].abs() < 1e-9 && origin[2].abs() < 1e-9, "{origin:?}");
                assert!((axis[0].abs() - 1.0).abs() < 1e-12, "{axis:?}");
            }
            None => panic!("a whole tube has its axis"),
        }
        let half = turned(std::f64::consts::PI);
        assert!(matches!(common_axis(&every_face(&[&half])).unwrap(), CommonAxis::NotAbout { .. }));
        assert_eq!(revolution_axis(&half).unwrap(), None, "half a tube");
    }

    /// A tube's land (a plane square to its axis) cut by a plane through the axis: its two lines,
    /// from the bore to the bevel; `axial_face_section` still leaves planes to its caller.
    #[test]
    fn a_plane_face_square_to_the_axis_gives_its_lines() {
        let (left, _) = v_tubes(0.0);
        let land = (0..left.record().faces.len())
            .find(|&f| matches!(face_surface(&left, f), Some(FaceSurface::Plane { point, .. }) if (point.x + 1.0).abs() < 1e-9))
            .unwrap();
        let plane = solidcore_record::Plane::XY;
        assert!(axial_face_section(&left, land, &plane).unwrap().is_none());
        let mut ys: Vec<[f64; 2]> = match revolved_face_section(&left, land, &plane).unwrap() {
            Some(pieces) => pieces
                .into_iter()
                .map(|p| match p {
                    AxialPiece::Line { start, end } => {
                        assert!((start[0] + 1.0).abs() < 1e-9 && (end[0] + 1.0).abs() < 1e-9, "{start:?} {end:?}");
                        let (a, b) = (start[1].min(end[1]), start[1].max(end[1]));
                        [a, b]
                    }
                    other => panic!("{other:?}"),
                })
                .collect(),
            None => panic!("no section"),
        };
        ys.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let want = [[-42.0, -40.0], [40.0, 42.0]];
        assert_eq!(ys.len(), 2, "{ys:?}");
        for (got, want) in ys.iter().zip(want) {
            assert!((got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9, "{got:?} {want:?}");
        }
        // a plane through the land's own plane gives none
        let along = solidcore_record::Plane { origin: Vec3::new(-1.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        assert!(revolved_face_section(&left, land, &along).unwrap().is_none());
    }
}
