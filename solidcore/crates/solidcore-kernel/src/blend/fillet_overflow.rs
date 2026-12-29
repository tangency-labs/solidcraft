//! A convex blend past the faces it rolls on, trimmed at its creases in place (not
//! upstream): the geometry steps of the fork's `TrimAtCreases`.
//!
//! Not upstream: the SolidCraft fork's `source/SMLib/src/SmFilletOverflow.cpp`
//! (tangency-labs/smlib#79 step 6: 99e57b8, 668fe9f, bacd0bb, 2d4b154, bc8c44d, de5df14 and
//! 8832ead, at 5e8c9c1 on `replay/1.0.1`; WR-695, unconditional since its flag
//! `fillet_overflow_trim_at_creases` was removed). A blend whose rails leave their faces across cliffs keeps its surface, built
//! on the faces continued, and the sharp edge moves: each sheet face is sectioned by the
//! body's faces past the cliffs ([`creases`]) and split along the creases inside both
//! faces ([`pieces_in_face`]); a support face whose kept rail runs past its boundary into
//! the material is carried on along its plane ([`extend`], [`make_extension_face`]). The
//! session's `trim_at_creases` (`crate::blend::fillet_executive::session`) runs the steps
//! and sews the sheet in.
//!
//! | Rust                         | Fork                         |
//! |------------------------------|------------------------------|
//! | [`plane_of`]                 | `sm_PlaneOf`                 |
//! | [`distance_to_surface`]      | `sm_DistanceToSurface`       |
//! | [`edge_on_surface`]          | `sm_EdgeOnSurface`           |
//! | [`creases`]                  | `sm_Creases`                 |
//! | [`shallow_bore_creases`]     | none (#32233)                |
//! | [`pieces_in_face`]           | `sm_PiecesInFace`            |
//! | [`pieces_along_edges`]       | none (WR-717)                |
//! | [`in_material`]              | `sm_InMaterial`              |
//! | [`LoopCurve`]                | `sm_LoopCurve`               |
//! | [`Extension`]                | `sm_Extension`               |
//! | `curve_ends` (private)       | `sm_CurveEnds`               |
//! | `add_curve` (private)        | `sm_AddCurve`                |
//! | [`edge_curve`]               | `sm_EdgeCurve`               |
//! | `side_lines_through` (private) | `sm_SideLineThrough`       |
//! | `OffRun` (private)           | `sm_OffRun`                  |
//! | `edge_piece` (private)       | `sm_EdgePiece`               |
//! | `edge_arcs` (private)        | `sm_EdgeArcs`                |
//! | `loop_polygon` (private)     | `sm_LoopPolygon`             |
//! | `plane_axes` (private)       | `sm_PlaneAxes`               |
//! | [`extend`], [`Rail`]         | `sm_Extend`                  |
//! | [`make_extension_face`]      | `sm_MakeExtensionFace`       |
//!
//! Deviations:
//! - **Sets.** The fork's pointer-keyed `std::set<SmEdge*>` of blended edges is a slice in
//!   the solvers' order, read for membership and, where the nearest one is looked for, in
//!   that order (the fork's is address order; a tie is kept by the first either way).
//! - **Rails across B-reps.** [`extend`]'s rails are the sheet's edges and its face the
//!   body's: each rail comes as a [`Rail`] (its curve over its interval and its two
//!   vertices, compared by id only), so the body alone is lent.
//! - **Ownership.** Curves are owned values; the fork's `SmObjDelete` cleanup is the drop.
//! - **Bounded walks.** The chain walk (`for(;;)` in the fork) consumes a run each step and
//!   stops when none joins; the way round the face keeps the fork's bound (its edge
//!   count). There is no recursion.
//! - **Refusals.** `rcWhy` is the returned [`ExtendOutcome::Refused`] comment.

mod shallow_bore;

pub use shallow_bore::shallow_bore_creases;

