//! What surface a face lies on (plane, cylinder, cone, sphere, torus), for construction
//! geometry: axes through round faces, centres of spheres and tori.

use cad_geom::det::DetMath;

pub use solidcore_ops::axial_section::AxialPiece;
use solidcore_ops::axial_section::Revolved;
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

/// The cones faces of `b` lie on, by face, as the way of the axis and the angle between it and
/// the side. A lazily placed body is read from its part's record, only the axes turned with it, so
/// asking makes no record of its own.
#[must_use]
pub fn face_cones(b: &Body) -> Vec<(usize, UnitVec3, f64)> {
    if b.is_mesh() {
        return Vec::new();
    }
    if b.held_face_surface(0).is_some() {
        let cone = |f| match face_surface(b, f)? {
            FaceSurface::Cone { axis, half_angle, .. } => Some((f, axis, half_angle)),
            _ => None,
        };
        return (0..b.face_count()).filter_map(cone).collect();
    }
    let (part, placed) = (b.record.topology(), b.record.lazy());
    let cone = |(f, face): (usize, &Face)| {
        let Surface::Cone { .. } = face.surface else { return None };
        let FaceSurface::Cone { axis, half_angle, .. } = surface_of(part, f)? else { return None };
        let axis = match placed {
            Some(moved) => Vec3::from(moved.motion().direction([axis.x, axis.y, axis.z])).unit()?,
            None => axis,
        };
        Some((f, axis, half_angle))
    };
    part.faces.iter().enumerate().filter_map(cone).collect()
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

/// The axes, each a point on it and its direction, of the cylinders, cones, spheres and tori
/// Offset Face extended beside the faces it moved to make `b`. Known only on the body it returned,
/// not on one read from a file or changed since.
#[must_use]
pub fn extended_rounds(b: &Body) -> &[([f64; 3], [f64; 3])] {
    b.rounds_extended.as_deref().map_or(&[], Vec::as_slice)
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
    same_face_surface((&a.surface, a.nurbs.as_deref()), (&b.surface, b.nurbs.as_deref()), tol)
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

/// What torus face `face` lies on, where the record holds its surface as a spline that is a
/// torus (an arc revolved or swept round a bend and kept as a spline, such as a turned barrel's
/// side): the torus the kernel reads off the spline's circles and proves it lies on, to the
/// rounding of its stored points, or else the one it lies on within the model's zone tolerance,
/// as a STEP file's spline written with fewer digits does
/// ([`solidcore_ops::face_surface::spline_torus`]). A spline farther than that from a torus,
/// as a round swept along a bend without turning with it is, is none.
fn torus_of_face(b: &Body, face: usize) -> Option<FaceSurface> {
    let torus = solidcore_ops::face_surface::spline_torus(b.record(), face).ok()??;
    let at = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    // The ring radius is negative on the lemon, as a STEP file's torus and the exchange schema
    // give it: the tube's circle through each point is about the ring point across the axis, so
    // every consumer's ring point `center + out * major` (its nearest point, its normal, a hole's
    // direction) is that one, never the one on the point's own side (#34092).
    let major = if torus.past_axis { -torus.major } else { torus.major };
    Some(FaceSurface::Torus { center: at(torus.centre), axis: at(torus.axis).unit()?, major, minor: torus.minor })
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
    let edges: Vec<&solidcore_record::brep::Edge> = face_edge_indices(b, face).into_iter().filter_map(|e| record.edges.get(e)).collect();
    if edges.iter().any(|edge| matches!(edge.curve, Curve::SurfaceIntersection { .. })) {
        return Ok(None);
    }
    let mut cuts = Vec::new();
    for edge in edges {
        let hits = solidcore_ops::curve::plane_crossings(edge.parameters(), edge.interval, plane)
            .map_err(|err| KernelError::Failed(format!("where an edge of face {face} crosses the sketch plane: {err}")))?;
        cuts.extend(hits.into_iter().map(|p| arr(plane.to_world(p))));
    }
    let on_face = |[x, y, z]: [f64; 3]| b.point_lies_on_face(face, Vec3::new(x, y, z), tol).map(|found| found.is_some());
    solidcore_ops::axial_section::axial_section(&on, origin, normal, &corners, tol, &cuts, on_face)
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
                .map(|f| RoundFeature {
                    faces: f.faces,
                    rims: f.rims,
                    origin: f.origin,
                    axis: f.axis,
                    radius: f.radius,
                    length: f.length,
                    inward: f.inward,
                })
                .collect()
        })
        .collect())
}

