//! High-level primitive creation (`SM_API` primitives): bounded plane, cylinder, cone
//! and torus surfaces in the canonical XY frame at a point, and the B-rep primitives
//! (plane and disc sheets, box, sphere, cylinder, cone, torus, pyramid, cylindrical
//! box, their partial variants, a pole-free sphere, an elliptic-ended cone, blend
//! faces and swung solids) with their input validation.
//!
//! Upstream: `source/SM_API/src/SmApiPrimitives.cpp`, `source/SM_API/inc/SmApiPrimitives.h`.
//!
//! | Rust                               | Upstream                                              |
//! |------------------------------------|-------------------------------------------------------|
//! | `is_positive_dim` (private)        | `SmApiIsPositiveDim` (static)                         |
//! | `cone_dims_valid` (private)        | `SmApiConeDimsValid` (static)                         |
//! | [`create_plane`]                   | `SmApiCreatePlane` (`SmBrep*&` overload)              |
//! | [`create_plane_surface`]           | `SmApiCreatePlane` (`SmPlane*&` overload)             |
//! | [`create_planar_circle`]           | `SmApiCreatePlanarCircle`                             |
//! | [`create_box`]                     | `SmApiCreateBox`                                      |
//! | [`create_sphere`]                  | `SmApiCreateSphere`                                   |
//! | [`create_cylinder`]                | `SmApiCreateCylinder` (`SmBrep*&` overload)           |
//! | [`create_cylinder_on`]             | (none: `CreateCylinder` on a given frame)             |
//! | [`create_cylinder_surface`]        | `SmApiCreateCylinder` (`SmSurface*&` overload)        |
//! | [`create_cone`]                    | `SmApiCreateCone` (`SmBrep*&` overload)               |
//! | [`create_cone_surface`]            | `SmApiCreateCone` (`SmSurface*&` overload)            |
//! | [`create_torus`]                   | `SmApiCreateTorus` (`SmBrep*&` overload)              |
//! | [`create_torus_surface`]           | `SmApiCreateTorus` (`SmSurface*&` overload)           |
//! | [`torus_outer_arc`], [`TorusOuterArc`] | (none)                                                |
//! | [`create_pyramid`]                 | `SmApiCreatePyramid`                                  |
//! | [`create_wedge`]                   | (none: ACIS `api_wedge`, OCCT `BRepPrimAPI_MakeWedge`) |
//! | [`create_tetrahedron`]             | (none)                                                |
//! | [`create_cylindrical_box`]         | `SmApiCreateCylindricalBox`                           |
//! | [`create_partial_sphere`]          | `SmApiCreatePartialSphere`                            |
//! | [`create_sphere_no_pole`]          | `SmApiCreateSphereNoPole`                             |
//! | [`create_partial_cone`]            | `SmApiCreatePartialCone`                              |
//! | [`create_cone_elliptic_ends`], [`ConeEllipticEnds`] | `SmApiCreateConeEllipticEnds`        |
//! | [`create_partial_cylinder`]        | `SmApiCreatePartialCylinder`                          |
//! | [`create_partial_torus`]           | `SmApiCreatePartialTorus`                             |
//! | [`create_blend_primitive`]         | `SmApiCreateBlendPrimitive`                           |
//! | [`create_swung_primitive`]         | `SmApiCreateSwungPrimitive`                           |
//! | [`create_offset_profile`]          | `SmApiCreateOffsetProfile`                            |
//!
//! Deviations:
//! - **Out-params.** The created surface or B-rep is the return value; on failure there
//!   is none (upstream clears `rpResult`). [`create_blend_primitive`] returns the new
//!   face's id.
//! - **Context.** `SmApiGetOrCreateContext()` is the caller's [`Kernel`].
//! - **Types.** The `SmSurface*&` overloads return the concrete surface: a [`Cone`] for
//!   the cylinder (an `SmCylinder`, [`Cone::is_cylinder_class`]) and the cone, a
//!   [`Torus`] for the torus. `SmBoolean` flags are `bool`. The curve lists of
//!   [`create_swung_primitive`] hold no `NULL` entries (upstream skips them); the B-rep,
//!   faces and edges of [`create_blend_primitive`] are a [`Brep`] and ids into it, so
//!   upstream's `NULL` checks (`SM_ERR_INVALID_INPUT`) hold by construction.
//! - **Statuses.** `SM_ERR_INVALID_INPUT` is [`SolidError::InvalidInput`]; errors of the
//!   called constructors pass through unchanged.
//! - **A sphere's radius.** [`create_sphere`], [`create_partial_sphere`] and
//!   [`create_sphere_no_pole`] refuse a radius that is not finite and above `SM_EFF_ZERO`.
//!   Upstream's `SmApiIsNonZeroRadius` lets a negative radius through as an inside-out
//!   sphere, but the body `SmPrimitiveCreation::CreateSphere` builds for it is the
//!   ordinary sphere of the radius's magnitude, from the mirrored profile (positive
//!   volume, clean at check level 2), so the sign asks for nothing a caller gets.
//!   [`PrimitiveCreation::create_partial_sphere`] itself is unchanged.
//! - **A torus's radii.** [`create_torus`] and [`create_partial_torus`] (no validation
//!   upstream) refuse a major or minor radius that is not finite and above
//!   `SM_EFF_ZERO`, naming it, where upstream leaves it to `SmTorus::CreateCanonical`
//!   (`SM_ERR`, which does not say which radius). They also refuse a minor radius above
//!   the major radius: a spindle torus, whose body upstream builds and its own check then
//!   fails (the loop's ends on the folded part of the tube are a gap apart in U). The
//!   horn torus (minor equal to major) is built.
//! - [`create_sphere_no_pole_with_tolerance`] additionally exposes an explicit
//!   B-rep tolerance and the native constructor's boundary-fitting tolerance.
//! - **Context.** The B-rep entry points take the caller's [`Kernel`] (upstream's API
//!   context): `new SmBrep()` is [`crate::topology::brep::p3::new_brep`] and
//!   `SmPrimitiveCreation` runs on it directly (p1 methods) or through a
//!   [`PrimitiveModel`] (p2/p3 methods, which resolve their B-rep services through it).
//!   They stop at the first unported call inside `SmPrimitiveCreation`.
//! - [`create_offset_profile`] copies the borrowed curves (`SmCurve::Copy`) as upstream
//!   and lets [`p1::offset_profile`] own the copies; upstream's per-copy ownership
//!   bookkeeping after a partial transfer has nothing to free in Rust. A `None` curve is
//!   upstream's `NULL` entry.
//! - `SmApiCreateSkinPrimitive` and `SmApiCreateSkinFromFaces`, also in this file,
//!   belong to other units.
//! - No recursion.