use crate::curve::curve::Curve;
use crate::curve::from_parameters::b_spline_part;
use crate::error::blend::{BlendFailure, CliffInput, OverflowDrop, OverflowInput};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec2, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::query::brep::{BrepFaceServices, BrepQuery, SideObject, SidedFaceServices};
use crate::surface::cone_gap::conic_arc;
use crate::surface::implicit::{curve_off_bound, AnalyticSupport, Implicit};
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
use crate::topology::brep::planar_section::face_planar_section_curves;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge::NotifyEnv;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2::classify_free_curve_on_face;
use crate::topology::{edge, face, vertex, Brep, BrepId, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::fillet_overflow";

/// A face or edge the overflow reads lacks `input` ([`BlendFailure::OverflowInputMissing`]).
/// The helpers read the caller's body and the executive's sheet alike, so the failure names
/// no entity: the executive's refusal carries the error's entity as the target's.
#[track_caller]
fn input_missing(input: OverflowInput) -> SolidError {
    SolidError::blend(OP, BlendFailure::OverflowInputMissing(input))
}

/// A step that cannot fail did ([`BlendFailure::Defect`], status `SM_ERR`), `why` saying
/// why it is the kernel's fault.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// A missing thing this module built ([`BlendFailure::Defect`] keeping the upstream `NER`
/// status `SM_ERR_NULL_POINTER`), `why` saying why it is always there.
#[track_caller]
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Why `IsPlanar`'s normal of a planar surface is never zero.
pub(crate) const PLANAR_NORMAL: &str =
    "a surface found planar has a zero normal: `IsPlanar` gives a \
     plane's unit z axis, or its pseudo box's normal across a flat interval, the cross product \
     of two of the box's unit axes";

/// Why a unit normal crossed with the coordinate axis it leans on least is never zero.
pub(crate) const PLANE_AXIS: &str =
    "a plane's first axis, its unit normal crossed with the coordinate \
     axis it leans on least, is zero: that axis holds at most 1/sqrt(3) of the normal, so the \
     cross product is at least sqrt(2/3) long";

/// Why every run index of a chain is a run.
const CHAIN_RUNS: &str = "a chain of a rail's runs off the face names no run: a chain starts \
     from a run and is extended only by runs it found in the list of runs";

/// Why every vertex of a way round the face is there.
const WAY_VERTS: &str = "a way round the face's boundary lacks a vertex: a way starts with \
     its start vertex and pushes one vertex with each edge it takes";

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min` of two doubles.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `sm_PlaneOf`: the plane a planar surface lies on, by a point and its unit normal (an
/// `SmPlane`, or any other surface SMLib finds planar: a loft's planar wall); `None` when
/// it is not planar (`IsPlanar(SM_EFF_ZERO, &at, &normal)`).
///
/// # Errors
/// A [`BlendFailure::Defect`] (`SM_ERR`) for a zero normal; those of `IsPlanar`.
pub fn plane_of(k: &Kernel, surface: &Surface) -> Result<Option<(Point3, Vec3)>> {
    let planar = surface.is_planar(k, EFF_ZERO)?;
    if !planar.is_planar {
        return Ok(None);
    }
    let normal = planar.normal.unitize().map_err(|e| {
        Failure::new(OP, BlendFailure::Defect { why: PLANAR_NORMAL })
            .caused_by(e)
            .into_error()
    })?;
    Ok(Some((planar.point, normal)))
}

/// The plane of a cliff, with the normal facing the body's exterior.
pub fn outward_plane(k: &Kernel, body: &Brep, f: FaceId) -> Result<(Point3, Vec3)> {
    let missing = |input| SolidError::blend(OP, BlendFailure::CliffInputMissing { face: f, input });
    let surface = face::p2::surface(body, f)?.ok_or_else(|| missing(CliffInput::Surface))?;
    let (origin, normal) = plane_of(k, surface)?.ok_or_else(|| missing(CliffInput::Plane))?;
    let outer =
        face::p2::outer_faceuse(body, f)?.ok_or_else(|| missing(CliffInput::OutwardFaceUse))?;
    let orientation = crate::topology::edgeuse::p1::faceuse_orientation(body, outer)?;
    Ok((
        origin,
        if orientation == OrientType::Same {
            normal
        } else {
            -normal
        },
    ))
}

/// The exact analytic surface of a wall continued past a rim (a plane, or a cylinder or
/// cone), with its outward side facing the exterior of the body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ContinuedWall {
    /// A planar wall through `origin` with unit outward normal `outward`.
    Plane {
        /// A point of the plane.
        origin: Point3,
        /// The unit normal facing away from the material.
        outward: Vec3,
    },
    /// A conical wall (a cylinder for `tan_angle = 0`, as [`Implicit::Cone`]) about
    /// `(origin, axis)`; `material_inside` is true when the body's material lies inside the
    /// cone (an outer rim) and false when outside (a bore).
    Cone {
        /// The point of the axis where the radius is `radius`.
        origin: Point3,
        /// The unit axis.
        axis: Vec3,
        /// The radius at `origin`.
        radius: f64,
        /// The radius gained per length along `axis` (the tangent of the semi-angle).
        tan_angle: f64,
        /// Whether the body's material lies inside the cone.
        material_inside: bool,
    },
}

impl ContinuedWall {
    /// Reads a planar or analytic cylindrical or conical wall of `body` with its outward
    /// orientation. Returns `Ok(None)` for faces that are neither planar nor an analytic
    /// cylinder or cone that continues as itself.
    ///
    /// # Errors
    /// Propagates surface, orientation, and evaluation errors.
    pub fn of(k: &Kernel, body: &Brep, f: FaceId) -> Result<Option<Self>> {
        let Some(surface) = face::p2::surface(body, f)? else {
            return Ok(None);
        };
        let Some(outer) = face::p2::outer_faceuse(body, f)? else {
            return Ok(None);
        };
        let orientation = crate::topology::edgeuse::p1::faceuse_orientation(body, outer)?;
        if let Some((origin, normal)) = plane_of(k, surface)? {
            let outward = if orientation == OrientType::Same {
                normal
            } else {
                -normal
            };
            return Ok(Some(Self::Plane { origin, outward }));
        }
        if !OffsetSurface::continues_as_itself(surface) {
            return Ok(None);
        }
        let Some(support) = AnalyticSupport::of(surface) else {
            return Ok(None);
        };
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = support.implicit()
        else {
            return Ok(None);
        };
        let Ok(axis) = axis.unitize() else {
            return Ok(None);
        };
        let domain = face::p2::uv_domain(body, f)?;
        let mid = domain.evaluate(0.5, 0.5);
        let p = surface.evaluate_point(k, mid)?;
        let n_raw = surface.evaluate_normal(k, mid, Side::Left, Side::Left)?;
        let outward = if orientation == OrientType::Same {
            n_raw
        } else {
            -n_raw
        };
        let v = p - origin;
        let s = v.dot(axis);
        let radial = v - axis * s;
        let dot = radial.dot(outward);
        // (the face is on the cone's side of positive radius)
        let here = radius + tan_angle * s;
        if !(here.is_finite() && here > 0.0) || dot.abs() <= EFF_ZERO {
            return Ok(None);
        }
        Ok(Some(Self::Cone {
            origin,
            axis,
            radius,
            tan_angle,
            material_inside: dot > 0.0,
        }))
    }

    /// Signed distance of `point` into the exterior beyond this wall (positive outside the
    /// continued wall, negative on the material side).
    #[must_use]
    pub fn signed_outward_distance(&self, point: Point3) -> f64 {
        match *self {
            Self::Plane { origin, outward } => (point - origin).dot(outward),
            Self::Cone {
                origin,
                axis,
                radius,
                tan_angle,
                material_inside,
            } => {
                let v = point - origin;
                let s = v.dot(axis);
                let r = (v - axis * s).length();
                let out = (r - (radius + tan_angle * s)) / (1.0 + tan_angle * tan_angle).sqrt();
                if material_inside {
                    out
                } else {
                    -out
                }
            }
        }
    }

    /// The unit normal facing away from the material at the point of the continued wall
    /// nearest `point`; `None` on a cone's axis, where it has none.
    #[must_use]
    pub fn outward_normal(&self, point: Point3) -> Option<Vec3> {
        match *self {
            Self::Plane { outward, .. } => Some(outward),
            Self::Cone {
                origin,
                axis,
                tan_angle,
                material_inside,
                ..
            } => {
                let v = point - origin;
                let radial = (v - axis * v.dot(axis)).unitize().ok()?;
                let n = (radial - axis * tan_angle).unitize().ok()?;
                Some(if material_inside { n } else { -n })
            }
        }
    }

    /// Whether `other` is this wall: the same plane with the same outward side, or the same
    /// cylinder or cone (axes along one line, the same radius where `other`'s origin lies on
    /// it, the same opening per length along the axis, material on the same side), to `tol` in
    /// length and `tol` relative in direction and slope.
    #[must_use]
    pub fn same_as(&self, other: &Self, tol: f64) -> bool {
        match (*self, *other) {
            (
                Self::Plane { origin, outward },
                Self::Plane {
                    origin: o2,
                    outward: n2,
                },
            ) => {
                outward.dot(n2) > 0.0
                    && outward.cross(n2).length() <= tol
                    && (o2 - origin).dot(outward).abs() <= tol
            }
            (
                Self::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                    material_inside,
                },
                Self::Cone {
                    origin: o2,
                    axis: a2,
                    radius: r2,
                    tan_angle: t2,
                    material_inside: m2,
                },
            ) => {
                if material_inside != m2 || axis.cross(a2).length() > tol {
                    return false;
                }
                // `other`'s slope read along this wall's axis
                let t2_here = if axis.dot(a2) < 0.0 { -t2 } else { t2 };
                let v = o2 - origin;
                let s = v.dot(axis);
                let off_axis = (v - axis * s).length();
                off_axis <= tol
                    && (tan_angle - t2_here).abs() <= tol
                    && (radius + tan_angle * s - r2).abs() <= tol
            }
            _ => false,
        }
    }

    /// Unsigned distance of `point` from the infinite continued wall surface.
    #[must_use]
    pub fn distance(&self, point: Point3) -> f64 {
        self.signed_outward_distance(point).abs()
    }
}

/// Whether edge `e` of `eb` lies on the infinite continued wall `wall` within `tol`, checked
/// at five points along the edge (as [`edge_on_surface`] checks a face's surface).
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] for an edge without a curve; those of evaluation.
pub fn edge_on_continued_wall(
    k: &Kernel,
    eb: &Brep,
    e: EdgeId,
    wall: &ContinuedWall,
    tol: f64,
) -> Result<bool> {
    let curve = edge::curve(eb, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
    let ivl = edge::interval(eb, e)?;
    let mut on = true;
    let mut i = 0_u32;
    while i <= 4 && on {
        let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 4.0))?;
        i += 1;
        on = wall.distance(p) <= tol;
    }
    Ok(on)
}

/// Continues a cylindrical or conical wall face `f` of `body` ([`ContinuedWall::Cone`]) along
/// its axis so its analytic surface domain covers all `points` (plus a small axial margin) as
/// well as the face itself; of a cone, those on the face's side of its apex.
///
/// # Errors
/// Propagates surface continuation and evaluation errors.
pub fn continued_cone_covering(
    k: &Kernel,
    body: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    tan_angle: f64,
    points: &[Point3],
    tol: f64,
) -> Result<Surface> {
    let surface =
        face::p2::surface(body, f)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
    let domain = face::p2::uv_domain(body, f)?;
    let p_mid = surface.evaluate_point(k, domain.evaluate(0.5, 0.5))?;
    let v_mid = p_mid - origin;
    let s_mid = v_mid.dot(axis);
    let radial = (v_mid - axis * s_mid).unitize()?;
    let (mut s_min, mut s_max) = (s_mid, s_mid);
    for &p in points {
        let s = (p - origin).dot(axis);
        s_min = smos_min(s_min, s);
        s_max = smos_max(s_max, s);
    }
    let margin = 0.05 * smos_max(s_max - s_min, 1.0) + 10.0 * tol;
    let (mut s_lo, mut s_hi) = (s_min - margin, s_max + margin);
    // A cone ends at its apex: past it lies the other nappe, which is not the wall continued
    // (a conical pit whose apex the points' box reaches past). The extent asked for stops
    // there, on the face's side of the apex, where the radius `radius + tan_angle * s` is
    // positive. A face that ends short of the apex can still get a surface that runs past it:
    // the continuation grows by whole lengths of the face's own.
    if tan_angle > 0.0 {
        s_lo = smos_max(s_lo, -radius / tan_angle);
    } else if tan_angle < 0.0 {
        s_hi = smos_min(s_hi, -radius / tan_angle);
    }
    let at = |s: f64| origin + axis * s + radial * (radius + tan_angle * s);
    let targets = [at(s_lo), at(s_hi)];
    let continued =
        crate::blend::fillet_cliff_overflow::continued_surface(k, body, f, &targets, tol)?;
    if !continued.gap.is_finite() || continued.gap > 10.0 * tol {
        return Err(SolidError::blend(
            OP,
            BlendFailure::OverflowPointDoesNotDrop(OverflowDrop::ContinuedConeExtent),
        ));
    }
    Ok(continued.surface)
}

/// The points of conical wall `f` of `body`, continued along its axis, at the height of each of
/// `points` on that axis. The foot of a point off a cone lies at another height, further towards
/// the cone's wide end the further off the point is, so a wall continued to hold the feet need not
/// reach as far as the points do. Empty for any other face (a cylinder's feet lie at the points'
/// heights), and where one of the heights lies at the cone's apex or past it.
///
/// # Errors
/// Propagates surface, orientation, and evaluation errors.
pub fn cone_at_heights_of(
    k: &Kernel,
    body: &Brep,
    f: FaceId,
    points: &[Point3],
) -> Result<Vec<Point3>> {
    let Some(ContinuedWall::Cone {
        origin,
        axis,
        radius,
        tan_angle,
        ..
    }) = ContinuedWall::of(k, body, f)?
    else {
        return Ok(Vec::new());
    };
    if tan_angle.abs() <= EFF_ZERO {
        return Ok(Vec::new());
    }
    let surface =
        face::p2::surface(body, f)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
    let mid = surface.evaluate_point(k, face::p2::uv_domain(body, f)?.evaluate(0.5, 0.5))? - origin;
    let radial = (mid - axis * mid.dot(axis)).unitize()?;
    let mut on_wall = Vec::new();
    for &p in points {
        let s = (p - origin).dot(axis);
        let here = radius + tan_angle * s;
        if !(here.is_finite() && here > 0.0) {
            return Ok(Vec::new());
        }
        on_wall.push(origin + axis * s + radial * here);
    }
    Ok(on_wall)
}

/// `sm_DistanceToSurface`: the distance from `point` to face `f`'s surface: to its plane
/// when planar, else to the surface over its own natural domain (`BIG_DOUBLE` when the
/// drop fails).
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] (`SM_ERR_NULL_POINTER`) for a face without
/// surface; those of the drop.
pub fn distance_to_surface(k: &Kernel, b: &Brep, f: FaceId, point: Point3) -> Result<f64> {
    let surface =
        face::p2::surface(b, f)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
    if let Some((at, normal)) = plane_of(k, surface)? {
        return Ok((point - at).dot(normal).abs());
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    Ok(if dropped.success {
        dropped.gap
    } else {
        BIG_DOUBLE
    })
}

/// `sm_EdgeOnSurface`: whether edge `e` of `eb` lies on face `f` of `fb`'s surface: its
/// ends and three points between within `tol`.
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] (`SM_ERR_NULL_POINTER`) for an edge without curve;
/// those of the distances.
pub fn edge_on_surface(
    k: &Kernel,
    eb: &Brep,
    e: EdgeId,
    fb: &Brep,
    f: FaceId,
    tol: f64,
) -> Result<bool> {
    let curve = edge::curve(eb, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
    let ivl = edge::interval(eb, e)?;
    let mut on = true;
    let mut i = 0_u32;
    while i <= 4 && on {
        let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 4.0))?;
        i += 1;
        on = distance_to_surface(k, fb, f, p)? <= tol;
    }
    Ok(on)
}

/// Whether `curve` (over its natural interval) lies on the surface of face `f` of `fb`
/// within `tol`, at five points ([`edge_on_surface`] for a free curve).
///
/// # Errors
/// Those of the evaluation and of [`distance_to_surface`].
pub fn curve_on_surface(k: &Kernel, curve: &Curve, fb: &Brep, f: FaceId, tol: f64) -> Result<bool> {
    let ivl = curve.natural_interval();
    for i in 0..=4_u32 {
        let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 4.0))?;
        if distance_to_surface(k, fb, f, p)? > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `sm_Creases`: the curves where sheet face `sheet` of `sheet_b` meets face `f` of `fb`:
/// a planar face's plane sections it exactly (`CreatePlanarSectionCurves`), any other
/// surface meets it by SMLib's surface intersection over both faces' domains, its touching
/// points left out. The 3D curves.
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] (`SM_ERR_NULL_POINTER`) for a face without
/// surface; those of the section and the intersection.
pub fn creases(
    k: &Kernel,
    sheet_b: &mut Brep,
    sheet: FaceId,
    fb: &mut Brep,
    f: FaceId,
    tol: f64,
) -> Result<Vec<Curve>> {
    let sheet_surface = face::p2::surface(sheet_b, sheet)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .clone_for_evaluation()?;
    let other = face::p2::surface(fb, f)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .clone_for_evaluation()?;
    let sheet_domain = face::p2::uv_domain(sheet_b, sheet)?;
    if let Some((at, normal)) = plane_of(k, &other)? {
        let section = face_planar_section_curves(
            k,
            sheet_b,
            sheet,
            &sheet_surface,
            &sheet_domain,
            at,
            normal,
            Some(tol),
            None,
        )?;
        return Ok(section.curves_3d);
    }
    let other_domain = face::p2::uv_domain(fb, f)?;
    // both faces' surfaces through their faces' trimmed caches (the solve's boundary
    // curves), as upstream's surfaces reach their faces
    let mut sided = SidedFaceServices(vec![
        BrepFaceServices::new(sheet_b),
        BrepFaceServices::new(fb),
    ]);
    let all = sheet_surface.global_surface_intersect_with_context(
        k,
        [
            Some(SideObject(0, CacheObject::Surface(sheet))),
            Some(SideObject(1, CacheObject::Surface(f))),
        ],
        &mut sided,
        &sheet_domain,
        &other,
        &other_domain,
        [true, true],
        Some(tol),
        None,
    )?;
    let mut out = Vec::new();
    for (i, curve) in all.curves_3d.iter().enumerate() {
        if all.curve_types.get(i) == Some(&TsectCurveType::Touching) {
            continue;
        }
        out.push(curve.copy(k)?);
    }
    Ok(out)
}

/// The curves where sheet face `sheet` of `sheet_b` meets an already-continued free surface
/// `other` over `other`'s natural UV domain, excluding touching points.
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] for a sheet face without a surface; those of the
/// surface intersection.
pub fn creases_with_surface(
    k: &Kernel,
    sheet_b: &mut Brep,
    sheet: FaceId,
    other: &Surface,
    tol: f64,
) -> Result<Vec<Curve>> {
    let sheet_surface = face::p2::surface(sheet_b, sheet)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .clone_for_evaluation()?;
    let sheet_domain = face::p2::uv_domain(sheet_b, sheet)?;
    let other_domain = other.natural_uv_domain_with_nurb(k)?;
    let mut sided = SidedFaceServices(vec![BrepFaceServices::new(sheet_b)]);
    let all = sheet_surface.global_surface_intersect_with_context(
        k,
        [Some(SideObject(0, CacheObject::Surface(sheet))), None],
        &mut sided,
        &sheet_domain,
        other,
        &other_domain,
        [true, false],
        Some(tol),
        None,
    )?;
    let mut out = Vec::new();
    for (i, curve) in all.curves_3d.iter().enumerate() {
        if all.curve_types.get(i) == Some(&TsectCurveType::Touching) {
            continue;
        }
        out.push(curve.copy(k)?);
    }
    Ok(out)
}

/// `sm_PiecesInFace`: the pieces of `curve` that lie inside face `f` of `b` (its runs
/// classified in the face, `CurveOnClassify(TRUE, .., TRUE)`), as trimmed copies appended
/// to `pieces`. Runs along the face's boundary, or outside it, are left out, and so is a
/// run whose ends meet unless the curve is closed.
///
/// # Errors
/// Those of the classification, the evaluations and the trims.
pub fn pieces_in_face(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    tol: f64,
    pieces: &mut Vec<Curve>,
) -> Result<()> {
    pieces_classed(k, curve, b, f, tol, PointClassType::Face, pieces)
}

/// Not the fork's (WR-717, #2385): the pieces of `curve` that run along the boundary of
/// face `f` of `b`, within `tol` of its edges (its runs classified on an edge), as trimmed
/// copies appended to `pieces`; [`pieces_in_face`] leaves them out. A crease that runs
/// along an edge of the face it crosses is that edge.
///
/// # Errors
/// Those of the classification, the evaluations and the trims.
pub fn pieces_along_edges(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    tol: f64,
    pieces: &mut Vec<Curve>,
) -> Result<()> {
    pieces_classed(k, curve, b, f, tol, PointClassType::Edge, pieces)
}

/// The pieces of `curve` whose runs on face `f` of `b` classify as `class` (a run whose
/// ends meet is left out unless the curve is closed).
fn pieces_classed(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    tol: f64,
    class: PointClassType,
    pieces: &mut Vec<Curve>,
) -> Result<()> {
    let natural = curve.natural_interval();
    let runs = classify_free_curve_on_face(k, b, f, curve, natural, tol, true)?;
    for run in runs {
        if run.mid != class {
            continue;
        }
        let ivl = run.interval;
        let a = curve.evaluate_point(k, ivl.min())?;
        let bb = curve.evaluate_point(k, ivl.max())?;
        if a.distance(bb) <= tol && !curve.is_closed(k, &natural, tol)? {
            continue;
        }
        let mut piece = curve.copy(k)?;
        if ivl != piece.natural_interval() {
            let mut trim = ivl;
            piece.trim(k, &mut trim, TrimMode::Notify)?;
        }
        pieces.push(piece);
    }
    Ok(())
}

/// `sm_InMaterial`: whether `point` lies in the material of `b` (a solid region, not the
/// infinite one or a void), and whether it lies on its boundary
/// (`Point3DClassify(point, GetZoneTol3d(b), TRUE)`). Returns `(in, on_boundary)`.
///
/// The classification resolves `b`'s records under the B-rep's issued identity when it
/// has one (as the fillet session classifies against its bodies), else at id `0`.
///
/// # Errors
/// Those of the classification.
pub fn in_material(k: &Kernel, b: &mut Brep, point: Point3) -> Result<(bool, bool)> {
    Ok(match material_location(k, b, point)? {
        MaterialLocation::Inside => (true, false),
        MaterialLocation::Boundary => (false, true),
        MaterialLocation::Outside | MaterialLocation::Unknown => (false, false),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MaterialLocation {
    Inside,
    Outside,
    Boundary,
    Unknown,
}

/// Keep a proved void distinct from a boundary hit or an unclassified probe.
fn material_location(k: &Kernel, b: &mut Brep, point: Point3) -> Result<MaterialLocation> {
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let id = match b.notify_serial() {
        Some(serial) => BrepId::from_index(u32::try_from(serial).map_err(|_| {
            defect(
                "a B-rep's notification serial does not fit an id: a context issues serials \
                 up to `MAX_BREP_SERIAL` (2^26 - 1)",
            )
        })?),
        None => BrepId::from_index(0),
    };
    let class = BrepQuery::of_brep_with_id(id, b).point_3d_classify(k, b, point, zone, true)?;
    Ok(match (class.point_class(), class.object()) {
        (PointClassType::Region, Some(EntityRef::Region(region))) => {
            match crate::mass::integrator::properties::region_material(b, region) {
                Ok(true) => MaterialLocation::Inside,
                Ok(false) => MaterialLocation::Outside,
                Err(SolidError::UnsureRegion { .. }) => MaterialLocation::Unknown,
                Err(error) => return Err(error),
            }
        }
        (PointClassType::Region | PointClassType::Unknown, _) => MaterialLocation::Unknown,
        _ => MaterialLocation::Boundary,
    })
}

/// `sm_LoopCurve`: a curve of a loop, owned until a face takes it, and how it runs.
#[derive(Debug, Clone)]
pub struct LoopCurve {
    /// The curve.
    pub curve: Curve,
    /// How it runs in the loop.
    pub orient: OrientType,
}

/// `sm_Extension`: a support face continued to the rails that run past its foot into the
/// material: the loop on its plane (or curved surface when [`Self::surface`] is `Some`) and the
/// face's edges along that loop.
#[derive(Debug, Clone)]
pub struct Extension {
    /// A point of the face's plane (unused when `surface` is `Some`).
    pub at: Point3,
    /// The plane's unit normal (unused when `surface` is `Some`).
    pub normal: Vec3,
    /// For a curved (non-planar) face extension: the parent face's cloned surface.
    pub surface: Option<Surface>,
    /// The loop, as it runs.
    pub lp: Vec<LoopCurve>,
    /// The face's edges the loop runs along (the material it stops at).
    pub along: Vec<EdgeId>,
    /// Pieces of the face's edges it runs along, by their ends.
    pub along_pieces: Vec<(Point3, Point3)>,
    /// The lines from a chain's end to its foot, along a side edge's line (the walls beside
    /// meet the extension there): they lie on those walls, inside them.
    pub foot_runs: Vec<Curve>,
}

impl Extension {
    fn new(at: Point3, normal: Vec3) -> Self {
        Self {
            at,
            normal,
            surface: None,
            lp: Vec::new(),
            along: Vec::new(),
            along_pieces: Vec::new(),
            foot_runs: Vec::new(),
        }
    }

    fn on_surface(surface: Surface) -> Self {
        Self {
            at: Point3::ZERO,
            normal: Vec3::ZERO,
            surface: Some(surface),
            lp: Vec::new(),
            along: Vec::new(),
            along_pieces: Vec::new(),
            foot_runs: Vec::new(),
        }
    }
}

/// `sm_CurveEnds`: the two ends of a curve over its natural interval.
fn curve_ends(k: &Kernel, curve: &Curve) -> Result<(Point3, Point3)> {
    let ivl = curve.natural_interval();
    Ok((
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ))
}

/// `sm_AddCurve`: adds `curve` to `lp`, run from `from` to `to`.
fn add_curve(
    k: &Kernel,
    lp: &mut Vec<LoopCurve>,
    curve: Curve,
    from: Point3,
    to: Point3,
) -> Result<()> {
    let (start, end) = curve_ends(k, &curve)?;
    let same = start.distance(from) + end.distance(to);
    let opposite = start.distance(to) + end.distance(from);
    let orient = if same <= opposite {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    lp.push(LoopCurve { curve, orient });
    Ok(())
}

/// `sm_EdgeCurve`: a copy of the edge's curve over the edge's interval.
///
/// # Errors
/// [`BlendFailure::OverflowInputMissing`] (`SM_ERR_NULL_POINTER`) for an edge without curve;
/// those of the copy and the trim.
pub fn edge_curve(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Curve> {
    let curve = edge::curve(b, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
    let mut copy = curve.copy(k)?;
    let ivl = edge::interval(b, e)?;
    if ivl != copy.natural_interval() {
        let mut trim = ivl;
        copy.trim(k, &mut trim, TrimMode::Notify)?;
    }
    Ok(copy)
}

/// The start and end vertices of an edge (`GetStartVertex`, `GetEndVertex`).
fn ends_of(b: &Brep, e: EdgeId) -> Result<(VertexId, VertexId)> {
    let s =
        edge::start_vertex(b, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeStartVertex))?;
    let t = edge::end_vertex(b, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeEndVertex))?;
    Ok((s, t))
}

/// `sm_SideLineThrough`: the side edge of face `f` whose line holds `point` (a straight
/// edge of the face that is not blended, `point` within `tol` of the line it lies on), and
/// its end nearer `point`. Empty when none. Edges that lie on one line, a side the face's
/// boundary leaves and comes back to (round the opening of a boss flush with the side,
/// SolidCraft #36045), give the nearest on each side of `point`: two when it lies in the gap
/// between them. [`BlendFailure::ExtensionEndOnTwoSideLines`] (`SM_ERR`) for two lines.
fn side_lines_through(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    point: Point3,
    blended: &[EdgeId],
    tol: f64,
) -> Result<Vec<(EdgeId, VertexId)>> {
    // the lines that hold the point, each with its distance from it
    let mut found: Vec<(f64, EdgeId, VertexId)> = Vec::new();
    // the ends of each line's edge
    let mut spans: Vec<[Point3; 2]> = Vec::new();
    for e in face::p4::edges(b, f, None, false, None)? {
        if blended.contains(&e) {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        // (its line is only run on past its end, so a narrow bend along the edge does not count)
        if !curve.may_be_linear(k, EFF_ZERO)? {
            continue;
        }
        let (sv, ev) = ends_of(b, e)?;
        let (a, bb) = (vertex::point(b, sv)?, vertex::point(b, ev)?);
        let dir = bb - a;
        let len = dir.length();
        if len <= tol {
            continue;
        }
        let dir = dir / len;
        let to = point - a;
        let off = to - dir * to.dot(dir);
        if off.length() > tol {
            continue;
        }
        let foot = if point.distance(a) <= point.distance(bb) {
            sv
        } else {
            ev
        };
        found.push((off.length(), e, foot));
        spans.push([a, bb]);
    }
    if found.len() > 1 {
        if let Some(sides) = sides_on_one_line(b, point, &found, &spans, tol)? {
            return Ok(sides);
        }
    }
    // Not the fork's (SolidCraft #27668): a point just past a vertex of the face on one
    // edge's line lies within `tol` of the line of the next edge there too. Two lines that
    // share the foot are told apart by which holds the point (the other's distance from it
    // is the point's run past the vertex, seen across that line): the nearer by more than a
    // hundredth of `tol`. Two lines as near as that are still two.
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    match found.as_slice() {
        [] => Ok(Vec::new()),
        [(_, e, foot)] => Ok(vec![(*e, *foot)]),
        [(d0, e, foot), (d1, _, other), ..] if foot == other && d1 - d0 > 0.01 * tol => {
            Ok(vec![(*e, *foot)])
        }
        _ => Err(SolidError::blend(
            OP,
            BlendFailure::ExtensionEndOnTwoSideLines,
        )),
    }
}

/// Of side edges `found` through `point` (`spans` their ends) that all lie within `tol` of
/// one line, the one with the nearest foot on each side of `point` along it. `None` when
/// they lie on different lines, or when two of them share a foot this picks.
fn sides_on_one_line(
    b: &Brep,
    point: Point3,
    found: &[(f64, EdgeId, VertexId)],
    spans: &[[Point3; 2]],
    tol: f64,
) -> Result<Option<Vec<(EdgeId, VertexId)>>> {
    // the line of the longest edge, the one its ends place best
    let Some(&[a, bb]) = spans
        .iter()
        .max_by(|p, q| p[0].distance(p[1]).total_cmp(&q[0].distance(q[1])))
    else {
        return Ok(None);
    };
    let dir = (bb - a) / a.distance(bb); // longer than `tol`: shorter edges are not found
    let off_line = |q: Point3| {
        let to = q - a;
        (to - dir * to.dot(dir)).length()
    };
    if spans.iter().flatten().any(|&q| off_line(q) > tol) {
        return Ok(None);
    }
    let mut before: Option<(f64, EdgeId, VertexId)> = None;
    let mut after: Option<(f64, EdgeId, VertexId)> = None;
    for &(_, e, foot) in found {
        let along = (vertex::point(b, foot)? - point).dot(dir);
        let slot = if along < 0.0 { &mut before } else { &mut after };
        if slot.is_none_or(|(nearest, ..)| along.abs() < nearest) {
            *slot = Some((along.abs(), e, foot));
        }
    }
    let sides: Vec<(EdgeId, VertexId)> = [before, after]
        .into_iter()
        .flatten()
        .map(|(_, e, foot)| (e, foot))
        .collect();
    let shared = sides
        .iter()
        .any(|&(e, foot)| found.iter().any(|&(_, o, at)| o != e && at == foot));
    Ok((!shared).then_some(sides))
}

/// The side edges of conical or cylindrical wall `f`, continued as `wall`, whose curve run on past
/// its end holds `point` (on the wall): an edge the wall shares with a planar face, run on along
/// the section of the two surfaces. Each with its end nearer `point`, which `point` lies past
/// along the wall's axis, and the section from there to `point`. The edges at both sides of a
/// notch in one flat face lie on one section; the nearest end is the one the wall runs on from.
fn side_section_through(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    wall: &ContinuedWall,
    point: Point3,
    blended: &[EdgeId],
    tol: f64,
) -> Result<Option<(EdgeId, VertexId, Curve)>> {
    let ContinuedWall::Cone {
        origin,
        axis,
        radius,
        tan_angle,
        ..
    } = *wall
    else {
        return Ok(None);
    };
    let height = |p: Point3| (p - origin).dot(axis);
    let mut nearest: Option<(f64, EdgeId, VertexId, Point3, Vec3)> = None;
    for e in face::p4::edges(b, f, None, false, None)? {
        if blended.contains(&e) {
            continue;
        }
        let mut beside = edge::faces(b, e, None)?.into_iter().filter(|&g| g != f);
        let (Some(flat), None) = (beside.next(), beside.next()) else {
            continue;
        };
        let Some(surface) = face::p2::surface(b, flat)? else {
            continue;
        };
        let Some((at, normal)) = plane_of(k, surface)? else {
            continue;
        };
        if (point - at).dot(normal).abs() > tol {
            continue;
        }
        let (sv, ev) = ends_of(b, e)?;
        let (a, bb) = (vertex::point(b, sv)?, vertex::point(b, ev)?);
        let (foot, foot_at, other) = if point.distance(a) <= point.distance(bb) {
            (sv, a, bb)
        } else {
            (ev, bb, a)
        };
        let past = height(point) - height(foot_at);
        if past * (height(other) - height(foot_at)) >= 0.0 {
            continue;
        }
        let d = point.distance(foot_at);
        if nearest.is_none_or(|(n, ..)| d < n) {
            nearest = Some((d, e, foot, foot_at, normal));
        }
    }
    let Some((_, e, foot, foot_at, normal)) = nearest else {
        return Ok(None);
    };
    let off_axis = |p: Point3| (p - origin) - axis * height(p);
    let arc = conic_arc(
        |p| {
            let here = radius + tan_angle * height(p);
            off_axis(p).dot(off_axis(p)) - here * here
        },
        |p| off_axis(p) - axis * (tan_angle * (radius + tan_angle * height(p))),
        |p, t| wall.distance(p) <= t,
        normal,
        foot_at,
        point,
        EFF_ZERO,
    );
    let curve = match arc {
        Some(points) => Curve::from(BSplineCurve::from_nurb(
            crate::nurbs::crv_basic::Curve::new(
                points
                    .iter()
                    .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                    .collect(),
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )?,
            3,
            false,
        )),
        // a section as flat as a line within `tol`
        None if wall.distance((foot_at + point) * 0.5) <= tol => {
            Curve::from(BSplineCurve::create_line_segment(3, foot_at, point)?)
        }
        None => return Ok(None),
    };
    Ok(Some((e, foot, curve)))
}

/// Not the fork's (SolidCraft #42145): the edge that carries the boundary of the planar face `f` on
/// past one of its vertices to `point`, in the face's own plane, and that vertex. A plate over a
/// hole has such an edge: the hole's mouth in the plate's underside runs on from the free part of
/// that underside round the part that stands on the block, where a blend of the hole's edge lays it
/// open. Straight edges of the face carry on along their lines instead ([`side_lines_through`]).
/// `None` when no edge does, or more than one.
fn edge_run_on_through(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    point: Point3,
    blended: &[EdgeId],
    tol: f64,
) -> Result<Option<(EdgeId, VertexId)>> {
    let surface = face::p2::surface(b, f)?;
    let Some((origin, normal)) = surface.map(|s| plane_of(k, s)).transpose()?.flatten() else {
        return Ok(None);
    };
    let plane = Implicit::Plane { origin, normal };
    let own = face::p4::edges(b, f, None, false, None)?;
    let mut found = None;
    for v in face::p4::vertices(b, f, None, false, None)? {
        for e in vertex::edges(b, v, None)? {
            if own.contains(&e) || blended.contains(&e) {
                continue;
            }
            let curve = edge_curve(k, b, e)?;
            let dropped = curve.drop_point(
                k,
                &curve.natural_interval(),
                point,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if !dropped.success || dropped.distance > tol {
                continue;
            }
            let Some(piece) = edge_piece(k, b, e, vertex::point(b, v)?, point, tol)? else {
                continue;
            };
            // the whole of it in the plane, not only points of it: it bounds the face laid open
            let Some(net) = b_spline_part(k, &piece)? else {
                continue;
            };
            if curve_off_bound(&net, &plane)?.is_none_or(|off| off > tol) {
                continue;
            }
            if found.replace((e, v)).is_some() {
                return Ok(None);
            }
        }
    }
    Ok(found)
}

/// `sm_OffRun`: a run of a kept rail off its support face, in the material: its curve, and
/// at each end the sheet vertex it ends at (where the rail ends there) or the face's edge
/// it crosses there.
#[derive(Debug, Clone)]
struct OffRun {
    curve: Curve,
    ends: [Point3; 2],
    vertices: [Option<VertexId>; 2],
    crosses: [Option<EdgeId>; 2],
}

/// The drop of `point` onto `curve` over its natural interval (`DropPoint(.., NULL,
/// SM_BIG_DOUBLE, NULL, ..)`): its parameter, or [`BlendFailure::OverflowPointDoesNotDrop`]
/// (`SM_ERR`) when it fails or lies more than `10 tol` off.
fn param_on(k: &Kernel, curve: &Curve, point: Point3, tol: f64) -> Result<f64> {
    let dropped = curve.drop_point(
        k,
        &curve.natural_interval(),
        point,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success || dropped.distance > 10.0 * tol {
        return Err(SolidError::blend(
            OP,
            BlendFailure::OverflowPointDoesNotDrop(OverflowDrop::EdgePieceEndOntoEdge),
        ));
    }
    Ok(dropped.parameter)
}

/// `sm_EdgePiece`: a copy of edge `e`'s curve from `from` to `to` (both on it); `None` for
/// a piece of no length.
fn edge_piece(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    from: Point3,
    to: Point3,
    tol: f64,
) -> Result<Option<Curve>> {
    let mut curve = edge_curve(k, b, e)?;
    let t = [
        param_on(k, &curve, from, tol)?,
        param_on(k, &curve, to, tol)?,
    ];
    let [t0, t1] = t;
    let mut ivl = Extent1d::new();
    ivl.set_min_max(smos_min(t0, t1), smos_max(t0, t1))?;
    if ivl.length() <= EFF_ZERO {
        return Ok(None);
    }
    if ivl != curve.natural_interval() {
        curve.trim(k, &mut ivl, TrimMode::Notify)?;
    }
    Ok(Some(curve))
}

/// `sm_EdgeArcs`: the pieces of edge `e` from `from` to `to` (both on it), each way along
/// it that does not leave it: the one between them, and round through its vertex as well
/// where it closes on itself.
fn edge_arcs(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    from: Point3,
    to: Point3,
    tol: f64,
) -> Result<Vec<Vec<Curve>>> {
    let curve = edge_curve(k, b, e)?;
    let all = curve.natural_interval();
    let t = [
        param_on(k, &curve, from, tol)?,
        param_on(k, &curve, to, tol)?,
    ];
    let [t0, t1] = t;
    let (lo, hi) = (smos_min(t0, t1), smos_max(t0, t1));
    let piece = |a: f64, bb: f64, arc: &mut Vec<Curve>| -> Result<()> {
        if bb - a <= EFF_ZERO * smos_max(1.0, all.length()) {
            return Ok(());
        }
        let mut p = curve.copy(k)?;
        let ivl = Extent1d::from_min_max(a, bb);
        if ivl != p.natural_interval() {
            let mut trim = ivl;
            p.trim(k, &mut trim, TrimMode::Notify)?;
        }
        arc.push(p);
        Ok(())
    };
    let mut arcs = Vec::new();
    // as the arc runs from `from`: from t0 to t1
    let mut between = Vec::new();
    piece(lo, hi, &mut between)?;
    if t0 > t1 {
        between.reverse();
    }
    arcs.push(between);
    let (sv, ev) = ends_of(b, e)?;
    if sv == ev {
        let mut to_end = Vec::new();
        let mut from_start = Vec::new();
        piece(hi, all.max(), &mut to_end)?;
        piece(all.min(), lo, &mut from_start)?;
        // from t0 round through the vertex to t1
        let round = if t0 >= t1 {
            to_end.into_iter().chain(from_start).collect()
        } else {
            from_start.into_iter().chain(to_end).collect()
        };
        arcs.push(round);
    }
    Ok(arcs)
}

/// Determines whether an extension's candidate loop `lp` is oriented anticlockwise with
/// respect to the parent face `f`'s natural surface normal (`OrientType::Same`), from exact
/// boundary-edge topology and curve tangents (no sampled polygon).
///
/// On `f`'s `OrientType::Same` faceuse, `f` lies on the left of every non-seam boundary edgeuse.
/// An extension face adjacent to `f` outside `f` therefore lies on the left of `lp` (anticlockwise
/// w.r.t. the surface normal) iff `lp` traverses each shared non-seam boundary edge opposite to
/// `f`'s `OrientType::Same` edgeuse. Returns `None` if no non-seam boundary edge establishes the
/// orientation or if two boundary pieces disagree.
fn loop_ccw_outside_face(
    k: &Kernel,
    target: &Brep,
    same_fu_eus: &[EdgeuseId],
    boundary: &[(EdgeId, usize)],
    lp: &[LoopCurve],
) -> Result<Option<bool>> {
    let mut decided: Option<bool> = None;
    for &(e, lp_idx) in boundary {
        let mut matched: Option<EdgeuseId> = None;
        let mut multiple = false;
        for &eu in same_fu_eus {
            if eu1::edge(target, eu)? == Some(e) {
                if matched.is_some() {
                    multiple = true;
                    break;
                }
                matched = Some(eu);
            }
        }
        // Skip seam/slit edges (two opposite edgeuses on the same faceuse) and edges not on `f`.
        let (Some(eu), false) = (matched, multiple) else {
            continue;
        };
        let Some(lp_curve) = lp.get(lp_idx) else {
            return Ok(None);
        };
        let lp_ivl = lp_curve.curve.natural_interval();
        let d_lp = lp_curve
            .curve
            .evaluate(k, lp_ivl.evaluate(0.5), 1, true, false)?;
        let [p_mid, d1_lp, ..] = *d_lp.as_slice() else {
            return Ok(None);
        };
        let t_loop_raw = if lp_curve.orient == OrientType::Same {
            d1_lp
        } else {
            -d1_lp
        };
        let Ok(t_loop) = t_loop_raw.unitize() else {
            return Ok(None);
        };
        let e_curve =
            edge::curve(target, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
        let e_ivl = edge::interval(target, e)?;
        let dropped = e_curve.drop_point(
            k,
            &e_ivl,
            p_mid,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success {
            return Ok(None);
        }
        let d_e = e_curve.evaluate(k, dropped.parameter, 1, true, false)?;
        let [_, d1_e, ..] = *d_e.as_slice() else {
            return Ok(None);
        };
        let eu_orient = eu1::orientation(target, eu)?;
        let t_eu_raw = if eu_orient == OrientType::Same {
            d1_e
        } else {
            -d1_e
        };
        let Ok(t_eu) = t_eu_raw.unitize() else {
            return Ok(None);
        };
        let dot = t_loop.dot(t_eu);
        if dot.abs() <= 0.5 {
            return Ok(None);
        }
        let piece_ccw = dot < 0.0;
        if let Some(prev) = decided {
            if prev != piece_ccw {
                return Ok(None);
            }
        } else {
            decided = Some(piece_ccw);
        }
    }
    Ok(decided)
}

/// Reverses a loop in place, flipping every curve's traversal orientation.
fn reverse_loop(lp: &mut [LoopCurve]) {
    lp.reverse();
    for c in lp {
        c.orient = if c.orient == OrientType::Same {
            OrientType::Opposite
        } else {
            OrientType::Same
        };
    }
}

/// The points [`loop_polygon`] takes on each curve of a loop, from its start.
const LOOP_CURVE_POINTS: u32 = 16;

/// `sm_LoopPolygon`: a loop's sampled polygon on the plane `(at, x, y)`, in order (16
/// points per curve, its end left out).
fn loop_polygon(
    k: &Kernel,
    lp: &[LoopCurve],
    at: Point3,
    x: Vec3,
    y: Vec3,
    uv: &mut Vec<Point2>,
) -> Result<()> {
    for c in lp {
        let ivl = c.curve.natural_interval();
        for i in 0..LOOP_CURVE_POINTS {
            let t = if c.orient == OrientType::Same {
                f64::from(i) / f64::from(LOOP_CURVE_POINTS)
            } else {
                1.0 - f64::from(i) / f64::from(LOOP_CURVE_POINTS)
            };
            let p = c.curve.evaluate_point(k, ivl.evaluate(t))?;
            let d = p - at;
            uv.push(Point2::new(d.dot(x), d.dot(y)));
        }
    }
    Ok(())
}

/// `a[1]` when `second`, else `a[0]`.
const fn pick<T: Copy>(a: &[T; 2], second: bool) -> T {
    if second {
        a[1]
    } else {
        a[0]
    }
}

/// The signed area of a polygon (twice it: `sum a.x b.y - b.x a.y`).
fn twice_area(uv: &[Point2]) -> f64 {
    let mut area = 0.0;
    for (p, a) in uv.iter().enumerate() {
        if let Some(bb) = uv.get((p + 1) % uv.len()) {
            area += a.x * bb.y - bb.x * a.y;
        }
    }
    area
}

/// `sm_PlaneAxes`: axes in the plane square to `normal`.
fn plane_axes(normal: Vec3) -> Result<(Vec3, Vec3)> {
    let mut axis = Vec3::new(1.0, 0.0, 0.0);
    if normal.y.abs() < normal.x.abs() && normal.y.abs() <= normal.z.abs() {
        axis = Vec3::new(0.0, 1.0, 0.0);
    } else if normal.z.abs() < normal.x.abs() {
        axis = Vec3::new(0.0, 0.0, 1.0);
    }
    let x = normal.cross(axis).unitize().map_err(|e| {
        Failure::new(OP, BlendFailure::Defect { why: PLANE_AXIS })
            .caused_by(e)
            .into_error()
    })?;
    let y = normal.cross(x);
    Ok((x, y))
}

/// A kept rail of the sheet that lies on the face [`extend`] continues: its curve over its
/// interval ([`edge_curve`]) and its start and end vertices in the sheet.
#[derive(Debug, Clone)]
pub struct Rail {
    /// The rail's curve over its edge's interval.
    pub curve: Curve,
    /// Its start vertex in the sheet.
    pub start: VertexId,
    /// Its end vertex in the sheet.
    pub end: VertexId,
    /// The start vertex's point.
    pub start_point: Point3,
    /// The end vertex's point.
    pub end_point: Point3,
}

/// What [`extend`] makes of one face.
#[derive(Debug)]
pub enum ExtendOutcome {
    /// The extensions (none when no rail runs off the face into the material).
    Extended(Vec<Extension>),
    /// Not an extension this builds: the fork's `rcWhy`.
    Refused(&'static str),
}

/// A way round the face's boundary: its edges and the vertices between them.
struct Way {
    edges: Vec<EdgeId>,
    verts: Vec<VertexId>,
}

/// Underlying surface representation used while building extension loops for a face.
enum ExtendSurface {
    Planar {
        at: Point3,
        normal: Vec3,
        x: Vec3,
        y: Vec3,
        /// Whether `normal` is the surface's own normal (not its reverse).
        natural: bool,
        /// The edge uses of the outer loop of the face's `OrientType::Same` face use.
        outer_eus: Vec<EdgeuseId>,
    },
    Curved {
        surface: Box<Surface>,
        natural: Extent2d,
        same_fu_eus: Vec<EdgeuseId>,
    },
}

/// The ways round a face's boundary (`face_edges`) from a chain's end to its start: from a
/// foot vertex, or from a crossing to either end of the edge crossed, on along edges that are
/// neither blended nor side edges, to the start's foot or crossed edge. `crosses` and
/// `side_lines` hold the chain's start and end: the edge it crosses, or its side edge and foot.
fn ways_round(
    target: &Brep,
    face_edges: &[EdgeId],
    blended: &[EdgeId],
    crosses: [Option<EdgeId>; 2],
    side_lines: [Option<(EdgeId, VertexId)>; 2],
) -> Result<Vec<Way>> {
    let sides = side_lines.map(|side| side.map(|(e, _)| e));
    let feet = side_lines.map(|side| side.map(|(_, foot)| foot));
    let mut ways: Vec<Way> = Vec::new();
    let mut starts: Vec<VertexId> = Vec::new();
    match (feet[1], crosses[1]) {
        (Some(foot), _) => starts.push(foot),
        (None, Some(c)) => {
            let (s, t) = ends_of(target, c)?;
            starts.push(s);
            starts.push(t);
        }
        (None, None) => {
            return Err(null_defect(
                "a chain's end neither crosses the face's boundary nor has a side line's \
                 foot: an end that crosses no edge either finds its side line's foot or \
                 the extension is refused before the ways are walked",
            ))
        }
    }
    let touches = |e: EdgeId, v: VertexId| -> Result<bool> {
        let (s, t) = ends_of(target, e)?;
        Ok(s == v || t == v)
    };
    for &start in &starts {
        // a start edge's own direction, from a foot: each edge at it
        let mut firsts: Vec<Option<EdgeId>> = Vec::new();
        if feet[1].is_some() {
            for &e in face_edges {
                if Some(e) != sides[0]
                    && Some(e) != sides[1]
                    && !blended.contains(&e)
                    && touches(e, start)?
                {
                    firsts.push(Some(e));
                }
            }
        } else {
            firsts.push(None); // leaving the crossed edge at `start`
        }
        for first_edge in firsts {
            let mut way = Way {
                edges: Vec::new(),
                verts: vec![start],
            };
            let mut at_v = start;
            let mut from = if first_edge.is_none() {
                crosses[1]
            } else {
                None
            };
            let mut next = first_edge;
            let mut done = false;
            let mut steps = 0;
            while steps <= face_edges.len() && !done {
                steps += 1;
                // arrived: at the start's foot, or at an end of the edge the start
                // crosses
                if next.is_none() {
                    let at_foot = feet[0] == Some(at_v);
                    let at_cross = match (crosses[0], from) {
                        (Some(c0), Some(fr)) => fr != c0 && touches(c0, at_v)?,
                        _ => false,
                    };
                    if at_foot || at_cross {
                        done = true;
                        break;
                    }
                }
                if next.is_none() {
                    for &e in face_edges {
                        if Some(e) == from
                            || Some(e) == sides[0]
                            || Some(e) == sides[1]
                            || blended.contains(&e)
                            || Some(e) == crosses[1]
                            || !touches(e, at_v)?
                        {
                            continue;
                        }
                        if next.is_some() {
                            next = None; // a branch: no one way
                            break;
                        }
                        next = Some(e);
                    }
                    if next.is_none() {
                        break;
                    }
                }
                let Some(e) = next else {
                    break;
                };
                if crosses[0] == Some(e) {
                    done = true; // the start's crossing lies on this edge
                    break;
                }
                way.edges.push(e);
                at_v = edge::other_vertex(target, e, Some(at_v))?
                    .ok_or_else(|| input_missing(OverflowInput::EdgeOtherVertex))?;
                way.verts.push(at_v);
                from = Some(e);
                next = None;
            }
            if done {
                ways.push(way);
            }
        }
    }

    // Not the fork's (SolidCraft #27668): no way round, and one of the two side edges
    // itself runs from one end's foot to the other's (an end rib of a blend left open
    // at an end of mixed convexity, on the end face continued into the material: from
    // its rail's end on the side edge's line continued, to its other rail's end on the
    // line of the end face's edge with the blend's other face; the two edges meet at
    // the blended edge's end): the way is back along that side edge
    if ways.is_empty() {
        if let (Some(f0), Some(f1)) = (feet[0], feet[1]) {
            for side in sides.iter().flatten() {
                let (s, t) = ends_of(target, *side)?;
                if f0 != f1 && ((s == f1 && t == f0) || (s == f0 && t == f1)) {
                    ways.push(Way {
                        edges: vec![*side],
                        verts: vec![f1, f0],
                    });
                    break;
                }
            }
        }
    }
    Ok(ways)
}

/// `sm_Extend`: the extension of the planar support face `f` of `target` to the kept
/// rails on its plane that run off it into the material: a chamfer's leg past its wall's
/// foot (the wall carries on down to the leg), an end rib under a lip standing on the end
/// face (the end face carries on under the lip). Each chain of such runs ends where it
/// crosses the face's boundary, or at a vertex of the sheet on the line of a side edge of
/// the face (the walls beside it meet it there), joined to that edge's end along its line.
/// Where a boss's opening splits that side into edges on one line and the end lies in the gap,
/// either edge may be the one joined.
/// The loop runs along the chain and back along the face's boundary, off the blended and
/// side edges, the way round whose inside, beside the chain, lies in the material.
///
/// # Errors
/// [`BlendFailure::ExtensionEndOnTwoSideLines`] for two side lines through a chain's end,
/// [`BlendFailure::NoBlendedEdgeNearExtension`] for a chain that no blended edge drops onto,
/// [`BlendFailure::OverflowPointDoesNotDrop`] for a piece of an edge its end is not on and
/// [`BlendFailure::OverflowInputMissing`] for a face without surface or an edge without
/// curve or vertex (all `SM_ERR`, the last `SM_ERR_NULL_POINTER`); a
/// [`BlendFailure::Defect`] for a zero axis or tangent; those of the classifications, drops,
/// copies and trims.
///
/// `allow_curved` extends a face that is not planar over its own surface; `end_wall` extends a
/// cylindrical or conical one over that surface continued along its axis (SolidCraft #36046: the
/// wall a round ends on, whose foot lies above the round's rail), and its side edges on flat faces
/// along the sections of the two surfaces ([`side_section_through`]).
///
/// Crate-private: its rails come only from the trim at creases, which keeps the sheet's
/// rails that lie on the face (`edge_on_surface`), so no caller hands it the rail off the
/// plane its tangent Defect names.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one fork routine
pub fn extend(
    k: &Kernel,
    target: &mut Brep,
    f: FaceId,
    rails: &[Rail],
    blended: &[EdgeId],
    tol: f64,
    continued_rim: Option<&std::collections::BTreeSet<EdgeId>>,
    allow_curved: bool,
    end_wall: bool,
) -> Result<ExtendOutcome> {
    let fills_void = continued_rim.is_some();
    let allow_curved = allow_curved || end_wall;
    // the runs of the rails off the face, in the material
    let mut runs: Vec<OffRun> = Vec::new();
    for rail in rails {
        let curve = &rail.curve;
        let all = curve.natural_interval();
        let classes = classify_free_curve_on_face(k, target, f, curve, all, tol, true)?;
        let n_classes = classes.len();
        for (ci, class) in classes.iter().enumerate() {
            if class.mid != PointClassType::Unknown {
                continue;
            }
            let mut run = class.interval;
            let mut start_class = class.start;
            let mut end_class = class.end;
            // A crease on a continued cliff that meets the rim tangentially (such as a torus
            // round tangent to the top face) stays within `tol` of the rim edge for a short
            // tip before the exact rail endpoint, so `classify_free_curve_on_face` marks that
            // tip as `Edge` on the rim. Absorb leading/trailing rim-edge tips back to the
            // curve's exact ends so the extension meets the imprinted rim edge without a gap.
            if let Some(rim) = continued_rim {
                let on_rim_edge = |(pc, id): (PointClassType, Option<EdgeId>)| match pc {
                    PointClassType::Edge => id.is_some_and(|edge_id| rim.contains(&edge_id)),
                    PointClassType::Vertex => true,
                    _ => false,
                };
                if let (PointClassType::Edge, Some(e)) = start_class {
                    if rim.contains(&e) && ci > 0 {
                        let mut k0 = ci;
                        while k0 > 0 {
                            let Some(prev) = classes.get(k0 - 1) else {
                                break;
                            };
                            if prev.mid == PointClassType::Edge
                                && on_rim_edge(prev.start)
                                && on_rim_edge(prev.end)
                            {
                                k0 -= 1;
                            } else {
                                break;
                            }
                        }
                        if k0 == 0 {
                            if let Some(first) = classes.first() {
                                run = Extent1d::from_min_max(first.interval.min(), run.max());
                                start_class = match first.start {
                                    (PointClassType::Edge, Some(e0)) if rim.contains(&e0) => {
                                        (PointClassType::Edge, Some(e0))
                                    }
                                    _ => (PointClassType::Edge, Some(e)),
                                };
                            }
                        }
                    }
                }
                if let (PointClassType::Edge, Some(e)) = end_class {
                    if rim.contains(&e) && ci + 1 < n_classes {
                        let mut k1 = ci + 1;
                        while k1 < n_classes {
                            let Some(next) = classes.get(k1) else {
                                break;
                            };
                            if next.mid == PointClassType::Edge
                                && on_rim_edge(next.start)
                                && on_rim_edge(next.end)
                            {
                                k1 += 1;
                            } else {
                                break;
                            }
                        }
                        if k1 == n_classes {
                            if let Some(last) = classes.last() {
                                run = Extent1d::from_min_max(run.min(), last.interval.max());
                                end_class = match last.end {
                                    (PointClassType::Edge, Some(e1)) if rim.contains(&e1) => {
                                        (PointClassType::Edge, Some(e1))
                                    }
                                    _ => (PointClassType::Edge, Some(e)),
                                };
                            }
                        }
                    }
                }
            }
            let a = curve.evaluate_point(k, run.min())?;
            let bb = curve.evaluate_point(k, run.max())?;
            if a.distance(bb) <= tol {
                continue;
            }
            let mid = curve.evaluate_point(k, run.evaluate(0.5))?;
            let (inside, _) = in_material(k, target, mid)?;
            if inside == fills_void {
                continue;
            }
            let mut off = curve.copy(k)?;
            if run != off.natural_interval() {
                let mut trim = run;
                off.trim(k, &mut trim, TrimMode::Notify)?;
            }
            let mut piece = OffRun {
                curve: off,
                ends: [a, bb],
                vertices: [None, None],
                crosses: [None, None],
            };
            let classes_at = [start_class, end_class];
            let params = [run.min(), run.max()];
            for (slot, (&t, &(pc, cross))) in params.iter().zip(classes_at.iter()).enumerate() {
                let near = EFF_ZERO_SQRT * smos_max(1.0, all.length());
                let rail_end = if (t - all.min()).abs() <= near {
                    Some((rail.start, rail.start_point))
                } else if (t - all.max()).abs() <= near {
                    Some((rail.end, rail.end_point))
                } else {
                    None
                };
                let end = piece.ends.get(slot).copied().unwrap_or(Vec3::UNDEF);
                if pc == PointClassType::Edge
                    && cross.is_some_and(|e| {
                        allow_curved || continued_rim.is_some_and(|rim| rim.contains(&e))
                    })
                {
                    if let Some(crossing) = piece.crosses.get_mut(slot) {
                        *crossing = cross;
                    }
                    continue;
                }
                match rail_end {
                    Some((v, p)) if p.distance(end) <= 10.0 * tol => {
                        if let Some(s) = piece.vertices.get_mut(slot) {
                            *s = Some(v);
                        }
                    }
                    _ => {
                        if pc == PointClassType::Edge {
                            if let Some(s) = piece.crosses.get_mut(slot) {
                                *s = cross;
                            }
                        }
                    }
                }
                if piece.vertices.get(slot).copied().flatten().is_none()
                    && piece.crosses.get(slot).copied().flatten().is_none()
                {
                    return Ok(ExtendOutcome::Refused(
                        "Fillet Error: a blend's rail runs off a face into the material across a vertex of the face",
                    ));
                }
            }
            runs.push(piece);
        }
    }
    if runs.is_empty() {
        return Ok(ExtendOutcome::Extended(Vec::new()));
    }

    let surface =
        face::p2::surface(target, f)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
    let ext_surf = match plane_of(k, surface)? {
        Some((at, normal)) => {
            let (x, y) = plane_axes(normal)?;
            let mid = face::p2::uv_domain(target, f)?.evaluate(0.5, 0.5);
            let own = surface.evaluate_normal(k, mid, Side::Left, Side::Left)?;
            let (fu0, fu1) = face::p2::faceuses(target, f)?;
            let same_fu = [fu0, fu1].into_iter().flatten().find(|&fu| {
                target
                    .faceuse(fu)
                    .is_ok_and(|rec| rec.orientation == OrientType::Same)
            });
            let outer_eus = match same_fu {
                Some(fu) => eu1::faceuse_edgeuses(target, fu, true, None)?,
                None => Vec::new(),
            };
            ExtendSurface::Planar {
                at,
                normal,
                x,
                y,
                natural: own.dot(normal) > 0.0,
                outer_eus,
            }
        }
        None if allow_curved => {
            let cloned = if fills_void || end_wall {
                if let Some(ContinuedWall::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                    ..
                }) = ContinuedWall::of(k, target, f)?
                {
                    let mut pts = Vec::new();
                    for r in &runs {
                        pts.push(r.ends[0]);
                        pts.push(r.ends[1]);
                        let ivl = r.curve.natural_interval();
                        pts.push(r.curve.evaluate_point(k, ivl.evaluate(0.5))?);
                    }
                    continued_cone_covering(
                        k, target, f, origin, axis, radius, tan_angle, &pts, tol,
                    )?
                } else {
                    surface.clone_for_evaluation()?
                }
            } else {
                surface.clone_for_evaluation()?
            };
            let natural = cloned.natural_uv_domain_with_nurb(k)?;
            let (fu0, fu1) = face::p2::faceuses(target, f)?;
            let same_fu = [fu0, fu1].into_iter().flatten().find(|&fu| {
                target
                    .faceuse(fu)
                    .is_ok_and(|rec| rec.orientation == OrientType::Same)
            });
            let Some(same_fu) = same_fu else {
                return Ok(ExtendOutcome::Refused(
                    "Fillet Error: a curved face to extend has no naturally oriented faceuse",
                ));
            };
            let same_fu_eus = eu1::faceuse_edgeuses(target, same_fu, false, None)?;
            ExtendSurface::Curved {
                surface: Box::new(cloned),
                natural,
                same_fu_eus,
            }
        }
        None => {
            return Ok(ExtendOutcome::Refused(
                "Fillet Error: a blend's rail runs past the boundary of a face that is not planar into the material",
            ));
        }
    };
    let make_ext = |ext_surf: &ExtendSurface| -> Result<Extension> {
        match ext_surf {
            ExtendSurface::Planar { at, normal, .. } => Ok(Extension::new(*at, *normal)),
            ExtendSurface::Curved { surface, .. } => {
                Ok(Extension::on_surface(surface.clone_for_evaluation()?))
            }
        }
    };
    let face_edges = face::p4::edges(target, f, None, false, None)?;
    let wall = if end_wall {
        ContinuedWall::of(k, target, f)?
    } else {
        None
    };

    let run = |i: usize| -> Result<&OffRun> { runs.get(i).ok_or_else(|| null_defect(CHAIN_RUNS)) };
    let mut extensions = Vec::new();
    // the chains of runs, joined at the sheet's vertices; each run once
    let mut used = vec![false; runs.len()];
    for r0 in 0..runs.len() {
        if used.get(r0).copied().unwrap_or(true) {
            continue;
        }
        // the chain as (run, reversed) pairs, its ends the first run's start and the last
        // run's end
        let mut chain: Vec<(usize, bool)> = vec![(r0, false)];
        if let Some(u) = used.get_mut(r0) {
            *u = true;
        }
        for side in 0..2 {
            loop {
                let (at_run, at_rev) = if side == 0 {
                    chain.last().copied()
                } else {
                    chain.first().copied()
                }
                .ok_or_else(|| null_defect(CHAIN_RUNS))?;
                let end = if side == 0 {
                    usize::from(!at_rev)
                } else {
                    usize::from(at_rev)
                };
                let Some(v) = run(at_run)?.vertices.get(end).copied().flatten() else {
                    break;
                };
                let mut next = None;
                for (q, other) in runs.iter().enumerate() {
                    if used.get(q).copied().unwrap_or(true) {
                        continue;
                    }
                    if other.vertices[0] == Some(v) {
                        next = Some((q, side != 0));
                        break;
                    }
                    if other.vertices[1] == Some(v) {
                        next = Some((q, side == 0));
                        break;
                    }
                }
                let Some((q, rev)) = next else {
                    break;
                };
                if let Some(u) = used.get_mut(q) {
                    *u = true;
                }
                if side == 0 {
                    chain.push((q, rev));
                } else {
                    chain.insert(0, (q, rev));
                }
            }
        }
        // the chain's two ends: [0] its start, [1] its end
        let &(first, first_rev) = chain.first().ok_or_else(|| null_defect(CHAIN_RUNS))?;
        let &(last, last_rev) = chain.last().ok_or_else(|| null_defect(CHAIN_RUNS))?;
        let (rf, rl) = (run(first)?, run(last)?);
        let ends = [pick(&rf.ends, first_rev), pick(&rl.ends, !last_rev)];
        let verts = [pick(&rf.vertices, first_rev), pick(&rl.vertices, !last_rev)];
        let crosses = [pick(&rf.crosses, first_rev), pick(&rl.crosses, !last_rev)];
        if verts[0].is_some() && verts[0] == verts[1] {
            return Ok(ExtendOutcome::Refused(
                "Fillet Error: a blend's rail runs all round past a face's boundary into the material",
            ));
        }
        // where each end meets the face's boundary: its crossing, or its side line's end on
        // the face
        let mut sides: [Vec<Option<(EdgeId, VertexId)>>; 2] = [vec![None], vec![None]];
        // the section a side edge that is no line runs on along to the end
        let mut sections: [Option<Curve>; 2] = [None, None];
        for (((cross, &end), side), section) in crosses
            .iter()
            .zip(ends.iter())
            .zip(sides.iter_mut())
            .zip(sections.iter_mut())
        {
            if cross.is_some() {
                continue;
            }
            let mut found = side_lines_through(k, target, f, end, blended, 10.0 * tol)?;
            // a cone's side edge on a flat face its axis is not in is no line
            if let (true, Some(wall)) = (found.is_empty(), &wall) {
                if let Some((e, foot, curve)) =
                    side_section_through(k, target, f, wall, end, blended, 10.0 * tol)?
                {
                    found.push((e, foot));
                    *section = Some(curve);
                }
            }
            *side = found.into_iter().map(Some).collect();
        }
        // the edge each end joins the boundary along, where it joins along one: the edge it
        // crosses; or, where an edge carries the boundary on past a corner of the face in the
        // face's plane, that edge and the side edge the other end lies on
        let mut joins = crosses;
        let [first, second] = &sides;
        let one_corner = match [first.as_slice(), second.as_slice()] {
            [&[Some((_, a))], &[Some((_, b))]] => a == b,
            sides => sides.iter().any(|side| side.is_empty()),
        };
        if one_corner && !fills_void && matches!(ext_surf, ExtendSurface::Planar { .. }) {
            let mut carried = sides.clone();
            let mut along = crosses;
            for ((&end, side), join) in ends.iter().zip(carried.iter_mut()).zip(along.iter_mut()) {
                if join.is_some() {
                    continue;
                }
                if let &[Some((e, _))] = side.as_slice() {
                    let on = edge::curve(target, e)?
                        .ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?
                        .drop_point(
                            k,
                            &edge::interval(target, e)?,
                            end,
                            None,
                            BIG_DOUBLE,
                            None,
                            SolverOperation::Minimize,
                        )?;
                    if on.success && on.distance <= 10.0 * tol {
                        *join = Some(e);
                        continue;
                    }
                }
                if let Some(on) = edge_run_on_through(k, target, f, end, blended, 10.0 * tol)? {
                    *join = Some(on.0);
                    *side = vec![Some(on)];
                }
            }
            if along.iter().all(Option::is_some) {
                (sides, joins) = (carried, along);
            }
        }
        if sides.iter().any(Vec::is_empty) {
            return Ok(ExtendOutcome::Refused(
                "Fillet Error: a blend's rail past a face's boundary ends off the lines of the face's side edges",
            ));
        }
        // an end in the gap between two side edges on one line may join either: the ways from
        // each, of which the loop's inside picks the one below
        let mut ways: Vec<Way> = Vec::new();
        for &start in &sides[0] {
            for &end in &sides[1] {
                ways.extend(ways_round(
                    target,
                    &face_edges,
                    blended,
                    crosses,
                    [start, end],
                )?);
                // both ends come back to one corner of the face, with none of its edges between
                if let (Some((_, from)), Some((_, to))) = (start, end) {
                    if from == to && joins.iter().all(Option::is_some) {
                        ways.push(Way {
                            edges: Vec::new(),
                            verts: vec![to],
                        });
                    }
                }
            }
        }

        // the chain's curves, as the loop runs, into a new candidate
        let chain_loop = |ext: &mut Extension| -> Result<()> {
            for &(r, rev) in &chain {
                let piece = run(r)?;
                let copy = piece.curve.copy(k)?;
                add_curve(
                    k,
                    &mut ext.lp,
                    copy,
                    pick(&piece.ends, rev),
                    pick(&piece.ends, !rev),
                )?;
            }
            Ok(())
        };
        let mut candidates: Vec<Extension> = Vec::new();
        let mut on_wall = LoopsOnWall::default();
        // Both ends crossing one edge: back along that edge between them, either way round
        // it when it closes on itself (a pin's rim under a bar's bottom), or the one way
        // along it.
        if let (Some(c0), Some(c1)) = (crosses[0], crosses[1]) {
            if c0 == c1 {
                let arcs = edge_arcs(k, target, c1, ends[1], ends[0], tol)?;
                for arc in arcs {
                    let mut ext = make_ext(&ext_surf)?;
                    chain_loop(&mut ext)?;
                    let mut boundary: Vec<(EdgeId, usize)> = Vec::new();
                    let mut from = ends[1];
                    for piece in arc {
                        let (a, bb) = curve_ends(k, &piece)?;
                        let to = if a.distance(from) <= bb.distance(from) {
                            bb
                        } else {
                            a
                        };
                        let idx = ext.lp.len();
                        add_curve(k, &mut ext.lp, piece, from, to)?;
                        boundary.push((c1, idx));
                        ext.along_pieces.push((from, to));
                        from = to;
                    }
                    let accepted = match &ext_surf {
                        ExtendSurface::Planar {
                            at,
                            normal,
                            x,
                            y,
                            natural,
                            outer_eus,
                        } => takes_off(
                            k,
                            target,
                            &ext,
                            &runs,
                            &chain,
                            (*at, *normal, *x, *y),
                            blended,
                            fills_void,
                            (*natural, outer_eus, &boundary),
                        )?
                        .then_some(ext),
                        ExtendSurface::Curved {
                            surface,
                            natural,
                            same_fu_eus,
                        } => {
                            let found = takes_off_on_surface(
                                k,
                                target,
                                &ext,
                                &runs,
                                &chain,
                                surface,
                                natural,
                                same_fu_eus,
                                &boundary,
                                blended,
                                fills_void,
                                wall.as_ref(),
                            )?;
                            on_wall.judge(found, ext)
                        }
                    };
                    candidates.extend(accepted);
                }
            }
        }
        // each way's loop; the one whose inside beside the chain lies in the material
        for way in &ways {
            if continued_rim.is_some_and(|rim| way.edges.iter().any(|e| !rim.contains(e))) {
                continue;
            }
            let mut ext = make_ext(&ext_surf)?;
            chain_loop(&mut ext)?;
            let mut boundary: Vec<(EdgeId, usize)> = Vec::new();
            // the end to the way's first vertex
            let here = ends[1];
            let first_v = way.verts.first().ok_or_else(|| null_defect(WAY_VERTS))?;
            let first_p = vertex::point(target, *first_v)?;
            if here.distance(first_p) > tol {
                let piece = if let Some(c) = joins[1] {
                    edge_piece(k, target, c, here, first_p, tol)?
                } else {
                    let line = match &sections[1] {
                        Some(section) => section.copy(k)?,
                        None => Curve::from(BSplineCurve::create_line_segment(3, here, first_p)?),
                    };
                    ext.foot_runs.push(line.copy(k)?);
                    Some(line)
                };
                if let Some(piece) = piece {
                    let idx = ext.lp.len();
                    add_curve(k, &mut ext.lp, piece, here, first_p)?;
                    if let Some(c) = crosses[1] {
                        boundary.push((c, idx));
                    }
                }
                if joins[1].is_some() {
                    ext.along_pieces.push((here, first_p));
                }
            }
            for (i, &e) in way.edges.iter().enumerate() {
                let curve = edge_curve(k, target, e)?;
                let (va, vb) = (
                    way.verts.get(i).ok_or_else(|| null_defect(WAY_VERTS))?,
                    way.verts.get(i + 1).ok_or_else(|| null_defect(WAY_VERTS))?,
                );
                let (pa, pb) = (vertex::point(target, *va)?, vertex::point(target, *vb)?);
                let idx = ext.lp.len();
                add_curve(k, &mut ext.lp, curve, pa, pb)?;
                boundary.push((e, idx));
                ext.along.push(e);
            }
            // the way's last vertex to the start
            let last_v = way.verts.last().ok_or_else(|| null_defect(WAY_VERTS))?;
            let last_p = vertex::point(target, *last_v)?;
            if last_p.distance(ends[0]) > tol {
                let piece = if let Some(c) = joins[0] {
                    edge_piece(k, target, c, last_p, ends[0], tol)?
                } else {
                    let line = match &sections[0] {
                        Some(section) => section.copy(k)?,
                        None => Curve::from(BSplineCurve::create_line_segment(3, last_p, ends[0])?),
                    };
                    ext.foot_runs.push(line.copy(k)?);
                    Some(line)
                };
                if let Some(piece) = piece {
                    let idx = ext.lp.len();
                    add_curve(k, &mut ext.lp, piece, last_p, ends[0])?;
                    if let Some(c) = crosses[0] {
                        boundary.push((c, idx));
                    }
                }
                if joins[0].is_some() {
                    ext.along_pieces.push((last_p, ends[0]));
                }
            }
            let accepted = match &ext_surf {
                ExtendSurface::Planar {
                    at,
                    normal,
                    x,
                    y,
                    natural,
                    outer_eus,
                } => takes_off(
                    k,
                    target,
                    &ext,
                    &runs,
                    &chain,
                    (*at, *normal, *x, *y),
                    blended,
                    fills_void,
                    (*natural, outer_eus, &boundary),
                )?
                .then_some(ext),
                ExtendSurface::Curved {
                    surface,
                    natural,
                    same_fu_eus,
                } => {
                    let found = takes_off_on_surface(
                        k,
                        target,
                        &ext,
                        &runs,
                        &chain,
                        surface,
                        natural,
                        same_fu_eus,
                        &boundary,
                        blended,
                        fills_void,
                        wall.as_ref(),
                    )?;
                    on_wall.judge(found, ext)
                }
            };
            candidates.extend(accepted);
        }
        if fills_void && candidates.is_empty() {
            candidates.extend(on_wall.only_piece());
        }
        if candidates.len() != 1 {
            return Ok(ExtendOutcome::Refused(
                "Fillet Error: a blend's rail past a face's boundary does not close on the face in one way",
            ));
        }
        extensions.extend(candidates);
    }
    Ok(ExtendOutcome::Extended(extensions))
}

/// The fork's `fTakesOff` of `sm_Extend`: whether a candidate loop's inside, beside the
/// chain's middle, lies in the material, on the side of the chain the blend takes off
/// (toward the blended edge's nearest point, seen in the plane: the material may lie on
/// both sides, a lip over the end).
///
/// Not the fork's: a loop that fills a void and runs along edges of the face's outer loop
/// (`boundary` holds the edges, each with its place in the loop, and `outer_eus` the outer
/// loop's edge uses) bounds the wall continued past those edges, its rim. Its inside lies in the
/// void, and outside the face: it runs along the rim against the face's own way round it
/// ([`loop_ccw_outside_face`], with the plane's own normal by `natural`). The blended edge does
/// not lie on a wall's plane, and seen in that plane it is on the far side of the crease from
/// the rim wherever the wall leans over the edge (a ball cut flat beside a leg's foot), so it
/// does not tell the side there. Of the two ways round a closed outer rim only one runs outside
/// the face; the other holds the face itself. Round the rim of a hole both ways run outside the
/// face, so there the blended edge's side decides (a rod's foot in a bore).
#[allow(clippy::too_many_arguments)]
fn takes_off(
    k: &Kernel,
    target: &mut Brep,
    ext: &Extension,
    runs: &[OffRun],
    chain: &[(usize, bool)],
    (at, normal, x, y): (Point3, Vec3, Vec3, Vec3),
    blended: &[EdgeId],
    fills_void: bool,
    (natural, outer_eus, boundary): (bool, &[EdgeuseId], &[(EdgeId, usize)]),
) -> Result<bool> {
    let mut uv = Vec::new();
    loop_polygon(k, &ext.lp, at, x, y, &mut uv)?;
    let area = twice_area(&uv);
    let &(r, rev) = chain.first().ok_or_else(|| null_defect(CHAIN_RUNS))?;
    let mid_run = runs.get(r).ok_or_else(|| null_defect(CHAIN_RUNS))?;
    let ivl = mid_run.curve.natural_interval();
    let d = mid_run
        .curve
        .evaluate(k, ivl.evaluate(0.5), 1, true, false)?;
    let [p, d1, ..] = *d.as_slice() else {
        return Err(defect(
            "a run's curve evaluated with one derivative gives no derivative: a curve's \
             evaluation returns its point and each derivative asked for",
        ));
    };
    let tan = if rev { -d1 } else { d1 };
    let len = mid_run.ends[0].distance(mid_run.ends[1]);
    let inward = normal.cross(tan).unitize().map_err(|e| {
        Failure::new(
            OP,
            BlendFailure::Defect {
                why: "a run's tangent at its middle is zero or parallel to its face's normal: the \
                      run is a piece of a rail of the executive's sheet, which the fillet trace \
                      builds as a regular curve (its tangent never vanishes), on the face's plane \
                      over more than the tolerance, so its tangent is nonzero and in the plane",
            },
        )
        .caused_by(e)
        .into_error()
    })?; // left of the run in the plane, as the loop runs
    let side = if area > 0.0 { 1.0 } else { -1.0 };
    // the probe a hundredth of the run's length beside it lands on or past the loop's far
    // side when the loop is narrower than that (a rail just past a wall's foot: the strip
    // between them): keep it within half the loop's width across the run, measured on the
    // loop's own points
    let mut step = 0.01 * len;
    let rel = p - at;
    let (pu, pv) = (rel.dot(x), rel.dot(y));
    let (iu, iv) = (inward.dot(x) * side, inward.dot(y) * side);
    let width = uv
        .iter()
        .map(|q| (q.x - pu) * iu + (q.y - pv) * iv)
        .fold(0.0_f64, f64::max);
    if width > 0.0 {
        step = step.min(0.5 * width);
    }
    // a loop that tapers along the run is narrower beside its middle than at its widest (the
    // sliver of a boss's top past a round's rail, SolidCraft #36045): within half the way
    // straight across to the loop's far side too. The run is the loop's first curve, its
    // points the polygon's first `LOOP_CURVE_POINTS`.
    let across = |q: &Point2| {
        let (du, dv) = (q.x - pu, q.y - pv);
        (du * iu + dv * iv, dv * iu - du * iv)
    };
    for (q0, q1) in uv
        .iter()
        .zip(uv.iter().cycle().skip(1))
        .skip(LOOP_CURVE_POINTS as usize)
    {
        let ((in0, along0), (in1, along1)) = (across(q0), across(q1));
        if (along0 <= 0.0) != (along1 <= 0.0) {
            let far = in0 + (in1 - in0) * (along0 / (along0 - along1));
            if far > 0.0 {
                step = step.min(0.5 * far);
            }
        }
    }
    // That width is the furthest the loop reaches across the run, which is more than the
    // loop is wide at `p` where the run and the rim it closes along bend toward each other
    // and meet at both ends (a crease just past a round rim). The probe also stays within
    // half the distance from `p` to the rest of the loop, as on a curved face
    // ([`takes_off_on_surface`]).
    if let Some(rest) = ext.lp.get(chain.len()..) {
        for c in rest {
            let dropped = c.curve.drop_point(
                k,
                &c.curve.natural_interval(),
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success && dropped.distance > 0.0 {
                step = step.min(0.5 * dropped.distance);
            }
        }
    }
    let probe = p + inward * (side * step);
    let location = material_location(k, target, probe)?;
    let mut belongs = location
        == if fills_void {
            MaterialLocation::Outside
        } else {
            MaterialLocation::Inside
        };
    let mut on_outer = false;
    for &eu in outer_eus {
        let e = eu1::edge(target, eu)?;
        on_outer |= boundary.iter().any(|&(b, _)| e == Some(b));
    }
    if fills_void && on_outer {
        let outside = loop_ccw_outside_face(k, target, outer_eus, boundary, &ext.lp)?;
        return Ok(belongs && outside == Some((area > 0.0) == natural));
    }
    let mut nearest = BIG_DOUBLE;
    let mut toward = Vec3::UNDEF;
    for &e in blended {
        let curve =
            edge::curve(target, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
        let dropped = curve.drop_point(
            k,
            &edge::interval(target, e)?,
            p,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success || dropped.distance >= nearest {
            continue;
        }
        nearest = dropped.distance;
        toward = curve.evaluate_point(k, dropped.parameter)?;
    }
    if nearest == BIG_DOUBLE {
        return Err(SolidError::blend(
            OP,
            BlendFailure::NoBlendedEdgeNearExtension,
        ));
    }
    let mut off = toward - p;
    off = off - normal * off.dot(normal);
    if off.dot(inward) * side <= 0.0 {
        belongs = false;
    }
    Ok(belongs)
}

/// Certified azimuth change of `bs` over `ivl` about `(origin, axis)`, using the rational
/// B-spline convex-hull property (`w_i > 0`): each sub-interval is accepted only when every
/// control point's radial vector lies strictly inside the open half-plane `{r · u_ref > 0}`,
/// proving `|Δθ| < π` (strictly less than half a period) before calling `atan2`. Sub-intervals
/// failing that certificate are bisected iteratively up to `MAX_DEPTH`; if the bound cannot be
/// established (for example, a curve passing through or within tolerance of a cone's apex),
/// returns `Ok(None)` so callers fall back instead of refusing.
fn certified_azimuth_delta(
    bs: &BSplineCurve,
    ivl: Extent1d,
    origin: Vec3,
    axis: Vec3,
    tol: f64,
) -> Result<Option<f64>> {
    const MAX_DEPTH: u8 = 12;
    let mut stack: Vec<(Extent1d, u8)> = vec![(ivl, 0)];
    let mut total = 0.0_f64;
    let nat = bs.natural_interval();
    while let Some((sub_ivl, depth)) = stack.pop() {
        let mut sub = bs.clone_exact();
        if sub_ivl.min() > nat.min() + EFF_ZERO || sub_ivl.max() < nat.max() - EFF_ZERO {
            let mut trim_ivl = sub_ivl;
            sub.trim_with_zone_tol(&mut trim_ivl, TrimMode::Silent, tol)?;
        }
        let (pts, weights) = sub.control_polygon()?;
        let weights_pos = weights.iter().all(|&w| w > 0.0 && w.is_finite());
        let radial = |p: Point3| -> Vec3 {
            let v = p - origin;
            v - axis * v.dot(axis)
        };
        let certified = if weights_pos {
            if let (Some(&p_first), Some(&p_last)) = (pts.first(), pts.last()) {
                let r0 = radial(p_first);
                let r1 = radial(p_last);
                let l0 = r0.length();
                let l1 = r1.length();
                if l0 > tol && l1 > tol {
                    let u_sum = r0 * (1.0 / l0) + r1 * (1.0 / l1);
                    let ul = u_sum.length();
                    if ul > EFF_ZERO_SQRT {
                        let u_ref = u_sum * (1.0 / ul);
                        if pts.iter().all(|&p| radial(p).dot(u_ref) > 0.0) {
                            Some(crate::math::det::atan2(r0.cross(r1).dot(axis), r0.dot(r1)))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(delta) = certified {
            total += delta;
        } else if depth < MAX_DEPTH {
            let mid = sub_ivl.evaluate(0.5);
            stack.push((Extent1d::from_min_max(mid, sub_ivl.max()), depth + 1));
            stack.push((Extent1d::from_min_max(sub_ivl.min(), mid), depth + 1));
        } else {
            return Ok(None);
        }
    }
    Ok(Some(total))
}

/// Certified minor (poloidal) winding change of `bs` over `ivl` on a torus `(centre, axis, major)`:
/// each sub-interval is accepted only when (a) its azimuth lies in a half-plane `{r · u_ref > 0}`
/// and (b) the 2D bounding box `[min(r_i · u_ref) - major, max(||r_i||) - major] × [min h_i, max h_i]`
/// (a certified superset of `(ρ(p) - major, h(p))` for all `p` in the convex hull) lies strictly in
/// the open half-plane `{m · m_ref > 0}`, proving `|Δφ| < π`. Returns `Ok(None)` when a step
/// cannot be certified after `MAX_DEPTH` bisections.
fn certified_torus_minor_delta(
    bs: &BSplineCurve,
    ivl: Extent1d,
    centre: Vec3,
    axis: Vec3,
    major: f64,
    tol: f64,
) -> Result<Option<f64>> {
    const MAX_DEPTH: u8 = 12;
    let mut stack: Vec<(Extent1d, u8)> = vec![(ivl, 0)];
    let mut total = 0.0_f64;
    let nat = bs.natural_interval();
    while let Some((sub_ivl, depth)) = stack.pop() {
        let mut sub = bs.clone_exact();
        if sub_ivl.min() > nat.min() + EFF_ZERO || sub_ivl.max() < nat.max() - EFF_ZERO {
            let mut trim_ivl = sub_ivl;
            sub.trim_with_zone_tol(&mut trim_ivl, TrimMode::Silent, tol)?;
        }
        let (pts, weights) = sub.control_polygon()?;
        let weights_pos = weights.iter().all(|&w| w > 0.0 && w.is_finite());
        let mut certified = None;
        if weights_pos {
            if let (Some(&p_first), Some(&p_last)) = (pts.first(), pts.last()) {
                let decomp = |p: Point3| -> (Vec3, f64) {
                    let v = p - centre;
                    let h = v.dot(axis);
                    (v - axis * h, h)
                };
                let (r0, h0) = decomp(p_first);
                let (r1, h1) = decomp(p_last);
                let (l0, l1) = (r0.length(), r1.length());
                if l0 > tol && l1 > tol {
                    let u_sum = r0 * (1.0 / l0) + r1 * (1.0 / l1);
                    let ul = u_sum.length();
                    if ul > EFF_ZERO_SQRT {
                        let u_ref = u_sum * (1.0 / ul);
                        let mut min_rho = f64::INFINITY;
                        let mut max_rho = f64::NEG_INFINITY;
                        let mut min_h = f64::INFINITY;
                        let mut max_h = f64::NEG_INFINITY;
                        let mut az_ok = true;
                        for &p in &pts {
                            let (r, h) = decomp(p);
                            let proj = r.dot(u_ref);
                            if proj <= 0.0 {
                                az_ok = false;
                                break;
                            }
                            min_rho = min_rho.min(proj);
                            max_rho = max_rho.max(r.length());
                            min_h = min_h.min(h);
                            max_h = max_h.max(h);
                        }
                        if az_ok {
                            let m0 = Vec2::new(l0 - major, h0);
                            let m1 = Vec2::new(l1 - major, h1);
                            let (ml0, ml1) = (m0.length(), m1.length());
                            if ml0 > tol && ml1 > tol {
                                let m_sum = m0 * (1.0 / ml0) + m1 * (1.0 / ml1);
                                let ml = m_sum.length();
                                if ml > EFF_ZERO_SQRT {
                                    let m_ref = m_sum * (1.0 / ml);
                                    let corners = [
                                        Vec2::new(min_rho - major, min_h),
                                        Vec2::new(min_rho - major, max_h),
                                        Vec2::new(max_rho - major, min_h),
                                        Vec2::new(max_rho - major, max_h),
                                    ];
                                    if corners.iter().all(|c| c.dot(m_ref) > 0.0) {
                                        certified = Some(crate::math::det::atan2(
                                            m0.x * m1.y - m0.y * m1.x,
                                            m0.dot(m1),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(delta) = certified {
            total += delta;
        } else if depth < MAX_DEPTH {
            let mid = sub_ivl.evaluate(0.5);
            stack.push((Extent1d::from_min_max(mid, sub_ivl.max()), depth + 1));
            stack.push((Extent1d::from_min_max(sub_ivl.min(), mid), depth + 1));
        } else {
            return Ok(None);
        }
    }
    Ok(Some(total))
}

/// Whether a single closed loop `lp` is certified to wrap a full period around a periodic
/// direction of `surface` (non-zero winding number on a cylinder, cone, or torus). A single
/// non-contractible loop on a periodic surface does not bound a compact face on `surface`
/// (#33398). Where winding cannot be certified (a curve without a B-spline part, or a step
/// reaching a cone's apex), returns `Ok(false)` so the candidate falls back to `loop_ccw_outside_face`
/// without refusing valid input.
fn loop_wraps_periodic(
    k: &Kernel,
    surface: &Surface,
    natural: &Extent2d,
    lp: &[LoopCurve],
    tol: f64,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    let per_u = surface.is_periodic(k, natural, SurfParamType::U)?;
    let per_v = surface.is_periodic(k, natural, SurfParamType::V)?;
    if !per_u && !per_v {
        return Ok(false);
    }
    let Some(rec) = crate::surface::recognise::analytic_of(k, surface, tol)? else {
        return Ok(false);
    };
    match rec.implicit {
        Implicit::Cone { origin, axis, .. } => {
            let mut total = 0.0_f64;
            for lc in lp {
                let ivl = lc.curve.natural_interval();
                let Some(bs) = lc.curve.bspline_part(k)? else {
                    return Ok(false);
                };
                let Some(delta) = certified_azimuth_delta(&bs, ivl, origin, axis, tol)? else {
                    return Ok(false);
                };
                total += if lc.orient == OrientType::Same {
                    delta
                } else {
                    -delta
                };
            }
            Ok(total.abs() > crate::math::PI)
        }
        Implicit::Torus {
            centre,
            axis,
            major,
            ..
        } => {
            let mut total_az = 0.0_f64;
            let mut total_minor = 0.0_f64;
            for lc in lp {
                let ivl = lc.curve.natural_interval();
                let Some(bs) = lc.curve.bspline_part(k)? else {
                    return Ok(false);
                };
                let sign = if lc.orient == OrientType::Same {
                    1.0
                } else {
                    -1.0
                };
                let Some(delta_az) = certified_azimuth_delta(&bs, ivl, centre, axis, tol)? else {
                    return Ok(false);
                };
                let Some(delta_minor) =
                    certified_torus_minor_delta(&bs, ivl, centre, axis, major, tol)?
                else {
                    return Ok(false);
                };
                total_az += sign * delta_az;
                total_minor += sign * delta_minor;
            }
            Ok(total_az.abs() > crate::math::PI || total_minor.abs() > crate::math::PI)
        }
        // Simple closed loops on a plane or sphere are always contractible.
        Implicit::Plane { .. } | Implicit::Sphere { .. } => Ok(false),
    }
}

/// Twice the signed area loop `lp` runs round on a cone or cylinder about `(origin, axis)`, in the
/// angle about the axis and the height along it, from 16 points of each curve: positive where it
/// runs anticlockwise seen from outside. For a loop that does not go round the axis.
fn loop_area_about_axis(k: &Kernel, lp: &[LoopCurve], origin: Point3, axis: Vec3) -> Result<f64> {
    let mut at: Vec<(Vec3, f64)> = Vec::new();
    for lc in lp {
        let ivl = lc.curve.natural_interval();
        for i in 0..16_u32 {
            let t = f64::from(i) / 16.0;
            let t = if lc.orient == OrientType::Same {
                t
            } else {
                1.0 - t
            };
            let v = lc.curve.evaluate_point(k, ivl.evaluate(t))? - origin;
            let height = v.dot(axis);
            at.push((v - axis * height, height));
        }
    }
    let mut area = 0.0;
    for (&(a, ha), &(b, hb)) in at.iter().zip(at.iter().cycle().skip(1)) {
        area -= (ha + hb) * crate::math::det::atan2(axis.dot(a.cross(b)), a.dot(b));
    }
    Ok(area)
}

/// What [`takes_off_on_surface`] finds of a loop on a curved wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoopOnWall {
    /// The loop runs round the wall's axis, so it bounds no piece of the wall.
    Wraps,
    /// The loop does not bound the piece looked for, or that cannot be told.
    No,
    /// The loop's inside, beside the chain, lies where the blend's side does: `ccw`, whether the
    /// loop runs anticlockwise seen from the surface's natural normal, and `toward_blended`,
    /// whether the blended edge lies on that side of the chain too.
    Beside { ccw: bool, toward_blended: bool },
}

/// The loops tried to continue a curved wall to one chain, for the one whose side the blended
/// edge does not tell ([`LoopsOnWall::only_piece`]).
#[derive(Default)]
struct LoopsOnWall {
    tried: usize,
    wraps: usize,
    beside: Vec<Extension>,
}

impl LoopsOnWall {
    /// The loop that `found` accepts, turned to run anticlockwise. One that only the blended
    /// edge speaks against is kept aside.
    fn judge(&mut self, found: LoopOnWall, mut ext: Extension) -> Option<Extension> {
        self.tried += 1;
        match found {
            LoopOnWall::Wraps => self.wraps += 1,
            LoopOnWall::No => {}
            LoopOnWall::Beside {
                ccw,
                toward_blended,
            } => {
                if !ccw {
                    reverse_loop(&mut ext.lp);
                }
                if toward_blended {
                    return Some(ext);
                }
                self.beside.push(ext);
            }
        }
        None
    }

    /// The one piece of the wall between the chain and the rim, where the blended edge does not
    /// tell the side. A wall that leans in over the blended edge has that edge past the crease,
    /// seen from the rim, when the round or chamfer passes the rim by little (#31899).
    ///
    /// The two ways round the rim, each closed by the chain, are the two loops tried. One runs
    /// round the wall's axis and the other does not, so the rim itself runs round the axis. The
    /// face ends on that rim, so the loop that does not run round the axis cannot hold the face:
    /// it bounds the piece between the chain and the rim.
    fn only_piece(mut self) -> Option<Extension> {
        if self.tried == 2 && self.wraps == 1 {
            self.beside.pop()
        } else {
            None
        }
    }
}

/// Curved-surface counterpart of [`takes_off`]: establishes loop orientation exactly from the
/// parent face's `OrientType::Same` boundary edgeuses ([`loop_ccw_outside_face`]), steps onto `surface`
/// beside the chain's middle (rejecting the candidate if the probe does not drop onto `surface`),
/// checks that the step lies in the material (in the void for a loop that fills it), and tells
/// whether the blended edge lies on that side of the chain ([`LoopOnWall`]).
#[allow(clippy::too_many_arguments)]
fn takes_off_on_surface(
    k: &Kernel,
    target: &mut Brep,
    ext: &Extension,
    runs: &[OffRun],
    chain: &[(usize, bool)],
    surface: &Surface,
    natural: &Extent2d,
    same_fu_eus: &[EdgeuseId],
    boundary: &[(EdgeId, usize)],
    blended: &[EdgeId],
    fills_void: bool,
    end_wall: Option<&ContinuedWall>,
) -> Result<LoopOnWall> {
    if loop_wraps_periodic(k, surface, natural, &ext.lp, target.tolerance())? {
        return Ok(LoopOnWall::Wraps);
    }
    let Some(ccw) = loop_ccw_outside_face(k, target, same_fu_eus, boundary, &ext.lp)? else {
        return Ok(LoopOnWall::No);
    };
    // Probe the chain's longest run so a short end-cap closing edge does not mask the main
    // fillet crease when judging which side of the chain faces the blended edge (#33398).
    let mut best: Option<(f64, usize, bool)> = None;
    for &(idx, rv) in chain {
        let run = runs.get(idx).ok_or_else(|| null_defect(CHAIN_RUNS))?;
        let chord = run.ends[0].distance(run.ends[1]);
        if best.is_none_or(|(len, _, _)| chord > len) {
            best = Some((chord, idx, rv));
        }
    }
    let Some((_, r, rev)) = best else {
        return Err(null_defect(CHAIN_RUNS));
    };
    let mid_run = runs.get(r).ok_or_else(|| null_defect(CHAIN_RUNS))?;
    let ivl = mid_run.curve.natural_interval();
    let d = mid_run
        .curve
        .evaluate(k, ivl.evaluate(0.5), 1, true, false)?;
    let [p, d1, ..] = *d.as_slice() else {
        return Err(defect(
            "a run's curve evaluated with one derivative gives no derivative: a curve's \
             evaluation returns its point and each derivative asked for",
        ));
    };
    let dropped_p = surface.drop_point::<NoObject>(k, p, natural, &DropPointOptions::default())?;
    if !dropped_p.success {
        return Ok(LoopOnWall::No);
    }
    let normal = surface
        .evaluate_normal(k, dropped_p.result_uv, Side::Left, Side::Left)?
        .unitize()
        .map_err(|e| {
            Failure::new(
                OP,
                BlendFailure::Defect {
                    why: "curved extension surface normal vanished at run midpoint",
                },
            )
            .caused_by(e)
            .into_error()
        })?;
    let tan = if rev { -d1 } else { d1 };
    let len = mid_run.ends[0].distance(mid_run.ends[1]);
    let Ok(inward) = normal.cross(tan).unitize() else {
        return Ok(LoopOnWall::No);
    };
    let side = if ccw { 1.0 } else { -1.0 };
    let mut step = 0.01 * len;
    if let Some(rest) = ext.lp.get(chain.len()..) {
        for c in rest {
            let dropped = c.curve.drop_point(
                k,
                &c.curve.natural_interval(),
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success && dropped.distance > 0.0 {
                step = step.min(0.5 * dropped.distance);
            }
        }
    }
    let raw_probe = p + inward * (side * step);
    let dropped_probe =
        surface.drop_point::<NoObject>(k, raw_probe, natural, &DropPointOptions::default())?;
    if !dropped_probe.success {
        return Ok(LoopOnWall::No);
    }
    let probe = surface.evaluate_point(k, dropped_probe.result_uv)?;
    let location = material_location(k, target, probe)?;
    let wanted = if fills_void {
        MaterialLocation::Outside
    } else {
        MaterialLocation::Inside
    };
    if location != wanted {
        return Ok(LoopOnWall::No);
    }
    // the wall a blend ends on: of the two ways round, the one that runs outside the face as it
    // runs round its own inside (the other holds the face). The blended edge lies past the face's
    // foot, and beside a thin strip of an oblique wall it does not tell the side.
    if let Some(&ContinuedWall::Cone { origin, axis, .. }) = end_wall {
        let turns = loop_area_about_axis(k, &ext.lp, origin, axis)?;
        let outward = normal.dot((p - origin) - axis * (p - origin).dot(axis));
        return Ok(LoopOnWall::Beside {
            ccw,
            toward_blended: (turns * outward > 0.0) == ccw,
        });
    }
    let mut nearest = BIG_DOUBLE;
    let mut toward = Vec3::UNDEF;
    for &e in blended {
        let curve =
            edge::curve(target, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
        let dropped = curve.drop_point(
            k,
            &edge::interval(target, e)?,
            p,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success || dropped.distance >= nearest {
            continue;
        }
        nearest = dropped.distance;
        toward = curve.evaluate_point(k, dropped.parameter)?;
    }
    if nearest == BIG_DOUBLE {
        return Err(SolidError::blend(
            OP,
            BlendFailure::NoBlendedEdgeNearExtension,
        ));
    }
    let mut off = toward - p;
    off = off - normal * off.dot(normal);
    Ok(LoopOnWall::Beside {
        ccw,
        toward_blended: off.dot(inward) * side > 0.0,
    })
}

/// `sm_MakeExtensionFace`: the face on the plane through `ext.at` square to `ext.normal`
/// (or on `ext.surface` for a curved extension) bounded by `ext`'s loop (whose curves it takes),
/// in `b`'s infinite region: the plane over the loop's box, notified through `env` (a hundredth
/// of its diagonal and ten tolerances more), the loop anticlockwise.
///
/// Crate-private: its extensions come only from [`extend`], whose loops hold their chain's
/// runs and whose normals are unit (from [`plane_of`]), so no caller builds the empty loop or
/// zero normal its Defects name.
///
/// # Errors
/// A [`BlendFailure::Defect`] for an empty loop or a zero axis; those of
/// `MakeFaceWithCurves`.
pub fn make_extension_face(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    mut ext: Extension,
    tol: f64,
) -> Result<FaceId> {
    let (surface, natural) = if let Some(surface) = ext.surface.take() {
        if ext.lp.is_empty() {
            return Err(defect("a curved extension's loop is empty"));
        }
        let natural = surface.natural_uv_domain_with_nurb(k)?;
        (surface, natural)
    } else {
        let (x, y) = plane_axes(ext.normal)?;
        // the loop's points in the plane's coordinates, in its order: its box and signed area
        let mut uv = Vec::new();
        loop_polygon(k, &ext.lp, ext.at, x, y, &mut uv)?;
        let Some(&p0) = uv.first() else {
            return Err(defect(
                "an extension's loop gives no points: only `extend` (crate-private) builds an \
                 extension, its loop starting with its chain's runs (a chain holds at least one), \
                 each sampled at 16 points",
            ));
        };
        let mut bbox = Extent2d::from_points(p0, p0);
        for &p in &uv {
            bbox.add_point(p);
        }
        let area = twice_area(&uv);
        if area < 0.0 {
            reverse_loop(&mut ext.lp);
        }
        let margin = 0.01 * bbox.size().length() + 10.0 * tol;
        let domain = Extent2d::from_bounds(
            bbox.min().x - margin,
            bbox.min().y - margin,
            bbox.max().x + margin,
            bbox.max().y + margin,
        );
        let plane = Plane::new(ext.at, x, y, Vec2::new(1.0, 1.0), &domain);
        let surface = Surface::from(plane);
        let natural = surface.natural_uv_domain_with_nurb(k)?;
        (surface, natural)
    };
    let input = FaceCurvesInput {
        loops: vec![ext.lp.len()],
        curves_3d: Some(ext.lp.iter().map(|c| Some(c.curve.clone())).collect()),
        uv_curves: None,
        orientations: ext.lp.iter().map(|c| c.orient).collect(),
        loop_points: Vec::new(),
    };
    let region_id = b.infinite_region();
    let key_of = env.key_of;
    let face_ref = |f: FaceId| key_of(EntityRef::Face(f));
    let made = make_face_with_curves(
        k,
        b,
        region_id,
        input,
        surface,
        &natural,
        OrientType::Same,
        None,
        &face_ref,
        env,
    )?;
    made.face.ok_or_else(|| {
        null_defect(
            "making the extension face from its loop succeeded without a face: \
             `MakeFaceWithCurves` hands back the face its face construction made, which \
             fails where it makes none",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylindrical_box};

    #[test]
    fn continued_wall_classifies_planes_outer_cylinders_and_bores() -> Result<()> {
        let mut kernel = Kernel::default();
        let sector = create_cylindrical_box(&mut kernel, Point3::ZERO, 10.0, 4.0, 9.0, 0.0, 90.0)?;
        let mut planes = 0_usize;
        let mut outer_cyl: Option<ContinuedWall> = None;
        let mut inner_cyl: Option<ContinuedWall> = None;
        for f in sector.faces().ids() {
            match ContinuedWall::of(&kernel, &sector, f)? {
                Some(ContinuedWall::Plane { .. }) => planes += 1,
                Some(
                    wall @ ContinuedWall::Cone {
                        radius,
                        material_inside,
                        ..
                    },
                ) => {
                    if (radius - 9.0).abs() < 1e-6 {
                        assert!(
                            material_inside,
                            "outer cylinder should keep material inside"
                        );
                        outer_cyl = Some(wall);
                    } else if (radius - 4.0).abs() < 1e-6 {
                        assert!(!material_inside, "inner bore should keep material outside");
                        inner_cyl = Some(wall);
                    }
                }
                None => {}
            }
        }
        assert_eq!(planes, 4, "sector should have 4 planar faces");
        let outer = outer_cyl.expect("outer cylindrical wall");
        let inner = inner_cyl.expect("inner cylindrical bore");
        // Signed outward distance is positive outside the material, negative inside, zero on wall.
        assert!((outer.signed_outward_distance(Point3::new(11.0, 0.0, 5.0)) - 2.0).abs() < 1e-9);
        assert!((outer.signed_outward_distance(Point3::new(9.0, 0.0, 5.0))).abs() < 1e-9);
        assert!((outer.signed_outward_distance(Point3::new(6.0, 0.0, 5.0)) + 3.0).abs() < 1e-9);

        assert!((inner.signed_outward_distance(Point3::new(2.0, 0.0, 5.0)) - 2.0).abs() < 1e-9);
        assert!((inner.signed_outward_distance(Point3::new(4.0, 0.0, 5.0))).abs() < 1e-9);
        assert!((inner.signed_outward_distance(Point3::new(6.0, 0.0, 5.0)) + 2.0).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn a_boundary_probe_is_not_proved_outside() -> Result<()> {
        let mut kernel = Kernel::default();
        let mut target = create_box(&mut kernel, Point3::ZERO, 10.0, 10.0, 10.0)?;
        assert_eq!(
            material_location(&kernel, &mut target, Point3::new(5.0, 5.0, 5.0))?,
            MaterialLocation::Inside
        );
        assert_eq!(
            material_location(&kernel, &mut target, Point3::new(10.0, 5.0, 5.0))?,
            MaterialLocation::Boundary
        );
        assert_eq!(
            material_location(&kernel, &mut target, Point3::new(11.0, 5.0, 5.0))?,
            MaterialLocation::Outside
        );
        let region = target
            .regions()
            .ids()
            .find(|&r| Some(r) != target.infinite_region())
            .expect("finite region of the box");
        target
            .region_mut(region)?
            .set_is_void(crate::error::SM_UNSURE);
        assert_eq!(
            material_location(&kernel, &mut target, Point3::new(5.0, 5.0, 5.0))?,
            MaterialLocation::Unknown
        );
        Ok(())
    }

    #[test]
    fn cone_overflow_loop_through_apex_falls_back_instead_of_refusing() -> Result<()> {
        use crate::curve::curve::p2::CurveKind;
        use crate::primitive::api_primitives::create_cone;
        use crate::surface::surface::SurfaceKind;

        let mut kernel = Kernel::default();
        let cone = create_cone(&mut kernel, Point3::ZERO, 10.0, 0.0, 10.0)?;
        let cone_face = cone
            .faces()
            .ids()
            .find(|&f| {
                cone.face(f)
                    .ok()
                    .and_then(|rec| rec.surface.as_ref())
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Cone(_)))
            })
            .expect("conical face");
        let surface = cone
            .face(cone_face)?
            .surface
            .as_ref()
            .expect("cone surface")
            .clone_for_evaluation()?;
        let natural = surface.natural_uv_domain_with_nurb(&kernel)?;
        let tol = cone.tolerance();

        let line = |a: Point3, b: Point3| -> Result<LoopCurve> {
            let bs = BSplineCurve::create_line_segment(3, a, b)?;
            Ok(LoopCurve {
                curve: Curve::new(CurveKind::BSpline(bs)),
                orient: OrientType::Same,
            })
        };

        // 1. A closed loop on the cone passing directly through the apex (0, 0, 10): radial
        // distance vanishes at the apex, so azimuth winding cannot be certified; must fall back
        // to `Ok(false)` (never refuse with an error) so `takes_off_on_surface` reaches
        // `loop_ccw_outside_face` as on main.
        let apex = Point3::new(0.0, 0.0, 10.0);
        let p0 = Point3::new(10.0, 0.0, 0.0);
        let p1 = Point3::new(0.0, 10.0, 0.0);
        let apex_loop = vec![line(p0, apex)?, line(apex, p1)?, line(p1, p0)?];
        assert!(
            !loop_wraps_periodic(&kernel, &surface, &natural, &apex_loop, tol)?,
            "uncertain cone loop through apex must fall back as non-wrapping"
        );

        // 2. A full-circumference loop staying clear of the apex is still certified as wrapping.
        let q = [
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(-10.0, 0.0, 0.0),
            Point3::new(0.0, -10.0, 0.0),
        ];
        let wrap_loop = vec![
            line(q[0], q[1])?,
            line(q[1], q[2])?,
            line(q[2], q[3])?,
            line(q[3], q[0])?,
        ];
        assert!(
            loop_wraps_periodic(&kernel, &surface, &natural, &wrap_loop, tol)?,
            "full-period loop clear of the apex must remain certified as wrapping"
        );

        // 3. A contractible loop clear of the apex is certified as not wrapping.
        let patch_loop = vec![
            line(Point3::new(10.0, 0.0, 0.0), Point3::new(5.0, 0.0, 5.0))?,
            line(Point3::new(5.0, 0.0, 5.0), Point3::new(0.0, 5.0, 5.0))?,
            line(Point3::new(0.0, 5.0, 5.0), Point3::new(0.0, 10.0, 0.0))?,
            line(Point3::new(0.0, 10.0, 0.0), Point3::new(10.0, 0.0, 0.0))?,
        ];
        assert!(
            !loop_wraps_periodic(&kernel, &surface, &natural, &patch_loop, tol)?,
            "contractible patch loop clear of the apex must not wrap"
        );
        Ok(())
    }
}