/// A terminal face of a body (#32651): solidcore's [`solidcore_ops::terminals::Terminal`], its
/// face the body's face index.
pub use solidcore_ops::terminals::{Terminal, TerminalKind};

/// The terminal faces of `b` no larger than `max_area` (mm²): the small plane faces bounded by
/// convex edges only (tips: a pad's top, a pin's end) or concave edges only (floors: a socket's
/// or a pocket's), as solidcore's [`solidcore_ops::terminals::terminals`] documents. In face
/// order.
///
/// # Errors
///
/// [`KernelError::Failed`] for a mesh body, a body the kernel cannot take, a `max_area` that is
/// negative or not finite, and the kernel's refusals.
pub fn terminals(b: &Body, max_area: f64) -> Result<Vec<Terminal>> {
    if b.is_mesh() {
        return Err(KernelError::Failed("terminals: a mesh body has no exact faces".into()));
    }
    if !max_area.is_finite() || max_area < 0.0 {
        return Err(KernelError::Failed(format!("terminals: the largest area must be a number of mm² from 0, not {max_area}")));
    }
    let form = b.ops_body_result("terminals", || KernelError::Failed("terminals: a mesh body has no exact faces".into()))?;
    let (ops, order) = &*form;
    solidcore_ops::terminals::terminals(ops, b.record(), order, max_area).map_err(|e| KernelError::Failed(format!("terminals: {e}")))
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

/// The fewest and the most steps [`farthest_turn_about`] searches an edge from.
const TURN_EDGE_STEPS: [usize; 2] = [96, 4096];
/// Those it searches a curved face from, each way.
const TURN_FACE_STEPS: [usize; 2] = [16, 256];

/// How far `b` goes round the line through `on` along `axis` from the side `towards` lies on: the
/// greatest angle (radians, right-hand rule) at a vertex or where an exact edge or an exact face
/// stops rising ([`solidcore_ops::axial_section::AxialTurn`]). 0 when nothing of it lies off the axis.
///
/// A whole turn when a curved face crosses that side, or an edge that is curved or beside a curved
/// face does: it goes all the way up to it. A flat face with straight edges across it counts by its
/// corners. A whole turn too when an edge or a face can't be read, so the answer is never short for it.
///
/// Edges are searched from 96 steps and curved faces from 16 each way, or from 4 a knot span where
/// that is more, up to 4096 and 256: a bump narrower than a step can be missed.
///
/// # Errors
///
/// [`KernelError::Invalid`] for a mesh body; [`KernelError::Failed`] for an axis or point that is not
/// usable and for a held body whose record can't be made; a stop.
pub fn farthest_turn_about(b: &Body, on: Vec3, axis: Vec3, towards: Vec3) -> Result<f64> {
    b.brep_query("a turn to an object", || farthest_turn(b, on, axis, towards))
}

fn farthest_turn(b: &Body, on: Vec3, axis: Vec3, towards: Vec3) -> Result<f64> {
    use solidcore_ops::axial_section::{AxialTurn, WHOLE, stations};
    let turn = AxialTurn::new(arr(on), arr(axis), arr(towards))
        .ok_or_else(|| KernelError::Failed("a turn to an object: its axis or start is not usable".into()))?;
    let mut far = (0..b.vertex_count()).filter_map(|v| turn.turn_to(arr(b.vertex_point(v)?))).fold(0.0, f64::max);
    let record = b.record();
    let curved: Vec<usize> = (0..record.faces.len())
        .filter(|f| record.faces.get(*f).is_some_and(|f| !matches!(f.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. })))
        .collect();
    let beside: std::collections::BTreeSet<usize> = curved.iter().flat_map(|face| face_edge_indices(b, *face)).collect();
    let [least, most] = TURN_EDGE_STEPS;
    for edge in 0..b.edge_count() {
        let Some(curve) = b.edge_curve(edge) else { return Ok(WHOLE) };
        // A straight edge between flat faces has its ends to say.
        if curve.kind() == crate::EdgeCurveKind::Line && !beside.contains(&edge) {
            continue;
        }
        let exact = curve.exact();
        let knots = match exact.as_ref().map(|e| e.parameters()) {
            Some(Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. }) => knots.as_slice(),
            _ => &[],
        };
        let from = stations(curve.interval(), knots, least, most);
        far = turn.along_curve(&from, |t| curve.point(t).map(arr)).map_or(far, |a| far.max(a));
        if far >= WHOLE {
            return Ok(WHOLE);
        }
    }
    let [least, most] = TURN_FACE_STEPS;
    for face in curved {
        let Some(held) = record.faces.get(face) else { continue };
        let Ok(surface) = ExactSurface::of(record, face) else { return Ok(WHOLE) };
        let [u, v] = surface.domain();
        if !u.iter().chain(&v).all(|x| x.is_finite()) {
            return Ok(WHOLE);
        }
        let (u_knots, v_knots): (&[f64], &[f64]) = match held.nurbs.as_deref().unwrap_or(&held.surface) {
            Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. } => (u_knots, v_knots),
            _ => (&[], &[]),
        };
        let (us, vs) = (stations(u, u_knots, least, most), stations(v, v_knots, least, most));
        let Some((tops, crossings)) = turn.over_surface([&us, &vs], |uv| surface.point(uv).ok()) else { return Ok(WHOLE) };
        // On the face, not only on its surface; a place that can't be told counts as on it.
        let on_face = |[x, y, z]: [f64; 3]| match b.point_lies_on_face(face, Vec3::new(x, y, z), record.tolerance) {
            Err(e @ KernelError::Stopped(_)) => Err(e),
            Err(_) => Ok(true),
            Ok(found) => Ok(found.is_some()),
        };
        for p in crossings {
            if on_face(p)? {
                return Ok(WHOLE);
            }
        }
        for (angle, p) in tops {
            if angle > far && on_face(p)? {
                far = angle;
            }
        }
    }
    Ok(far)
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

    /// Round Z from the X side: a ball of radius 5 with its centre 10 from Z at 90° reaches 90° +
    /// asin(5/10) = 120°, inside its face. Half of it, cut off at 90°, reaches the cut's 90° and
    /// not the 120° of the surface that is no longer its. A block reaches its farthest corner:
    /// (-5, 10) at 90° + atan(5/10).
    #[test]
    fn a_body_goes_round_an_axis_as_far_as_it_reaches() {
        let round = |b: &Body| farthest_turn_about(b, Vec3::ZERO, Vec3::Z, Vec3::new(4.0, 0.0, 7.0)).unwrap().to_degrees();
        let ball = crate::sphere(Vec3::new(0.0, 10.0, 0.0), 5.0).unwrap();
        assert!((round(&ball) - 120.0).abs() < 1e-6, "{}", round(&ball));
        let away = crate::box_solid(Vec3::new(-20.0, 0.0, -20.0), Vec3::new(0.0, 40.0, 20.0)).unwrap();
        let half = crate::boolean(&ball, &away, crate::BoolOp::Cut).unwrap().unwrap();
        assert!((round(&half) - 90.0).abs() < 1e-6, "{}", round(&half));
        let block = crate::box_solid(Vec3::new(-5.0, 10.0, 0.0), Vec3::new(5.0, 20.0, 3.0)).unwrap();
        assert!((round(&block) - (90.0 + 0.5_f64.det_atan2(1.0).to_degrees())).abs() < 1e-9, "{}", round(&block));
        assert!(farthest_turn_about(&ball, Vec3::ZERO, Vec3::Z, Vec3::Z).is_err());
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let mesh = crate::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        let refused = farthest_turn_about(&mesh, Vec3::ZERO, Vec3::Z, Vec3::X).unwrap_err().to_string();
        assert!(refused.contains("needs a solid body"), "{refused}");
    }

    /// Across the side it is measured from, a curved body goes a whole turn and a flat-sided one as
    /// far as its corners: a cylinder with its centre 10 from Z at 350° whose seam is at 18.3°, off
    /// that side; a ball there; a block whose corner (10, -5) is at 360° - atan(5/10). The half of the ball beyond
    /// the plane at 0° doesn't cross it and starts there, up to 350° + 30° = 20°.
    #[test]
    fn a_curved_body_across_the_start_goes_a_whole_turn() {
        let whole = std::f64::consts::TAU;
        let round = |b: &Body| farthest_turn_about(b, Vec3::ZERO, Vec3::Z, Vec3::X).unwrap();
        let a = 350_f64.to_radians();
        let centre = Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 0.0);
        let plane = solidcore_record::Plane { origin: centre, x: Vec3::Y, y: -Vec3::X };
        let circle = solidcore_record::Region2 { outer: solidcore_record::Loop2::circle(solidcore_record::Vec2::ZERO, 5.0), holes: Vec::new() };
        let cylinder = crate::extrude(&plane, &[circle], 0.0, 12.0).unwrap().remove(0);
        assert_eq!(round(&cylinder), whole);
        let ball = crate::sphere(centre, 5.0).unwrap();
        assert_eq!(round(&ball), whole);
        let block = crate::box_solid(Vec3::new(5.0, -5.0, 0.0), Vec3::new(10.0, 5.0, 3.0)).unwrap();
        assert!((round(&block) - (whole - 0.5_f64.det_atan2(1.0))).abs() < 1e-9, "{}", round(&block));
        let near = crate::box_solid(Vec3::new(-20.0, -20.0, -20.0), Vec3::new(20.0, 0.0, 20.0)).unwrap();
        let half = crate::boolean(&ball, &near, crate::BoolOp::Cut).unwrap().unwrap();
        assert!((round(&half) - 20_f64.to_radians()).abs() < 1e-6, "{}", round(&half).to_degrees());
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

    /// #34092: a barrel turned from an arc of radius 24 whose centre lies 10 past the axis has a
    /// lemon-shaped side, held as a rational surface of revolution: it is the torus of ring radius
    /// 10 and tube radius 24 about the turning axis, read from the ring across the axis, so its
    /// ring radius is -10 and it is a well-formed analytic surface. Its nearest points are on the
    /// lemon: off the middle, 10 above it, the side is at x = √(24² - 10²) - 10 = 11.817 and its
    /// outward normal is (21.817, 0, 10) / 24, from the ring point (-10, 0) across the axis; a
    /// point 2 out along it comes back to it, as does the side's own point and its widest point
    /// (14, 0) in the middle. From the ring point on its own side, (10, 0), they went to the
    /// torus's outer sheet, 13.8, 14.0 and 20 away.
    #[test]
    fn a_turned_barrels_side_is_a_torus_wider_than_its_ring() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let (radius, centre, half) = (24.0_f64, -10.0_f64, 13.4_f64);
        let angle = (half / radius).det_asin();
        let end = centre + radius * angle.det_cos();
        let segs = vec![
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(end, 0.0) },
            Seg2::Arc { center: Vec2::new(centre, half), radius, start: -angle, sweep: 2.0 * angle },
            Seg2::Line { a: Vec2::new(end, 2.0 * half), b: Vec2::new(0.0, 2.0 * half) },
            Seg2::Line { a: Vec2::new(0.0, 2.0 * half), b: Vec2::ZERO },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let plane = Plane::new(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let barrel = crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().pop().unwrap();
        let tori: Vec<(usize, FaceSurface)> = (0..barrel.face_count())
            .filter_map(|f| face_surface(&barrel, f).map(|s| (f, s)))
            .filter(|(_, s)| matches!(s, FaceSurface::Torus { .. }))
            .collect();
        let [(face, side @ FaceSurface::Torus { center, axis, major, minor })] = tori[..] else { panic!("{tori:?}") };
        assert!((major + 10.0).abs() < 1e-6 && (minor - 24.0).abs() < 1e-6, "{major} {minor}");
        assert!(center.dist(Vec3::new(0.0, 0.0, half)) < 1e-6 && axis.vec().dot(Vec3::new(0.0, 0.0, 1.0)).abs() > 1.0 - 1e-9, "{center:?} {axis:?}");
        assert_eq!(face_surface_kind(&barrel, face), FaceSurfaceKind::Analytic(side));
        let off_middle = Vec3::new((radius * radius - 100.0).sqrt() + centre, 0.0, half + 10.0);
        let out = Vec3::new((radius * radius - 100.0).sqrt() / radius, 0.0, 10.0 / radius);
        let widest = Vec3::new(radius + centre, 0.0, half);
        for (from, to) in [(off_middle, off_middle), (off_middle + out * 2.0, off_middle), (widest, widest)] {
            let got = side.nearest(from);
            assert!(got.is_some_and(|got| got.dist(to) < 1e-5), "nearest {from:?}: {got:?}, want {to:?}");
        }
    }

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
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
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
            let options = crate::SweepOptions { orientation, ..crate::SweepOptions::default() };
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

    /// #44835: a hole's cone has a tip with a wall behind it; the same cone as a spike standing on
    /// the plate has none, its material being inside. The hole is 10 mm across and 12 deep in a 20
    /// thick plate, its 118 degree point 5 / tan(59 degrees) long: 4.995697 to the underside. A
    /// stop is a stop, not a wall that could not be established.
    #[test]
    fn only_a_hollow_cone_has_a_wall_behind_its_tip() {
        let point = 5.0 / 59f64.to_radians().det_tan();
        let top = Vec3::new(20.0, 20.0, 20.0);
        // a profile's heights run against the direction
        let turned = |dir, profile: &[[f64; 2]]| crate::revolve_about_axis(top, dir, profile).remove(0);
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0)).unwrap();
        let drill = turned(Vec3::Z, &[[0.0, 0.0], [5.0, 0.0], [5.0, 12.0], [0.0, 12.0 + point]]);
        let drilled = crate::boolean(&plate, &drill, crate::BoolOp::Cut).unwrap().unwrap();
        let walls = drilled.tip_walls().unwrap();
        let [wall] = walls.as_slice() else { panic!("one tip: {walls:?}") };
        let behind = wall.behind.unwrap();
        assert!(Vec3::from(wall.tip).dist(Vec3::new(20.0, 20.0, 8.0 - point)) < 1e-9, "{wall:?}");
        assert!(Vec3::from(behind.point).dist(Vec3::new(20.0, 20.0, 0.0)) < 1e-9, "{wall:?}");
        assert!((behind.thickness - 4.995_697).abs() < 1e-6, "{wall:?}");
        assert!(matches!(face_surface(&drilled, wall.face), Some(FaceSurface::Cone { .. })), "{wall:?}");
        let spike = turned(-Vec3::Z, &[[0.0, 0.0], [5.0, 0.0], [0.0, point]]);
        let spiked = crate::boolean(&plate, &spike, crate::BoolOp::Union).unwrap().unwrap();
        assert!((0..spiked.face_count()).any(|f| matches!(face_surface(&spiked, f), Some(FaceSurface::Cone { .. }))));
        assert_eq!(spiked.tip_walls().unwrap(), []);
        assert_eq!(plate.tip_walls().unwrap(), []);
        // stopped at any of its checks, up to the first count it comes through with
        for polls in 1.. {
            let (answer, stopped) = solidcraft_smlib::stop::within_polls(polls, || drilled.tip_walls());
            if !stopped {
                assert!(polls > 1 && answer.is_ok_and(|a| a == walls), "{polls}");
                break;
            }
            assert!(matches!(answer, Err(crate::KernelError::Stopped(_))), "{polls}: {answer:?}");
        }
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