use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{
    size_estimate_to_zone_tol_3d, MODEL_SIZE_ESTIMATE, USE_DEFAULT, ZONE_TOL_3D,
};
use crate::geom::vector3d::{is_valid_double, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::srf_nurb::EllipticCone;
use crate::primitive::primitive_creation::model::PrimitiveModel;
use crate::primitive::primitive_creation::p1::{self, PrimitiveCreation};
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::torus::{Torus, TorusOptions};
use crate::sweep::topology_sweep::access::SweepAccess;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::{Brep, EdgeId, FaceId};

const OP_BOX: &str = "primitive::api_primitives::create_box";
const OP_SPHERE: &str = "primitive::api_primitives::create_sphere";
const OP_CYLINDER: &str = "primitive::api_primitives::create_cylinder_surface";
const OP_CYLINDER_SOLID: &str = "primitive::api_primitives::create_cylinder";
const OP_CONE: &str = "primitive::api_primitives::create_cone";
const OP_CONE_SURFACE: &str = "primitive::api_primitives::create_cone_surface";
const OP_PYRAMID: &str = "primitive::api_primitives::create_pyramid";
const OP_WEDGE: &str = "primitive::api_primitives::create_wedge";
const OP_TETRAHEDRON: &str = "primitive::api_primitives::create_tetrahedron";
const OP_CYLINDRICAL_BOX: &str = "primitive::api_primitives::create_cylindrical_box";
const OP_SPHERE_NO_POLE: &str = "primitive::api_primitives::create_sphere_no_pole";
const OP_PARTIAL_SPHERE: &str = "primitive::api_primitives::create_partial_sphere";
const OP_TORUS: &str = "primitive::api_primitives::create_torus";
const OP_PARTIAL_TORUS: &str = "primitive::api_primitives::create_partial_torus";
const OP_OFFSET_PROFILE: &str = "primitive::api_primitives::create_offset_profile";
const OP_POINT: &str = "primitive::api_primitives::create_point";
const OP_WIRE: &str = "primitive::api_primitives::create_wire";

/// `SmApiIsPositiveDim`: a finite dimension (radius, length, height) above
/// `SM_EFF_ZERO`.
fn is_positive_dim(value: f64) -> bool {
    is_valid_double(value) && value > EFF_ZERO
}

/// A solid torus's radii: each finite and above `SM_EFF_ZERO` (the refusal names the
/// radius, major first), and the tube must not cross the axis: the minor radius is not
/// above the major radius (equal is the horn torus, which is built).
fn torus_radii_valid(op: &'static str, radius_major: f64, radius_minor: f64) -> Result<()> {
    if !is_positive_dim(radius_major) {
        return Err(SolidError::invalid_input(
            op,
            "radius_major must be finite and above zero",
        ));
    }
    if !is_positive_dim(radius_minor) {
        return Err(SolidError::invalid_input(
            op,
            "radius_minor must be finite and above zero",
        ));
    }
    if radius_minor > radius_major {
        return Err(SolidError::invalid_input(
            op,
            "radius_minor must not be above radius_major (the tube would cross the axis)",
        ));
    }
    Ok(())
}

/// A sphere's radius: finite and above `SM_EFF_ZERO` (not `SmApiIsNonZeroRadius`, which
/// lets a negative radius through; see the Deviations).
fn sphere_radius_valid(op: &'static str, radius: f64) -> Result<()> {
    if is_positive_dim(radius) {
        Ok(())
    } else {
        Err(SolidError::invalid_input(
            op,
            "radius must be finite and above zero",
        ))
    }
}

/// `SmApiConeDimsValid`: finite radii that are not negative and not both zero, and a
/// positive height.
fn cone_dims_valid(radius_base: f64, radius_top: f64, height: f64) -> bool {
    if !is_valid_double(radius_base) || !is_valid_double(radius_top) {
        return false;
    }
    if radius_base < 0.0 || radius_top < 0.0 {
        return false;
    }
    if radius_base <= EFF_ZERO && radius_top <= EFF_ZERO {
        return false;
    }
    is_positive_dim(height)
}

/// The canonical XY frame at `origin` (`SmAxis2Placement` default constructor, then
/// `SetCanonical(origin, (1,0,0), (0,1,0))`, status ignored as upstream).
fn xy_frame(origin: Point3) -> Axis2Placement {
    let mut frame = Axis2Placement::default();
    let _ = frame.set_canonical(origin, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    frame
}

/// The extent `[0, max_x] x [0, max_y]` (`SmExtent2d()` then `SetMinMax(0, 0, max_x,
/// max_y)`, status ignored as upstream: a negative bound leaves the empty default
/// extent).
fn extent_from_zero(max_x: f64, max_y: f64) -> Extent2d {
    let mut extent = Extent2d::default();
    let _ = extent.set_min_max_coords(0.0, 0.0, max_x, max_y);
    extent
}

/// The rectangular sheet B-rep of `x` by `y` in the XY plane with its corner at
/// `origin` (`SmApiCreatePlane`, `SmBrep*&` overload; tolerance `1.0e-5`).
///
/// # Errors
///
/// Construction errors, including [`SolidError::Unported`] from missing B-rep edits; upstream fails
/// with `SM_ERR` when no face is made.
pub fn create_plane(k: &mut Kernel, origin: Point3, x: f64, y: f64) -> Result<Brep> {
    let frame = xy_frame(origin);
    let mut brep = p1::create_rectangle(k, 1.0e-5, x, y, &frame)?;
    if brep.face_list().is_empty() {
        return Err(SolidError::primitive(
            "primitive::api_primitives::create_plane",
            crate::error::primitive::PrimitiveFailure::SheetHasNoFace,
        ));
    }
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The plane bounded to `[0, length] x [0, width]` in the XY plane with its minimum
/// corner at `origin` (`SmApiCreatePlane`, `SmPlane*&` overload).
///
/// # Errors
///
/// Those of [`Plane::create_canonical`] and [`Plane::adjust_step_uv_domain`] (e.g. for
/// a zero length or width).
pub fn create_plane_surface(origin: Point3, length: f64, width: f64) -> Result<Plane> {
    let frame = xy_frame(origin);
    let mut plane = Plane::create_canonical(&frame)?;
    plane.adjust_step_uv_domain(&extent_from_zero(length, width))?;
    Ok(plane)
}

/// The disc sheet B-rep of `radius` in the XY plane centred at `origin`
/// (`SmApiCreatePlanarCircle`; tolerance `1.0e-5`).
///
/// # Errors
///
/// Construction errors, including [`SolidError::Unported`] from missing B-rep edits; upstream fails with
/// `SM_ERR` when no face is made.
pub fn create_planar_circle(k: &mut Kernel, origin: Point3, radius: f64) -> Result<Brep> {
    let frame = xy_frame(origin);
    let mut brep = p1::create_circle(k, 1.0e-5, radius, &frame)?;
    if brep.face_list().is_empty() {
        return Err(SolidError::primitive(
            "primitive::api_primitives::create_planar_circle",
            crate::error::primitive::PrimitiveFailure::SheetHasNoFace,
        ));
    }
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The solid box of `length` (X) by `width` (Y) by `height` (Z) with its lower left
/// corner at `origin` (`SmApiCreateBox`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless every size is finite and above
/// `SM_EFF_ZERO`; then [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_box(
    k: &mut Kernel,
    origin: Point3,
    length: f64,
    width: f64,
    height: f64,
) -> Result<Brep> {
    if !is_positive_dim(length) || !is_positive_dim(width) || !is_positive_dim(height) {
        return Err(SolidError::invalid_input(OP_BOX, "non-positive size"));
    }
    let frame = xy_frame(origin);
    let (mut pc, mut brep) = new_primitive(k)?;
    pc.create_box(k, &mut brep, length, width, height, &frame)?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The solid sphere of `radius` centred at `origin`, with poles (`SmApiCreateSphere`:
/// `CreateSphere(radius, 0, 360, frame)`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the radius is finite and above `SM_EFF_ZERO`
/// (a negative radius is refused); then [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_sphere(k: &mut Kernel, origin: Point3, radius: f64) -> Result<Brep> {
    sphere_radius_valid(OP_SPHERE, radius)?;
    partial_sphere(k, origin, radius, 0.0, 360.0)
}

/// The solid cylinder of `radius` from the base circle centred at `origin` to
/// `height` along Z (`SmApiCreateCylinder`, `SmBrep*&` overload:
/// `CreateCylinder(height, radius, frame)`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the radius and height are finite and above
/// `SM_EFF_ZERO`; those of [`PrimitiveCreation::create_cylinder`].
pub fn create_cylinder(k: &mut Kernel, origin: Point3, radius: f64, height: f64) -> Result<Brep> {
    if !is_positive_dim(radius) || !is_positive_dim(height) {
        return Err(SolidError::invalid_input(
            OP_CYLINDER_SOLID,
            "non-positive radius or height",
        ));
    }
    let frame = xy_frame(origin);
    let (mut pc, mut brep) = new_primitive(k)?;
    pc.create_cylinder(k, &mut brep, height, radius, &frame)?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// Not upstream: the solid cylinder of `radius` and `height` on `frame`, its base circle
/// about the frame's origin in its x-y plane and its axis along the frame's z axis, its seam
/// at the frame's x axis (`CreateCylinder(height, radius, frame)`, as [`create_cylinder`]
/// with the frame given).
///
/// # Errors
///
/// As [`create_cylinder`].
pub fn create_cylinder_on(
    k: &mut Kernel,
    frame: &Axis2Placement,
    radius: f64,
    height: f64,
) -> Result<Brep> {
    if !is_positive_dim(radius) || !is_positive_dim(height) {
        return Err(SolidError::invalid_input(
            OP_CYLINDER_SOLID,
            "non-positive radius or height",
        ));
    }
    let (mut pc, mut brep) = new_primitive(k)?;
    pc.create_cylinder(k, &mut brep, height, radius, frame)?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The cylinder surface (no caps) of `radius` about the Z axis through `origin`,
/// bounded to `[0, 360] x [0, height]` (`SmApiCreateCylinder`, `SmSurface*&`
/// overload).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the radius and height are finite and above
/// `SM_EFF_ZERO`; those of [`Cone::create_canonical_cylinder`] and
/// [`Cone::adjust_step_uv_domain`].
pub fn create_cylinder_surface(
    k: &Kernel,
    origin: Point3,
    radius: f64,
    height: f64,
) -> Result<Cone> {
    if !is_positive_dim(radius) || !is_positive_dim(height) {
        return Err(SolidError::invalid_input(
            OP_CYLINDER,
            "non-positive radius or height",
        ));
    }
    let frame = xy_frame(origin);
    let mut cylinder = Cone::create_canonical_cylinder(k, &frame, radius)?;
    cylinder.adjust_step_uv_domain(k, &extent_from_zero(360.0, height))?;
    Ok(cylinder)
}

/// The solid cone from the base circle of `radius_base` centred at `origin` to the top
/// circle of `radius_top` at `height` along Z (`SmApiCreateCone`, `SmBrep*&`
/// overload: `CreateCone(height, radius_base, radius_top, 0, 360, frame)`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite or negative radius, both radii not
/// above `SM_EFF_ZERO`, or a height not finite and above `SM_EFF_ZERO`; then
/// [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_cone(
    k: &mut Kernel,
    origin: Point3,
    radius_base: f64,
    radius_top: f64,
    height: f64,
) -> Result<Brep> {
    if !cone_dims_valid(radius_base, radius_top, height) {
        return Err(SolidError::invalid_input(
            OP_CONE,
            "invalid cone dimensions",
        ));
    }
    partial_cone(k, origin, radius_base, radius_top, height, 0.0, 360.0)
}

/// The cone surface from the base circle of `radius_base` centred at `origin` to the
/// top circle of `radius_top` at `height` along Z, bounded to `[0, 360] x [0, height]`
/// (`SmApiCreateCone`, `SmSurface*&` overload).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] as [`create_cone`]; those of [`Cone::create_canonical`]
/// and [`Cone::adjust_step_uv_domain`].
pub fn create_cone_surface(
    k: &Kernel,
    origin: Point3,
    radius_base: f64,
    radius_top: f64,
    height: f64,
) -> Result<Cone> {
    if !cone_dims_valid(radius_base, radius_top, height) {
        return Err(SolidError::invalid_input(
            OP_CONE_SURFACE,
            "invalid cone dimensions",
        ));
    }
    let frame = xy_frame(origin);
    let mut cone =
        Cone::create_canonical(k, &frame, radius_base, radius_top, height, false, false)?;
    cone.adjust_step_uv_domain(k, &extent_from_zero(360.0, height))?;
    Ok(cone)
}

/// The solid torus of `radius_major` and `radius_minor` centred at `origin` about Z
/// (`SmApiCreateTorus`, `SmBrep*&` overload: `CreateTorus(major, minor, 0, 360,
/// frame)`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a radius that is not finite and above `SM_EFF_ZERO`
/// (naming it) or a minor radius above the major radius (the tube would cross the
/// axis); those of [`Torus::create_canonical`]; then [`SolidError::Unported`]
/// (`SmBrep::SmBrep`).
pub fn create_torus(
    k: &mut Kernel,
    origin: Point3,
    radius_major: f64,
    radius_minor: f64,
) -> Result<Brep> {
    torus_radii_valid(OP_TORUS, radius_major, radius_minor)?;
    partial_torus(k, origin, radius_major, radius_minor, 0.0, 360.0)
}

/// The torus surface of `radius_major` and `radius_minor` centred at `origin` about Z
/// (`SmApiCreateTorus`, `SmSurface*&` overload: `SmTorus::CreateCanonical` with the
/// default options and domain).
///
/// # Errors
///
/// Those of [`Torus::create_canonical`] (`SM_ERR` for a radius not above
/// `SM_EFF_ZERO`).
pub fn create_torus_surface(
    k: &Kernel,
    origin: Point3,
    radius_major: f64,
    radius_minor: f64,
) -> Result<Torus> {
    let frame = xy_frame(origin);
    Torus::create_canonical(
        k,
        &frame,
        radius_major,
        radius_minor,
        TorusOptions::default(),
        None,
    )
}

/// The profile [`torus_outer_arc`] gives: an arc of the tube's circle in the XZ plane through the
/// centre, and the piece of the axis that closes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TorusOuterArc {
    /// The tube circle's centre, on the +X side of the axis.
    pub center: Point3,
    /// The arc's angles in radians, from +X towards +Z.
    pub angles: [f64; 2],
    /// The axis from the arc's upper end down to its lower one; `None` where the circle only
    /// touches the axis and closes itself.
    pub axis: Option<[Point3; 2]>,
}

/// The part of a torus' tube circle on the far side of its axis, for a torus centred at `origin`
/// about Z whose tube reaches the axis (`radius_minor >= radius_major > 0`). Turned once about the
/// axis it bounds the solid the tube sweeps; the rest of the torus surface lies inside that solid.
#[must_use]
pub fn torus_outer_arc(origin: Point3, radius_major: f64, radius_minor: f64) -> TorusOuterArc {
    // how far along the axis the ends lie; the product of the roots, so that no square overflows
    let reach = (radius_minor - radius_major).sqrt() * (radius_minor + radius_major).sqrt();
    let end = crate::math::det::atan2(reach, -radius_major);
    let on_axis = |up: f64| Point3::new(origin.x, origin.y, origin.z + up);
    TorusOuterArc {
        center: Point3::new(origin.x + radius_major, origin.y, origin.z),
        angles: [-end, end],
        axis: (reach > 0.0).then(|| [on_axis(reach), on_axis(-reach)]),
    }
}

/// The solid pyramid on the square base of side `length` centred at `base_center` in
/// the XY plane, with its apex `height` above the centre along Z
/// (`SmApiCreatePyramid`): the base and four triangular side faces
/// ([`crate::topology::brep::p8::create_planar_face_with_3d_curves`], tolerance `1e-5`)
/// stitched and oriented into a closed solid
/// ([`crate::topology::brep::p5::stitch_and_orient`]). The B-rep is `new SmBrep()` in
/// `k`'s context ([`crate::topology::brep::p3::new_brep`]); its edits notify an
/// arena-only store (no observer holds identities for the new B-rep's objects).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a length or height not above `0` (NaN passes, as
/// upstream); those of [`Line::create_line_segment`] for the edges (corners that
/// coincide), of the face builder and of the stitching.
pub fn create_pyramid(
    k: &mut Kernel,
    base_center: Point3,
    length: f64,
    height: f64,
) -> Result<Brep> {
    if length <= 0.0 || height <= 0.0 {
        return Err(SolidError::invalid_input(
            OP_PYRAMID,
            "non-positive length or height",
        ));
    }

    let half = length / 2.0;

    // Square base corners (CCW in the XY plane) and the apex above the center.
    let base = [
        base_center + Vec3::new(-half, -half, 0.0),
        base_center + Vec3::new(half, -half, 0.0),
        base_center + Vec3::new(half, half, 0.0),
        base_center + Vec3::new(-half, half, 0.0),
    ];
    let apex = base_center + Vec3::new(0.0, 0.0, height);

    let mut faces = vec![base.to_vec()];
    for ii in 0..4 {
        let p0 = *base
            .get(ii)
            .ok_or(SolidError::invalid_input(OP_PYRAMID, "corner"))?;
        let p1 = *base
            .get((ii + 1) % 4)
            .ok_or(SolidError::invalid_input(OP_PYRAMID, "corner"))?;
        faces.push(vec![p0, p1, apex]);
    }
    planar_polyhedron(k, &faces)
}

/// The solid wedge of the box `dims` = (dx, dy, dz) from `origin` (no upstream symbol: the ACIS
/// `api_wedge` and OCCT `BRepPrimAPI_MakeWedge` wedges): the face at y = dy spans x in `top_x`
/// and z in `top_z` (a span past the box flares it outward), and the box's other faces stay. A collapsed span (`top_x[0] == top_x[1]` or `top_z[0] == top_z[1]`)
/// makes that face an edge, so the body has five faces; both collapsed is an apex, refused.
///
/// The faces are exact planes, and the corners of each face come from the box's corners with
/// the coincident ones merged, so a collapsed face drops out instead of carrying a zero-length
/// edge.
///
/// # Errors
/// [`SolidError::InvalidInput`] unless every size is finite and above zero, each span is finite
/// and ordered (low not above high), and not both spans are collapsed; then those of
/// [`planar_polyhedron`].
pub fn create_wedge(
    k: &mut Kernel,
    origin: Point3,
    dims: [f64; 3],
    top_x: [f64; 2],
    top_z: [f64; 2],
) -> Result<Brep> {
    let [dx, dy, dz] = dims;
    let [xmin, xmax] = top_x;
    let [zmin, zmax] = top_z;
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let ordered = |lo: f64, hi: f64| lo.is_finite() && hi.is_finite() && lo <= hi;
    if !(positive(dx) && positive(dy) && positive(dz) && ordered(xmin, xmax) && ordered(zmin, zmax))
    {
        return Err(SolidError::invalid_input(
            OP_WEDGE,
            "non-positive size or unordered top span",
        ));
    }
    if xmin == xmax && zmin == zmax {
        return Err(SolidError::invalid_input(
            OP_WEDGE,
            "both top spans collapsed: an apex, not a wedge",
        ));
    }

    let corner = |x: f64, y: f64, z: f64| origin + Vec3::new(x, y, z);
    // 0..4: the base at y = 0 (dx by dz); 4..8: the top at y = dy, over its spans.
    let corners = [
        corner(0.0, 0.0, 0.0),
        corner(dx, 0.0, 0.0),
        corner(dx, 0.0, dz),
        corner(0.0, 0.0, dz),
        corner(xmin, dy, zmin),
        corner(xmax, dy, zmin),
        corner(xmax, dy, zmax),
        corner(xmin, dy, zmax),
    ];
    // The six faces by corner index, each counter-clockwise seen from outside.
    let face_corners: [[usize; 4]; 6] = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [0, 4, 7, 3],
        [1, 2, 6, 5],
    ];
    let mut faces = Vec::new();
    for indices in face_corners {
        let mut polygon: Vec<Point3> = Vec::new();
        for p in indices.iter().filter_map(|&i| corners.get(i)) {
            if polygon.last() != Some(p) {
                polygon.push(*p);
            }
        }
        while polygon.len() > 1 && polygon.first() == polygon.last() {
            polygon.pop();
        }
        if polygon.len() >= 3 {
            faces.push(polygon);
        }
    }
    planar_polyhedron(k, &faces)
}

/// The solid tetrahedron with its corners at `corners`, in either order round (no upstream
/// symbol): four exact planes.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a corner that is not finite and for corners in one plane
/// (no volume); then those of [`planar_polyhedron`].
pub fn create_tetrahedron(k: &mut Kernel, corners: [Point3; 4]) -> Result<Brep> {
    let [p, q, r, s] = corners;
    let volume = (q - p).cross(r - p).dot(s - p);
    if !volume.is_finite() || volume == 0.0 {
        return Err(SolidError::invalid_input(
            OP_TETRAHEDRON,
            "corners not finite or in one plane",
        ));
    }
    // seen from outside, a face goes round counter-clockwise: `p q r` does where `s` lies
    // under it
    let (q, r) = if volume > 0.0 { (r, q) } else { (q, r) };
    planar_polyhedron(
        k,
        &[vec![p, q, r], vec![p, s, q], vec![q, s, r], vec![r, s, p]],
    )
}

/// The closed solid of planar faces, each the polygon of its corners in order (its edges are the
/// segments between consecutive corners, the last to the first), stitched and oriented into one
/// body. The faces share their corners exactly, as the stitch matches them within `1e-5`.
///
/// # Errors
/// Those of the line segments, of the face builder and of the stitching.
fn planar_polyhedron(k: &mut Kernel, faces: &[Vec<Point3>]) -> Result<Brep> {
    let tol = 1.0e-5;

    // `new SmBrep()`: the B-rep and its infinite void region
    let mut brep = crate::topology::brep::p3::new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    let region = brep.infinite_region();

    let mut state = ArenaNotifyState::new(&brep);
    let mut env = state.env(None);
    let mut marks = crate::topology::topology_traverser::Marks::default();
    let this_face =
        |f: FaceId| crate::topology::loopuse::notify_ref(crate::error::EntityRef::Face(f));
    let mut fenv = crate::topology::brep::p8::FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };

    for polygon in faces {
        // each corner to the next, the last back to the first
        let mut loop_curves: Vec<Curve> = Vec::new();
        for (start, end) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            loop_curves.push(Curve::from(Line::create_line_segment(
                3, *start, *end, None,
            )?));
        }
        crate::topology::brep::p8::create_planar_face_with_3d_curves(
            k,
            &mut brep,
            region,
            &loop_curves,
            tol,
            &mut fenv,
        )?;
    }

    let keys = |object| crate::topology::brep::p2::caller_cache_key(env.key_of, object);
    crate::topology::brep::p5::stitch_and_orient_with_identity(
        k,
        &mut brep,
        &crate::topology::brep::p5::StitchAndOrientOptions::default(),
        Some(crate::query::brep::BrepIdentity {
            keys: &keys,
            ..crate::query::brep::BrepIdentity::default()
        }),
    )?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The solid sector of the hollow cylinder of `inside_radius` and `outside_radius`
/// about the Z axis through `origin`, `length` along Z, from `start_angle_deg` to
/// `end_angle_deg` about Z from X (`SmApiCreateCylindricalBox`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the length and inside radius are finite and
/// above `SM_EFF_ZERO`, the outside radius is finite and above the inside radius plus
/// `SM_EFF_ZERO`, the start angle is finite in `[-360, 360]`, and the end angle is
/// finite, above the start plus `SM_EFF_ZERO` and at most 360 degrees past it; then
/// [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_cylindrical_box(
    k: &mut Kernel,
    origin: Point3,
    length: f64,
    inside_radius: f64,
    outside_radius: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    if !is_positive_dim(length)
        || !is_positive_dim(inside_radius)
        || !is_valid_double(outside_radius)
        || outside_radius <= inside_radius + EFF_ZERO
        || !is_valid_double(start_angle_deg)
        || !is_valid_double(end_angle_deg)
        || start_angle_deg < -360.0
        || start_angle_deg > 360.0
        || end_angle_deg <= start_angle_deg + EFF_ZERO
        || end_angle_deg - start_angle_deg > 360.0
    {
        return Err(SolidError::invalid_input(
            OP_CYLINDRICAL_BOX,
            "invalid cylindrical box dimensions",
        ));
    }
    let frame = xy_frame(origin);
    let (mut pc, mut brep) = new_primitive(k)?;
    let mut state = ArenaNotifyState::new(&brep);
    let mut env = state.env(None);
    pc.create_cylindrical_box(
        k,
        &mut brep,
        [
            length,
            inside_radius,
            outside_radius,
            start_angle_deg,
            end_angle_deg,
        ],
        &frame,
        &mut env,
    )?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// `SmPrimitiveCreation::CreateSphere(radius, start, end, frame)` into a new B-rep at
/// the XY frame of `origin` (the body shared by [`create_sphere`] and
/// [`create_partial_sphere`]).
fn partial_sphere(
    k: &mut Kernel,
    origin: Point3,
    radius: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    let frame = xy_frame(origin);
    with_model(k, |pc, model| {
        pc.create_partial_sphere(
            model,
            PrimitiveModel::MAIN,
            radius,
            start_angle_deg,
            end_angle_deg,
            &frame,
        )
    })
}

/// The solid sphere sector of `radius` centred at `origin` from `start_angle_deg` to
/// `end_angle_deg` about Z from X (`SmApiCreatePartialSphere`; upstream validates
/// nothing, and the angles are not validated here either).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the radius is finite and above `SM_EFF_ZERO`;
/// then [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_partial_sphere(
    k: &mut Kernel,
    origin: Point3,
    radius: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    sphere_radius_valid(OP_PARTIAL_SPHERE, radius)?;
    partial_sphere(k, origin, radius, start_angle_deg, end_angle_deg)
}

/// The solid sphere of `radius` centred at `center`, made of patches without degenerate
/// pole vertices (`SmApiCreateSphereNoPole`, tolerance `SM_ZONE_TOL_3D`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] unless the radius is finite and above `SM_EFF_ZERO`
/// (a negative radius is refused), or an error constructing, projecting or stitching the patches.
pub fn create_sphere_no_pole(k: &mut Kernel, center: Point3, radius: f64) -> Result<Brep> {
    sphere_no_pole(k, center, radius, None)
}

/// A pole-free sphere with an explicit B-rep and boundary-fitting tolerance.
///
/// The tolerance must be finite and greater than `SM_EFF_ZERO`. Use a tighter
/// construction tolerance when precise mass properties must resolve the fitted
/// patch boundaries more accurately than the default `1e-5`.
///
/// # Errors
/// Invalid radius or tolerance, or an error constructing or stitching the patches.
pub fn create_sphere_no_pole_with_tolerance(
    k: &mut Kernel,
    center: Point3,
    radius: f64,
    tolerance: f64,
) -> Result<Brep> {
    if !is_positive_dim(tolerance) {
        return Err(SolidError::invalid_input(
            OP_SPHERE_NO_POLE,
            "invalid construction tolerance",
        ));
    }
    sphere_no_pole(k, center, radius, Some(tolerance))
}

fn sphere_no_pole(
    k: &mut Kernel,
    center: Point3,
    radius: f64,
    tolerance: Option<f64>,
) -> Result<Brep> {
    sphere_radius_valid(OP_SPHERE_NO_POLE, radius)?;
    let mut brep = new_brep(k)?;
    if let Some(tolerance) = tolerance {
        brep.set_tolerance(tolerance);
    }
    let mut state = ArenaNotifyState::new(&brep);
    let mut env = state.env(None);
    PrimitiveCreation::create_sphere_no_pole(
        k,
        &mut brep,
        radius,
        center,
        tolerance.unwrap_or(ZONE_TOL_3D),
        &mut env,
    )?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// `SmPrimitiveCreation::CreateCone(height, radius_base, radius_top, start, end,
/// frame)` into a new B-rep at the XY frame of `origin` (the body shared by
/// [`create_cone`] and [`create_partial_cone`]).
fn partial_cone(
    k: &mut Kernel,
    origin: Point3,
    radius_base: f64,
    radius_top: f64,
    height: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    let frame = xy_frame(origin);
    with_model(k, |pc, model| {
        pc.create_partial_cone(
            model,
            PrimitiveModel::MAIN,
            height,
            radius_base,
            radius_top,
            start_angle_deg,
            end_angle_deg,
            &frame,
        )?;
        // CreateCone leaves edit mode on, in which face caches ignore the trim loops
        model.set_editing(PrimitiveModel::MAIN, false)?;
        Ok(())
    })
}

/// The solid cone sector from the base circle of `radius_base` centred at `origin` to
/// the top circle of `radius_top` at `height` along Z, from `start_angle_deg` to
/// `end_angle_deg` about Z from X (`SmApiCreatePartialCone`; no input validation).
///
/// # Errors
///
/// [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_partial_cone(
    k: &mut Kernel,
    origin: Point3,
    radius_base: f64,
    radius_top: f64,
    height: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    partial_cone(
        k,
        origin,
        radius_base,
        radius_top,
        height,
        start_angle_deg,
        end_angle_deg,
    )
}

/// The arguments of [`create_cone_elliptic_ends`] (`SmApiCreateConeEllipticEnds`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConeEllipticEnds {
    /// `dFrontRadius`: the radius at the front end.
    pub front_radius: f64,
    /// `dRearRadius`: the radius at the rear end.
    pub rear_radius: f64,
    /// `dHeight`: the distance between the end-ellipse centres.
    pub height: f64,
    /// `dFrontYTiltDeg`: the front end's tilt about the X axis (degrees).
    pub front_y_tilt_deg: f64,
    /// `dRearYTiltDeg`: the rear end's tilt about the X axis (degrees).
    pub rear_y_tilt_deg: f64,
    /// `dFrontXTiltDeg`: the front end's tilt about the Y axis (degrees).
    pub front_x_tilt_deg: f64,
    /// `dRearXTiltDeg`: the rear end's tilt about the Y axis (degrees).
    pub rear_x_tilt_deg: f64,
    /// `bEndCaps`: close off the end caps.
    pub end_caps: bool,
}

/// The cone with elliptic ends and independent tilts (`SmApiCreateConeEllipticEnds`;
/// no input validation).
///
/// # Errors
///
/// [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_cone_elliptic_ends(k: &mut Kernel, params: &ConeEllipticEnds) -> Result<Brep> {
    let mut brep = new_brep(k)?;
    PrimitiveCreation::create_cone_elliptic_ends(
        k,
        &mut brep,
        &EllipticCone {
            radius_front: params.front_radius,
            radius_rear: params.rear_radius,
            height: params.height,
            tilt_y_front: params.front_y_tilt_deg,
            tilt_y_rear: params.rear_y_tilt_deg,
            tilt_x_front: params.front_x_tilt_deg,
            tilt_x_rear: params.rear_x_tilt_deg,
        },
        params.end_caps,
    )?;
    // (not upstream: the port's cached topology fields, true for the caller)
    brep.refresh_cached_topology();
    Ok(brep)
}

/// The solid cylinder sector of `radius` from the base circle centred at `origin` to
/// `height` along Z, from `start_angle_deg` to `end_angle_deg` about Z from X
/// (`SmApiCreatePartialCylinder`: [`create_partial_cone`] with equal radii).
///
/// # Errors
///
/// Those of [`create_partial_cone`].
pub fn create_partial_cylinder(
    k: &mut Kernel,
    origin: Point3,
    radius: f64,
    height: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    create_partial_cone(
        k,
        origin,
        radius,
        radius,
        height,
        start_angle_deg,
        end_angle_deg,
    )
}

/// `SmPrimitiveCreation::CreateTorus(major, minor, start, end, frame)` into a new B-rep
/// at the XY frame of `origin` (the body shared by [`create_torus`] and
/// [`create_partial_torus`]).
fn partial_torus(
    k: &mut Kernel,
    origin: Point3,
    radius_major: f64,
    radius_minor: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    let frame = xy_frame(origin);
    // The full toroidal support is bounded by a box of width and depth 2(R+r),
    // and height 2r. A complete torus has only seams in its topology, so its
    // model scale comes from the support rather than the spacing of vertices.
    let outer = radius_major + radius_minor;
    let size = 2.0 * Vec3::new(outer, outer, radius_minor).length();
    let model_size = if size.is_finite()
        && size > 0.0
        && k.context.stored_model_size_estimate() == USE_DEFAULT
        && k.tolerances.model_size_estimate == MODEL_SIZE_ESTIMATE
        && k.tolerances.zone_tol_3d == ZONE_TOL_3D
        && size_estimate_to_zone_tol_3d(size) < ZONE_TOL_3D
    {
        size
    } else {
        USE_DEFAULT
    };
    PrimitiveModel::build_with_size(k, model_size, |pc, model| {
        pc.create_partial_torus(
            model,
            PrimitiveModel::MAIN,
            radius_major,
            radius_minor,
            start_angle_deg,
            end_angle_deg,
            &frame,
        )
    })
    .map(|(brep, ())| brep)
}

/// The solid torus sector of `radius_major` and `radius_minor` centred at `origin`
/// about Z, from `start_angle_deg` to `end_angle_deg` about Z from X
/// (`SmApiCreatePartialTorus`; upstream validates nothing, and the angles are not
/// validated here either).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a radius that is not finite and above `SM_EFF_ZERO`
/// (naming it) or a minor radius above the major radius (the tube would cross the
/// axis); those of [`Torus::create_canonical`]; then [`SolidError::Unported`]
/// (`SmBrep::SmBrep`).
pub fn create_partial_torus(
    k: &mut Kernel,
    origin: Point3,
    radius_major: f64,
    radius_minor: f64,
    start_angle_deg: f64,
    end_angle_deg: f64,
) -> Result<Brep> {
    torus_radii_valid(OP_PARTIAL_TORUS, radius_major, radius_minor)?;
    partial_torus(
        k,
        origin,
        radius_major,
        radius_minor,
        start_angle_deg,
        end_angle_deg,
    )
}

/// The blend face between the boundary edges `edge1` (of `face1`) and `edge2` (of
/// `face2`) of `brep`, added to `brep` (`SmApiCreateBlendPrimitive`): from the start
/// of `edge1`'s curve to the start (`same_dir_curves`) or end of `edge2`'s curve.
/// Returns `None` on upstream success with a null output face: the face/edge
/// overload ignores the inner blend-construction status. This is distinct from
/// failure; `brep` retains any mutations in either successful outcome.
///
/// # Errors
///
/// Invalid edge/face associations and topology lookup/restoration errors;
/// [`SolidError::Unported`] from dependencies the native caller requires.
pub fn create_blend_primitive(
    k: &mut Kernel,
    brep: &mut Brep,
    edge1: EdgeId,
    face1: FaceId,
    edge2: EdgeId,
    face2: FaceId,
    same_dir_curves: bool,
) -> Result<Option<FaceId>> {
    let mut pc = PrimitiveCreation::new(brep.infinite_region(), 0, true);
    let mut model = PrimitiveModel::new(k, core::mem::take(brep));
    let mut blend_face = None;
    let result = pc.create_blend_primitive_between_faces(
        &mut model,
        PrimitiveModel::MAIN,
        (face1, edge1),
        (face2, edge2),
        same_dir_curves,
        None,
        &mut blend_face,
    );
    *brep = model.into_brep()?;
    result?;
    Ok(blend_face)
}

/// The swung solid of the XY path curves and XZ profile curves scaled by `scale`
/// (`SmApiCreateSwungPrimitive`, tolerance `SM_ZONE_TOL_3D`). The curves are not
/// consumed.
///
/// # Errors
///
/// [`SolidError::Unported`] (`SmBrep::SmBrep`).
pub fn create_swung_primitive(
    k: &mut Kernel,
    xy_curves: &[Curve],
    xz_curves: &[Curve],
    scale: f64,
) -> Result<Brep> {
    let paths: Vec<Option<Curve>> = xy_curves.iter().cloned().map(Some).collect();
    let profiles: Vec<Option<Curve>> = xz_curves.iter().cloned().map(Some).collect();
    with_model(k, |pc, model| {
        pc.create_swung_primitive(
            model,
            PrimitiveModel::MAIN,
            &paths,
            &profiles,
            scale,
            ZONE_TOL_3D,
        )
    })
}

/// The offset of the closed planar profile `curves` by `offset_distance`
/// (`SmApiCreateOffsetProfile`: [`p1::offset_profile`] at `SM_ZONE_TOL_3D` on copies of
/// the curves). `offset_type` is 1 left, 2 right, 3 both; `round_corners` rounds
/// expanding corners (else they are extended); `shell_result` (left or right only)
/// returns the region between the profile and its offset. The curves are not consumed.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `None` curve; those of the curve copies and of
/// [`p1::offset_profile`].
pub fn create_offset_profile(
    k: &mut Kernel,
    planar_curves: &[Option<&Curve>],
    offset_distance: f64,
    offset_type: u64,
    round_corners: bool,
    shell_result: bool,
) -> Result<Brep> {
    // OffsetProfile consumes its curve array on success, so pass private copies
    let mut copies = Vec::new();
    for curve in planar_curves {
        let Some(curve) = curve else {
            return Err(SolidError::invalid_input(OP_OFFSET_PROFILE, "null curve"));
        };
        copies.push(curve.copy(k)?);
    }
    let mut result = p1::offset_profile(
        k,
        &copies,
        ZONE_TOL_3D,
        offset_distance,
        offset_type,
        round_corners,
        shell_result,
    )?;
    // (not upstream: the port's cached topology fields, true for the caller)
    result.refresh_cached_topology();
    Ok(result)
}

/// A standalone vertex-shell B-rep holding a single point at `point` (not upstream, #30918).
///
/// # Errors
///
/// [`PrimitiveFailure::PointNotFinite`] for a non-finite coordinate; those of B-rep and
/// vertex-shell creation.
pub fn create_point(k: &mut Kernel, point: Point3) -> Result<Brep> {
    use crate::error::primitive::PrimitiveFailure;

    if !(is_valid_double(point.x) && is_valid_double(point.y) && is_valid_double(point.z)) {
        return Err(SolidError::primitive(
            OP_POINT,
            PrimitiveFailure::PointNotFinite,
        ));
    }
    let mut brep = new_brep(k)?;
    let region = brep.infinite_region();
    crate::topology::brep::p3::edit_brep(k, &mut brep, |_, b, scope| {
        crate::topology::brep::p9::make_shell_vertex(b, region, point, scope.env)?;
        Ok(())
    })?;
    brep.refresh_cached_topology();
    Ok(brep)
}

/// A standalone wire-shell B-rep built from one connected chain of `curves`, open or closed
/// (not upstream, #30918).
///
/// Every curve must be longer than the B-rep tolerance (`SmEdge::Test #7`) and consecutive
/// curves must meet end-to-start within that tolerance. If the last curve's end meets the
/// first curve's start within that tolerance (including a single closed curve), the wire
/// closes on the starting vertex.
///
/// # Errors
///
/// [`PrimitiveFailure::WireHasNoCurves`], [`PrimitiveFailure::WireCurveEndpointNotFinite`],
/// [`PrimitiveFailure::WireCurveTooShort`], [`PrimitiveFailure::WireCurveLengthNotProved`], or
/// [`PrimitiveFailure::WireNotConnected`] for invalid or unproved input; those of curve copying,
/// length evaluation, and wire construction.
pub fn create_wire(k: &mut Kernel, curves: &[Curve]) -> Result<Brep> {
    use crate::error::primitive::PrimitiveFailure;
    use crate::nurbs::b_spline_surface_n_lib::OrientType;
    use crate::topology::brep::{p3 as bp3, p9 as bp9};

    if curves.is_empty() {
        return Err(SolidError::primitive(
            OP_WIRE,
            PrimitiveFailure::WireHasNoCurves,
        ));
    }
    let mut brep = new_brep(k)?;
    let tol = brep.tolerance();
    let mut pieces = Vec::new();
    for curve in curves {
        let ivl = curve.natural_interval();
        let start = curve.evaluate_point(k, ivl.min())?;
        let end = curve.evaluate_point(k, ivl.max())?;
        if !(is_valid_double(start.x)
            && is_valid_double(start.y)
            && is_valid_double(start.z)
            && is_valid_double(end.x)
            && is_valid_double(end.y)
            && is_valid_double(end.z))
        {
            return Err(SolidError::primitive(
                OP_WIRE,
                PrimitiveFailure::WireCurveEndpointNotFinite,
            ));
        }
        match curve.proved_length_at_most(k, &ivl, tol, crate::curve::length_bound::MAX_PIECES)? {
            Some(false) => {}
            Some(true) => {
                return Err(SolidError::primitive(
                    OP_WIRE,
                    PrimitiveFailure::WireCurveTooShort,
                ));
            }
            None => {
                return Err(SolidError::primitive(
                    OP_WIRE,
                    PrimitiveFailure::WireCurveLengthNotProved,
                ));
            }
        }
        pieces.push((curve.copy(k)?, ivl, start, end));
    }
    for pair in pieces.windows(2) {
        if let [(_, _, _, prev_end), (_, _, next_start, _)] = pair {
            if prev_end.distance(*next_start) > tol {
                return Err(SolidError::primitive(
                    OP_WIRE,
                    PrimitiveFailure::WireNotConnected,
                ));
            }
        }
    }

    let first_start = pieces.first().map(|(_, _, s, _)| *s);
    let last_end = pieces.last().map(|(_, _, _, e)| *e);
    let (Some(first_start), Some(last_end)) = (first_start, last_end) else {
        return Ok(brep);
    };
    let closes = last_end.distance(first_start) <= tol;
    let last_idx = pieces.len() - 1;
    let region = brep.infinite_region();

    bp3::edit_brep(k, &mut brep, |k, b, scope| {
        let (_, first_v) = bp9::make_shell_vertex(b, region, first_start, scope.env)?;
        let mut cur_v = first_v;
        for (i, (curve, ivl, _, end)) in pieces.into_iter().enumerate() {
            if i == last_idx && closes {
                bp3::make_wire_edge(
                    k,
                    b,
                    scope.env,
                    region,
                    cur_v,
                    first_v,
                    curve,
                    &ivl,
                    OrientType::Same,
                )?;
            } else {
                let (_, next_v) = bp3::make_wire_edge_vertex(
                    k,
                    b,
                    scope.env,
                    region,
                    cur_v,
                    curve,
                    &ivl,
                    OrientType::Same,
                    end,
                )?;
                cur_v = next_v;
            }
        }
        Ok(())
    })?;
    brep.refresh_cached_topology();
    Ok(brep)
}

/// `new SmBrep()` in `k`'s context ([`crate::topology::brep::p3::new_brep`]).
fn new_brep(k: &mut Kernel) -> Result<Brep> {
    crate::topology::brep::p3::new_brep(k, USE_DEFAULT, USE_DEFAULT)
}

/// `new SmBrep()` and `SmPrimitiveCreation sPC(pBrep->GetInfiniteRegion())`.
fn new_primitive(k: &mut Kernel) -> Result<(PrimitiveCreation, Brep)> {
    let brep = new_brep(k)?;
    Ok((
        PrimitiveCreation::new(brep.infinite_region(), 0, true),
        brep,
    ))
}

/// Runs `body` on a new B-rep's [`PrimitiveCreation`] through a [`PrimitiveModel`] and
/// returns the B-rep.
fn with_model(
    k: &mut Kernel,
    body: impl FnOnce(&mut PrimitiveCreation, &mut PrimitiveModel<'_>) -> Result<()>,
) -> Result<Brep> {
    // (PrimitiveModel::build_new refreshes the port's cached topology fields)
    PrimitiveModel::build_new(k, body).map(|(brep, ())| brep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    fn o() -> Point3 {
        Point3::new(0.0, 0.0, 0.0)
    }

    #[test]
    fn validators_match_upstream() {
        assert!(is_positive_dim(1.0));
        assert!(!is_positive_dim(EFF_ZERO));
        assert!(!is_positive_dim(f64::NAN));
        assert!(!is_positive_dim(f64::INFINITY));
        assert!(sphere_radius_valid(OP_SPHERE, 5.0).is_ok());
        assert!(sphere_radius_valid(OP_SPHERE, -5.0).is_err());
        assert!(sphere_radius_valid(OP_SPHERE, 0.0).is_err());
        assert!(torus_radii_valid(OP_TORUS, 10.0, 2.0).is_ok());
        assert!(torus_radii_valid(OP_TORUS, 2.0, 2.0).is_ok());
        assert!(torus_radii_valid(OP_TORUS, 10.0, 0.0).is_err());
        assert!(torus_radii_valid(OP_TORUS, 0.0, 2.0).is_err());
        assert!(torus_radii_valid(OP_TORUS, 1.0, 2.0).is_err());
        assert!(cone_dims_valid(0.0, 1.0, 1.0));
        assert!(!cone_dims_valid(0.0, 0.0, 1.0));
        assert!(!cone_dims_valid(-1.0, 10.0, 20.0));
        assert!(!cone_dims_valid(5.0, 10.0, -20.0));
    }

    #[test]
    fn invalid_inputs_are_rejected_before_the_kernel() {
        let k = &mut Kernel::default();
        assert!(matches!(
            create_box(k, o(), 0.0, 10.0, 20.0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_sphere(k, o(), 0.0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_cylinder(k, o(), -1.0, 20.0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_cylinder_surface(k, o(), 5.0, -20.0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_cone_surface(k, o(), 5.0, 10.0, -20.0),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            create_pyramid(k, o(), 0.0, 1.0),
            Err(SolidError::InvalidInput { .. })
        ));
        for (a0, a1) in [(400.0, 450.0), (90.0, 10.0), (45.0, 45.0), (0.0, 400.0)] {
            assert!(matches!(
                create_cylindrical_box(k, o(), 10.0, 2.0, 5.0, a0, a1),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        assert!(matches!(
            create_sphere_no_pole(k, o(), 0.0),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// Every sphere builder refuses a radius that is not finite and above `SM_EFF_ZERO`,
    /// as invalid input naming the radius: a negative one too, for which the ordinary
    /// sphere of its magnitude used to be built.
    #[test]
    fn a_sphere_radius_not_above_zero_is_refused_naming_the_radius() {
        let k = &mut Kernel::default();
        for radius in [
            -3.0,
            -EFF_ZERO,
            0.0,
            EFF_ZERO,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            for built in [
                create_sphere(k, o(), radius),
                create_partial_sphere(k, o(), radius, 0.0, 90.0),
                create_sphere_no_pole(k, o(), radius),
                create_sphere_no_pole_with_tolerance(k, o(), radius, 1e-6),
            ] {
                match built {
                    Err(SolidError::InvalidInput { reason, .. }) => {
                        assert!(reason.contains("radius"), "{radius}: {reason}");
                    }
                    Err(other) => panic!("{radius}: refused as {other:?}"),
                    Ok(_) => panic!("{radius}: built a body"),
                }
            }
        }
        // the least radius above the limit is not refused for its radius
        let least = EFF_ZERO * (1.0 + 2.0 * f64::EPSILON);
        assert!(sphere_radius_valid(OP_SPHERE, least).is_ok());
    }

    /// The body a negative radius used to give is still what
    /// [`PrimitiveCreation::create_partial_sphere`] builds for it (the goldens of the
    /// booleans build such operands that way): the sphere of the radius's magnitude, with
    /// its positive volume, a manifold solid.
    #[test]
    fn the_primitive_creation_of_a_negative_radius_is_the_sphere_of_its_magnitude() {
        let k = &mut Kernel::default();
        let mut inside_out = partial_sphere(k, o(), -3.0, 0.0, 360.0).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&inside_out).unwrap());
        let volume =
            crate::mass::integrator::properties::brep_volume_default(k, &mut inside_out, 1e-8)
                .unwrap();
        let exact = 4.0 / 3.0 * std::f64::consts::PI * 27.0;
        assert!((volume - exact).abs() <= 1e-6 * exact, "{volume} {exact}");
    }

    /// Both torus builders refuse a minor radius above the major radius (a spindle torus,
    /// whose tube crosses the axis), as invalid input naming both radii: the issue's
    /// (1, 2), the least step above the horn torus, a major radius just above the limit
    /// under an ordinary tube (the torus of the boolean golden's row
    /// `torus_guard_major_2x_eff_zero`, which used to be built), and a huge tube.
    #[test]
    fn a_torus_whose_tube_crosses_its_axis_is_refused_naming_the_radii() {
        let k = &mut Kernel::default();
        for (major, minor) in [
            (1.0, 2.0),
            (2.0, 2.0 + 4.0 * f64::EPSILON),
            (2.0e-12, 0.5),
            (1.0, 1.0e9),
        ] {
            for built in [
                create_torus(k, o(), major, minor),
                create_partial_torus(k, o(), major, minor, 0.0, 90.0),
            ] {
                match built {
                    Err(SolidError::InvalidInput { reason, .. }) => assert!(
                        reason.contains("radius_minor") && reason.contains("radius_major"),
                        "{major} {minor}: {reason}"
                    ),
                    Err(other) => panic!("{major} {minor}: refused as {other:?}"),
                    Ok(_) => panic!("{major} {minor}: built a body"),
                }
            }
        }
    }

    /// The horn torus (minor radius equal to the major radius) is still built, as before:
    /// its tube touches the axis at one point and does not cross it, and its volume is
    /// the closed form `2 pi^2 R r^2`.
    #[test]
    fn the_horn_torus_is_still_built() {
        let k = &mut Kernel::default();
        let mut whole = create_torus(k, o(), 2.0, 2.0).unwrap();
        let volume =
            crate::mass::integrator::properties::brep_volume_default(k, &mut whole, 1e-8).unwrap();
        let exact = 2.0 * det::powi(std::f64::consts::PI, 2) * 2.0 * 4.0;
        assert!((volume - exact).abs() <= 1e-6 * exact, "{volume} {exact}");
        let part = create_partial_torus(k, o(), 2.0, 2.0, 0.0, 90.0).unwrap();
        assert!(!part.face_list().is_empty());
    }

    /// Both torus builders refuse a major or minor radius that is not finite and above
    /// `SM_EFF_ZERO` as invalid input naming that radius, at the entry point: the
    /// issue's (5, 0), (5, -1), (-1, 0.5) and (0, 0.5), which the torus surface used to
    /// refuse with a status that named neither, the limit itself, and the non-finite
    /// values. When both are wrong the major radius is named.
    #[test]
    fn a_torus_radius_not_above_zero_is_refused_naming_the_radius() {
        let k = &mut Kernel::default();
        let major_wrong = [
            (-1.0, 0.5),
            (0.0, 0.5),
            (-EFF_ZERO, 0.5),
            (EFF_ZERO, 0.5),
            (f64::NAN, 0.5),
            (f64::INFINITY, 0.5),
            (f64::NEG_INFINITY, 0.5),
            (0.0, 0.0),
        ];
        let minor_wrong = [
            (5.0, 0.0),
            (5.0, -1.0),
            (5.0, -EFF_ZERO),
            (5.0, EFF_ZERO),
            (5.0, 0.5 * EFF_ZERO),
            (5.0, f64::NAN),
            (5.0, f64::INFINITY),
            (5.0, f64::NEG_INFINITY),
        ];
        for (cases, named, other) in [
            (&major_wrong[..], "radius_major", "radius_minor"),
            (&minor_wrong[..], "radius_minor", "radius_major"),
        ] {
            for &(major, minor) in cases {
                for built in [
                    create_torus(k, o(), major, minor),
                    create_partial_torus(k, o(), major, minor, 0.0, 90.0),
                ] {
                    match built {
                        Err(SolidError::InvalidInput { reason, .. }) => assert!(
                            reason.contains(named) && !reason.contains(other),
                            "{major} {minor}: {reason}"
                        ),
                        Err(other) => panic!("{major} {minor}: refused as {other:?}"),
                        Ok(_) => panic!("{major} {minor}: built a body"),
                    }
                }
            }
        }
        // the least radius above the limit is not refused for its radius
        let least = EFF_ZERO * (1.0 + 2.0 * f64::EPSILON);
        assert!(torus_radii_valid(OP_TORUS, 5.0, least).is_ok());
        assert!(torus_radii_valid(OP_TORUS, least, least).is_ok());
    }

    #[test]
    fn complete_solids_construct_and_partial_solids_report_dependencies() {
        let k = &mut Kernel::default();
        for (built, counts) in [
            (create_box(k, o(), 5.0, 10.0, 20.0), (6, 12, 8)),
            (create_pyramid(k, o(), 2.0, 3.0), (5, 8, 5)),
            (create_cylinder(k, o(), 5.0, 10.0), (3, 3, 2)),
            (create_cone(k, o(), 5.0, 2.0, 10.0), (3, 3, 2)),
            (create_sphere(k, o(), 5.0), (1, 1, 2)),
            (create_sphere_no_pole(k, o(), 5.0), (4, 6, 4)),
            (create_torus(k, o(), 10.0, 2.0), (1, 2, 1)),
            (
                create_cylindrical_box(k, o(), 10.0, 2.0, 5.0, 0.0, 90.0),
                (6, 12, 8),
            ),
        ] {
            let b = built.unwrap();
            let faces = crate::topology::brep::p1::faces(&b, None).unwrap().len();
            let edges = crate::topology::brep::p1::edges(&b, None).unwrap().len();
            let vertices = crate::topology::brep::p1::vertices(&b, None).unwrap().len();
            assert_eq!((faces, edges, vertices), counts);
            assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        }
        let sphere = create_partial_sphere(k, o(), 5.0, 0.0, 90.0).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&sphere).unwrap());
        let cylinder = create_partial_cylinder(k, o(), 5.0, 10.0, 0.0, 90.0).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&cylinder).unwrap());
        // the swept face is an analytic torus (WR-448, #545); upstream's is a B-spline
        // surface
        let torus = create_partial_torus(k, o(), 10.0, 2.0, 0.0, 90.0).unwrap();
        assert!(crate::topology::brep::p2::is_manifold_solid(&torus).unwrap());
        let tori = torus
            .face_list()
            .iter()
            .filter(|&&f| {
                let surface = torus.face(f).unwrap().surface.as_ref().unwrap();
                matches!(
                    surface.kind(),
                    crate::surface::surface::SurfaceKind::Torus(_)
                )
            })
            .count();
        assert_eq!(tori, 1);
        // edges without an edge use on their face
        let mut brep = Brep::new_with_infinite_region().unwrap();
        let (edge, face) = (EdgeId::from_index(0), FaceId::from_index(0));
        assert!(create_blend_primitive(k, &mut brep, edge, face, edge, face, true).is_err());
    }

    #[test]
    fn blend_returns_its_face_or_its_surface_failure() {
        let mut k = Kernel::default();
        // Two of the three pairs make no blend surface; both fail in the blend surface's
        // `GetSampleValues`:
        // - (3, 2): the boundary binormal projects to a zero direction in the surface's
        //   parameters, so its unitize fails (zero-length vector);
        // - (1, 1): edges 0 and 1 of face 1 meet at a corner, where the reference curve
        //   point lies on the boundary curve.
        // Upstream drops those statuses and skins samples the failure left unset; the
        // fork passes them on (`SER( pDSDef->GetSampleValues(..) )`, tangency-labs/smlib
        // 21dcf69, WR-663), so no blend surface is made and the call fails.
        let mut failures = Vec::new();
        for (edge2_index, face2_index, has_face) in [(3, 2, false), (2, 2, true), (1, 1, false)] {
            let mut brep = create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap();
            let edges = crate::topology::brep::p1::edges(&brep, None).unwrap();
            let faces = crate::topology::brep::p1::faces(&brep, None).unwrap();
            let blend = create_blend_primitive(
                &mut k,
                &mut brep,
                edges[0],
                faces[1],
                edges[edge2_index],
                faces[face2_index],
                true,
            );
            if !has_face {
                // the blend surface cannot be made: upstream's face/edge
                // `CreateBlendPrimitive` drops the edge-use overload's status and returns
                // success with no face, the box unchanged; the fork returns the failure
                // (c8f6a31, `SER( CreateBlendPrimitive(pEdgeuse1, ..) )`)
                failures.push(blend.unwrap_err());
                assert_eq!(
                    crate::topology::brep::p1::faces(&brep, None).unwrap(),
                    faces,
                    "a failed blend leaves the box's faces"
                );
                continue;
            }
            let face = blend.unwrap().expect("a blend face");
            let after_faces = crate::topology::brep::p1::faces(&brep, None).unwrap();
            assert_eq!(after_faces.len(), faces.len() + 1);
            assert!(after_faces.contains(&face));
            assert!(brep.face(face).unwrap().surface.is_some());
        }
        // the typed causes, by kind, operation and reason: (3, 2), then (1, 1)
        assert_eq!(
            failures,
            [
                SolidError::invalid_input("geom::vector2d::Vec2::unitize", "zero-length vector"),
                SolidError::surface(
                    "surface::surface::p6::DerivSurfDefinition::sample_values",
                    crate::error::surface::SurfaceFailure::ReferencePointOnBoundary
                ),
            ]
        );
        assert_eq!(
            failures.iter().map(SolidError::kind).collect::<Vec<_>>(),
            [
                crate::error::ErrorKind::InvalidInput,
                crate::error::ErrorKind::Degenerate
            ]
        );

        // Missing edge/face association remains an error, not success/None.
        let mut brep = create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let edges = crate::topology::brep::p1::edges(&brep, None).unwrap();
        let faces = crate::topology::brep::p1::faces(&brep, None).unwrap();
        assert!(create_blend_primitive(
            &mut k, &mut brep, edges[0], faces[0], edges[1], faces[1], true,
        )
        .is_err());
        assert_eq!(
            crate::topology::brep::p1::faces(&brep, None).unwrap(),
            faces
        );
    }

    #[test]
    fn pole_free_sphere_translates_geometry_with_its_vertices() {
        let mut k = Kernel::default();
        let center = Vec3::new(1.0, -2.0, 0.5);
        let source = create_sphere_no_pole(&mut k, Vec3::ZERO, 3.0).unwrap();
        let moved = create_sphere_no_pole(&mut k, center, 3.0).unwrap();
        for (a, b) in crate::topology::brep::p1::faces(&source, None)
            .unwrap()
            .into_iter()
            .zip(crate::topology::brep::p1::faces(&moved, None).unwrap())
        {
            let before = source.face(a).unwrap();
            let after = moved.face(b).unwrap();
            let uv = before.uv_domain.evaluate(0.37, 0.61);
            let before = before
                .surface
                .as_ref()
                .unwrap()
                .evaluate_point(&k, uv)
                .unwrap();
            let after = after
                .surface
                .as_ref()
                .unwrap()
                .evaluate_point(&k, uv)
                .unwrap();
            assert!(after.distance(before + center) < 1e-12);
        }
        for (a, b) in crate::topology::brep::p1::edges(&source, None)
            .unwrap()
            .into_iter()
            .zip(crate::topology::brep::p1::edges(&moved, None).unwrap())
        {
            let before = source.edge(a).unwrap();
            let after = moved.edge(b).unwrap();
            let t = before.interval.evaluate(0.37);
            let before = before
                .curve
                .as_ref()
                .unwrap()
                .evaluate_point(&k, t)
                .unwrap();
            let after = after.curve.as_ref().unwrap().evaluate_point(&k, t).unwrap();
            assert!(after.distance(before + center) < 1e-12);
        }
    }

    /// Pyramids 10 high of four and six sides at 45 degrees, their edges' tolerance 2e-4 and their
    /// vertices' 1e-5. A ray from outside, up a side at 15 degrees to it, meets that side alone
    /// 1e-4 below the apex: nearer an edge's end than the edge's tolerance, 2.6e-5 from the vertex.
    /// Only the two edges of that side see the start outside; the other two or four, each run on
    /// for ever, would have it inside. The start is outside.
    #[test]
    fn a_ray_beside_an_apex_is_classed_by_the_face_it_meets_k360() {
        for sides in [4, 6] {
            let half_turn = crate::math::PI / f64::from(sides);
            let around = |half_turns: i32| {
                let (sin, cos) = det::sin_cos(half_turn * f64::from(half_turns));
                Vec3::new(cos, sin, 0.0)
            };
            let apex = Vec3::new(0.0, 0.0, 10.0);
            // the middle of a base edge is 10 from the axis, as the apex is high
            let radius = 10.0 / around(1).x;
            let base: Vec<Point3> = (0..sides).map(|i| radius * around(2 * i)).collect();
            let mut faces = vec![base.clone()];
            for (i, &corner) in base.iter().enumerate() {
                faces.push(vec![corner, base[(i + 1) % base.len()], apex]);
            }
            let mut k = Kernel::default();
            let mut b = planar_polyhedron(&mut k, &faces).unwrap();
            for e in crate::topology::brep::p1::edges(&b, None).unwrap() {
                b.edge_mut(e).unwrap().tolerance = 2e-4;
            }
            for v in crate::topology::brep::p1::vertices(&b, None).unwrap() {
                b.vertex_mut(v).unwrap().tolerance = 1e-5;
            }
            let normal = (around(1) + Vec3::Z).unitize().unwrap();
            let down = (around(1) - Vec3::Z).unitize().unwrap();
            let (sin, cos) = det::sin_cos(crate::math::PI / 12.0);
            let back = sin * normal + cos * down;
            let start = apex + 1e-4 * down + 5.0 * back;
            let query = crate::query::brep::BrepQuery::of_brep(&b);
            let hit = query
                .ray_fire_live(&k, &mut b, start, -back, EFF_ZERO, None)
                .unwrap();
            let seen = &hit.intersection;
            assert_eq!(hit.region, b.infinite_region(), "{sides} sides: {seen:?}");
        }
    }

    #[test]
    fn pyramid_ray_fire_preserves_lazy_trim_creation() {
        use crate::intersect::point_class::PointClassType;
        use crate::query::brep::{BrepIdentity, BrepQuery};
        use crate::topology::brep::{p1 as bp1, p2 as bp2};
        use crate::topology::shell::{ray_fire, ShellRayInput, ShellRayState};
        use crate::topology::BrepId;

        let mut k = Kernel::default();
        let mut b = create_pyramid(&mut k, o(), 5.0, 20.0).unwrap();
        let trims = |b: &Brep| {
            b.edgeuses()
                .iter()
                .filter(|(_, eu)| eu.uv_trim_curve.is_some())
                .count()
        };
        // The native constructor leaves two of the sixteen face trims uncreated.
        // Preparing every face before the solve would create all sixteen.
        assert_eq!(trims(&b), 14);
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());

        let keys = |object| bp2::caller_cache_key(&crate::topology::loopuse::notify_ref, object);
        let brep_id = BrepId::from_index(0);
        let world = BrepQuery::new(BrepIdentity {
            brep_id,
            keys: &keys,
            owner_of: &|_| None,
        });
        let shell = bp1::shells(&mut k, &b, None).unwrap()[0];
        // A miss and side hit leave the trims lazy; the apex needs the last two.
        for (start, direction, class, count) in [
            (
                Vec3::new(1000.0, 1000.0, 1000.0),
                Vec3::X,
                PointClassType::Unknown,
                14,
            ),
            (Vec3::new(0.0, 0.0, 5.0), Vec3::X, PointClassType::Face, 14),
            (
                Vec3::new(0.0, 0.0, 40.0),
                -Vec3::Z,
                PointClassType::Vertex,
                16,
            ),
        ] {
            let result = ray_fire(
                &mut k,
                &mut b,
                brep_id,
                shell,
                &world,
                ShellRayInput {
                    start,
                    direction,
                    zone_tolerance: 1e-5,
                    sphere_bound: None,
                    state: ShellRayState {
                        region: None,
                        classification: crate::intersect::point_class::PointClassification::new(
                            1e-5,
                        ),
                    },
                },
            );
            result.status.unwrap();
            assert_eq!(result.state.classification.point_class(), class);
            assert_eq!(
                result.state.region.is_some(),
                class != PointClassType::Unknown
            );
            assert_eq!(trims(&b), count);
        }
    }

    #[test]
    fn static_sheets_build_one_face() {
        let k = &mut Kernel::default();
        for r in [
            create_plane(k, o(), 2.0, 3.0),
            create_planar_circle(k, o(), 2.0),
        ] {
            assert_eq!(r.map(|b| b.face_list().len()).ok(), Some(1));
        }
    }

    #[test]
    fn surfaces_are_bounded_as_upstream() {
        let k = Kernel::default();
        let plane = create_plane_surface(o(), 10.0, 15.0).unwrap();
        let d = plane.step_uv_domain();
        assert_eq!((d.max().x, d.max().y), (10.0, 15.0));
        assert!(create_plane_surface(o(), 0.0, 0.0).is_err());

        let cyl = create_cylinder_surface(&k, o(), 5.0, 20.0).unwrap();
        assert!(cyl.is_cylinder_class());
        let d = cyl.rev().step_uv_domain();
        assert_eq!((d.max().x, d.max().y), (360.0, 20.0));

        let cone = create_cone_surface(&k, o(), 5.0, 10.0, 20.0).unwrap();
        assert!((cone.top_radius() - 10.0).abs() < 1e-12);

        let torus = create_torus_surface(&k, o(), 10.0, 2.0).unwrap();
        assert_eq!(torus.major_radius(), 10.0);
        assert!(create_torus_surface(&k, o(), 5.0, 0.0).is_err());
    }

    #[test]
    fn extreme_inputs_do_not_panic() {
        // Inputs the difftest fences off on the C++ side (upstream crashes there).
        let k = Kernel::default();
        let nan = f64::NAN;
        let inf = f64::INFINITY;
        let _ = create_plane_surface(o(), nan, 1.0);
        let _ = create_plane_surface(o(), 1.0, nan);
        let _ = create_torus_surface(&k, o(), inf, 1.0);
        let _ = create_torus_surface(&k, o(), 1.0, inf);
        let _ = create_torus_surface(&k, o(), 5.0, f64::MAX);
        let _ = create_torus_surface(&k, o(), f64::MAX, f64::MAX);
        let _ = create_torus_surface(&k, Point3::new(nan, 0.0, inf), 3.0, 1.0);
        let _ = create_cylinder_surface(&k, Point3::new(nan, inf, 0.0), 1.0, 1.0e17);
        let _ = create_cone_surface(&k, Point3::new(1.0e300, 0.0, 0.0), 1.0e17, 0.0, 1.0e-11);
        let _ = create_pyramid(&mut Kernel::default(), Point3::new(nan, 0.0, 0.0), nan, 1.0);
        let _ = create_pyramid(
            &mut Kernel::default(),
            Point3::new(1.0e17, 0.0, 0.0),
            1.0,
            1.0,
        );
        let _ = create_cylindrical_box(&mut Kernel::default(), o(), 1.0, 1.0, 2.0, 0.0, 360.0);
        let _ = create_sphere_no_pole(&mut Kernel::default(), o(), 1.0e18);
    }
}
