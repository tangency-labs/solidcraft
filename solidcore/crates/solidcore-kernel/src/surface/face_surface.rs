//! A face's surface made from a record face's numbers: its label (what the face is), the NURBS
//! form it is parameterised on when it has one, and its parameter box. The one constructor of
//! a record face's surface, for the conversion of a body's faces; beside
//! [`from_parameters`](crate::surface::from_parameters), which it calls for the labels with
//! parameters of their own.
//!
//! Not upstream: SolidCraft's flat-array import of faces (a revolution's exact NURBS, a ball
//! patch on its net, an analytic face on its NURBS form, the recognition of revolutions and
//! extruded circles as analytic surfaces), moved into the kernel (docs/layers.md §1).
//!
//! **Exact classes at bound 0** (owner rule 13564): an analytic face is made only once its
//! NURBS is proved to lie on it (`lies_on`, through
//! [`AnalyticSupport::build`](crate::surface::implicit::AnalyticSupport::build) or
//! [`from_parameters`](crate::surface::from_parameters)); a ball patch only once its net
//! and the curves of its loops are certified on its sphere ([`BallPatch::create_certified`],
//! [`sphere::curve_on_sphere`]). A revolution or a rational spline
//! is recognised as a plane, cylinder, cone, sphere or torus only when the kernel derives that
//! surface from its exact NURBS form and proves the form on it: the analytic surface then holds
//! the form as its own NURBS, so the face's parameters and pcurves stay as they are. A
//! recognition the proof refuses leaves the face its NURBS (#2540: never a class the check
//! refuses).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::{Result, SolidError};
use crate::eval::form;
use crate::eval::sphere;
use crate::eval::Curve as RecordCurve;
use crate::eval::Surface as Record;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::srf_tool::p1::PATCH_SNAP_TOL;
use crate::surface::ball_patch::BallPatch;
use crate::surface::from_parameters::{from_parameters, square_plane_axis};
use crate::surface::implicit::{AnalyticSupport, SupportKind};
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "surface::face_surface::face_surface";

/// A face's surface in the kernel.
#[derive(Debug, Clone)]
pub struct FaceSurface {
    /// The surface.
    pub surface: Surface,
    /// The face's parameter box in the surface's parameters (the face's uv domain).
    pub uv_domain: Extent2d,
    /// Whether the record's pcurves are in these parameters, so that they are the face's UV
    /// trims: true where the face's parameters are a NURBS's the record holds (a spline, a NURBS
    /// form, a ball patch's net) or a plane's (scaled by [`FaceSurface::scale`]), false where
    /// the kernel's parameters are its own (an analytic label's, a revolution's exact form),
    /// whose trims the kernel builds from the edges.
    pub trims: bool,
    /// The kernel's (u, v) of the record's, `[su u, sv v]`: a plane's parameters run along its
    /// axes made unit, so they are the record's times the axes' lengths; `[1, 1]` elsewhere.
    pub scale: [f64; 2],
}

/// The surface of a record face: `label`, parameterised on `nurbs` when given, over `domain`
/// (the face's parameter box: `nurbs`'s parameters when given, else `label`'s). `boundary` is
/// the curves of the face's loops (each edge's NURBS form, or its curve); only a ball patch's
/// label is checked against them.
///
/// - no form: an analytic label or a spline is [`from_parameters`]'s (a rational spline that is
///   an extruded circle recognised as its cylinder); a placed revolution is its exact NURBS form
///   ([`form::surface`]), recognised as an analytic surface when one is proved on it;
/// - a ball patch's form is its net, certified on its sphere, and each curve of `boundary`
///   certified on it too ([`sphere::curve_on_sphere`] at [`sphere::ON_SPHERE_REL_TOL`]; a
///   curve that is not a NURBS is not certified);
/// - a revolution's form is that NURBS, recognised as above;
/// - an analytic label's form is that NURBS, proved on the analytic surface of the label's own
///   numbers.
///
/// A label its form does not prove (a ball patch's net or a loop curve off its sphere, an
/// analytic label's numbers off its form) is dropped, and the face is its exact NURBS (owner
/// 22254: a valid body is never refused, and the form's numbers are never put under the label).
///
/// # Errors
///
/// `InvalidInput` for a form that is not a spline, a ball patch without its form, or a
/// revolution with no exact form; those of [`from_parameters`] and the constructors.
pub fn face_surface(
    k: &Kernel,
    label: &Record,
    nurbs: Option<&Record>,
    domain: [[f64; 2]; 2],
    boundary: &[RecordCurve],
) -> Result<FaceSurface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let Some(n) = nurbs else {
        return match label {
            Record::BallPatch { .. } => Err(bad("a ball patch without its NURBS form")),
            Record::PlacedRevolution { .. } => {
                let (f, fdom) = form::surface(label, domain)
                    .ok_or_else(|| bad("a revolution with no exact NURBS form"))?;
                let (net, uv_domain) = spline(k, &f, fdom)?;
                Ok(FaceSurface {
                    surface: recognised(k, net, &REVOLVED)?,
                    uv_domain,
                    trims: false,
                    scale: [1.0, 1.0],
                })
            }
            Record::RationalSpline { .. } => {
                let (net, uv_domain) = spline(k, label, domain)?;
                let surface = if extruded(&net) {
                    recognised(k, net, &[SupportKind::Cylinder])?
                } else {
                    Surface::from(net)
                };
                Ok(FaceSurface {
                    surface,
                    uv_domain,
                    trims: true,
                    scale: [1.0, 1.0],
                })
            }
            Record::Spline { .. } => {
                let (surface, uv_domain) = from_parameters(k, label, domain)?;
                Ok(FaceSurface {
                    surface,
                    uv_domain,
                    trims: true,
                    scale: [1.0, 1.0],
                })
            }
            Record::Plane { u_axis, v_axis, .. } => plane(k, label, domain, *u_axis, *v_axis, None),
            Record::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => plane(k, label, domain, *u_point, *v_point, Some(*origin)),
            _ => {
                let (surface, uv_domain) = from_parameters(k, label, domain)?;
                Ok(FaceSurface {
                    surface,
                    uv_domain,
                    trims: false,
                    scale: [1.0, 1.0],
                })
            }
        };
    };
    let (net, uv_domain) = spline(k, n, domain)?;
    let surface = match label {
        Record::BallPatch { center, radius } => {
            let centre = Point3::new(center[0], center[1], center[2]);
            let loop_on = boundary.iter().all(|c| {
                sphere::curve_on_sphere(c, *center, *radius, sphere::ON_SPHERE_REL_TOL).is_ok()
            });
            match loop_on.then(|| BallPatch::create_certified(&net, centre, *radius)) {
                Some(Ok(b)) => Surface::from(b),
                Some(Err(e @ (SolidError::Unported { .. } | SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }))) => {
                    return Err(e)
                }
                // owner 22254: a label its form or its loop does not prove is dropped; the
                // face is its exact NURBS
                Some(Err(_)) | None => Surface::from(net),
            }
        }
        Record::PlacedRevolution { .. } => recognised(k, net, &REVOLVED)?,
        Record::Cylinder { .. }
        | Record::Cone { .. }
        | Record::Sphere { .. }
        | Record::Torus { .. } => labelled(k, label, net)?,
        _ => return Err(bad("a NURBS form is given for a cylinder, cone, sphere, torus, ball patch or revolution only")),
    };
    Ok(FaceSurface {
        surface,
        uv_domain,
        trims: true,
        scale: [1.0, 1.0],
    })
}

/// `made`, a spline face's surface, kept to the piece of it between the knots nearest the
/// face on either side across which the surface is not tangent continuous (the kernel's own
/// [`Surface::calculate_continuities`], which the check's `SmSurface` Test #4 reads). `within`
/// is a box the face's loops lie in, `[[u0, u1], [v0, v1]]` (the hull of its pcurves' control
/// points). The piece's points and parameters are the surface's
/// ([`BSplineSurface::copy_sub_patch`], by knot insertion), so the face's pcurves stand as they
/// are, and its box is cut to the piece. A surface tangent continuous across every knot, one
/// whose crease runs inside the face, one the loops leave (a closed surface's loops lifted past
/// its range, which need it closed on itself), one whose piece has a second knot within the
/// extraction's snap of a bound ([`extracted_as_asked`]), one that is not a B-spline, and one
/// whose continuities the kernel cannot read, are returned as they are.
///
/// A crease at knot `t` is at the face's edge where the box reaches past `t` by no more than
/// `100 SM_EFF_ZERO (1 + |t|)`: the distance within which [`BSplineSurface::split_at`] takes a
/// parameter for the knot `t` itself, so a pcurve ending on the knot to the rounding of its
/// coordinates ends on it.
///
/// Not upstream. A STEP face may lie on one span of a spline whose spans beyond the face meet it
/// at a crease: a corner's surface written with the sides it continues into. The crease is no
/// part of the face, but a surface creased in its own domain fails the check's Test #4, and an
/// offset of the face read the surface's normal on the far side of the crease at the face's
/// edge (an offset evaluates at a knot from the span past it), which left a gap between the
/// offset face and its neighbour's: a block whose cubic corners are written that way was
/// refused by Shell.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from reading the continuities; those of the
/// extraction.
pub fn on_smooth_piece(
    k: &Kernel,
    made: FaceSurface,
    within: [[f64; 2]; 2],
) -> Result<FaceSurface> {
    let SurfaceKind::BSpline(net) = made.surface.kind() else {
        return Ok(made);
    };
    let Some(piece) = smooth_piece(k, &made.surface, within)? else {
        return Ok(made);
    };
    let surface = Surface::from(net.copy_sub_patch(&piece)?);
    let uv_domain = made.uv_domain.intersect(&piece)?;
    Ok(FaceSurface {
        surface,
        uv_domain,
        ..made
    })
}

/// A record spline `label` kept to the piece of it between the knots nearest a face on either
/// side across which it is not tangent continuous, as [`on_smooth_piece`] keeps a face's
/// surface, as the record's spline again ([`spline_record`]): `None` where it is kept as it is
/// (no crease beside the face, a crease inside it, not a spline). `domain` is the face's box,
/// within the spline's knots; `within` the box the face's loops lie in (the hull of its pcurves'
/// control points). For a reader writing a face's record, so that every consumer of the record
/// reads the piece.
///
/// # Errors
///
/// Those of [`from_parameters`] and [`on_smooth_piece`].
pub fn spline_on_smooth_piece(
    k: &Kernel,
    label: &Record,
    domain: [[f64; 2]; 2],
    within: [[f64; 2]; 2],
) -> Result<Option<Record>> {
    if !matches!(label, Record::Spline { .. } | Record::RationalSpline { .. }) {
        return Ok(None);
    }
    let (net, _) = spline(k, label, domain)?;
    let whole = Surface::from(net.copy());
    let Some(piece) = smooth_piece(k, &whole, within)? else {
        return Ok(None);
    };
    spline_record(&net.copy_sub_patch(&piece)?).map(Some)
}

/// The box of the piece of B-spline `surface` between the knots nearest the box `within` on
/// either side across which the surface is below tangent continuity
/// ([`Surface::calculate_continuities`]), a crease within `100 SM_EFF_ZERO (1 + |t|)` of
/// `within` counting as beyond it; `None` where there is no such crease beside `within`, one
/// lies inside it, `within` reaches past the surface's knots, a bound of the piece has a second
/// knot beside it ([`extracted_as_asked`]), or the knots or continuities cannot be read
/// ([`on_smooth_piece`]).
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from reading the continuities.
fn smooth_piece(k: &Kernel, surface: &Surface, within: [[f64; 2]; 2]) -> Result<Option<Extent2d>> {
    let Some(creases) = creases_of(k, surface)? else {
        return Ok(None);
    };
    let mut piece = [[0.0; 2]; 2];
    let mut cut = false;
    for ((([first, last], at), [lo, hi]), out) in creases.iter().zip(within).zip(piece.iter_mut()) {
        let snap = |t: f64| 100.0 * EFF_ZERO * (1.0 + t.abs());
        if lo < first - snap(*first) || hi > last + snap(*last) {
            // loops past a closed surface's range, not yet divided at its seam (the STEP reader's
            // seam completion reads such a record through this import): they need it closed
            return Ok(None);
        }
        let (mut from, mut to) = (*first, *last);
        for &t in at {
            if t <= lo + snap(t) {
                from = from.max(t);
            } else if t >= hi - snap(t) {
                to = to.min(t);
            } else {
                // a crease inside the face is the face's own
                return Ok(None);
            }
        }
        cut |= from > *first || to < *last;
        *out = [from, to];
    }
    let [[u0, u1], [v0, v1]] = piece;
    if !cut || !extracted_as_asked(k, surface, piece)? {
        return Ok(None);
    }
    Ok(Some(Extent2d::from_bounds(u0, v0, u1, v1)))
}

/// Whether [`BSplineSurface::copy_sub_patch`] keeps `piece` (`[[u0, u1], [v0, v1]]`, on knots of
/// B-spline `surface`) as it is asked: no knot of the surface but the bound itself lies within
/// [`PATCH_SNAP_TOL`] of a bound. The extraction (`N_SrfExtractPatch`) moves each bound to the
/// first knot it finds within that distance and then scales the patch it cut back to the asked
/// box, so a bound with a second knot beside it would give a piece with other points at the
/// asked parameters. `false` too where the knots cannot be read.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from reading the knots.
fn extracted_as_asked(k: &Kernel, surface: &Surface, piece: [[f64; 2]; 2]) -> Result<bool> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    for (dir, bounds) in [SurfParamType::U, SurfParamType::V].into_iter().zip(piece) {
        let knots = match surface.knots_with_nurb(k, dir, None) {
            Ok((knots, _)) => knots,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        let beside = |b: f64| {
            knots
                .iter()
                .any(|&t| t != b && (t - b).abs() < PATCH_SNAP_TOL)
        };
        if bounds.into_iter().any(beside) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where a B-spline surface is below tangent continuity, in u and in v: each direction's knot
/// range `[first, last]` and its inner knots across which the surface is not tangent continuous
/// ([`Surface::calculate_continuities`], which the check's `SmSurface` Test #4 reads).
pub type Creases = [([f64; 2], Vec<f64>); 2];

/// The creases of `surface` ([`Creases`]); `None` where its knots or continuities cannot be read.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from reading the continuities.
fn creases_of(k: &Kernel, surface: &Surface) -> Result<Option<Creases>> {
    use crate::geom::geom_utility::p2::ContinuityType;
    use crate::nurbs::b_spline_surface::SurfParamType;
    let mut out: Creases = [([0.0; 2], Vec::new()), ([0.0; 2], Vec::new())];
    for (dir, slot) in [SurfParamType::U, SurfParamType::V]
        .into_iter()
        .zip(out.iter_mut())
    {
        let read = surface
            .knots_with_nurb(k, dir, None)
            .and_then(|(knots, _)| Ok((knots, surface.calculate_continuities(k, dir)?.1)));
        let (knots, at_knots) = match read {
            Ok(read) => read,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            return Ok(None);
        };
        if knots.len() != at_knots.len() {
            return Ok(None);
        }
        let inner = knots
            .iter()
            .zip(&at_knots)
            .skip(1)
            .take(knots.len().saturating_sub(2));
        let creased = inner
            .filter(|(_, c)| (**c as i32) < ContinuityType::G1 as i32)
            .map(|(t, _)| *t)
            .collect();
        *slot = ([first, last], creased);
    }
    Ok(Some(out))
}

/// The creases of record spline `label` over `domain` ([`Creases`]), for a reader that decides
/// itself where a face's loops end; `None` for any other surface, and where they cannot be read.
///
/// # Errors
///
/// Those of [`from_parameters`] and of reading the continuities.
pub fn spline_creases(
    k: &Kernel,
    label: &Record,
    domain: [[f64; 2]; 2],
) -> Result<Option<Creases>> {
    if !matches!(label, Record::Spline { .. } | Record::RationalSpline { .. }) {
        return Ok(None);
    }
    let (net, _) = spline(k, label, domain)?;
    creases_of(k, &Surface::from(net.copy()))
}

/// Record spline `label` over `domain` kept to `piece` (`[[u0, u1], [v0, v1]]`, on its knots),
/// as the record's spline again: the same points and parameters
/// ([`BSplineSurface::copy_sub_patch`], by knot insertion). `None` where the extraction would
/// not keep the piece as asked, a bound with a second knot beside it ([`extracted_as_asked`]).
///
/// # Errors
///
/// Those of [`from_parameters`], of reading the knots and of the extraction.
pub fn spline_piece(
    k: &Kernel,
    label: &Record,
    domain: [[f64; 2]; 2],
    piece: [[f64; 2]; 2],
) -> Result<Option<Record>> {
    let (net, _) = spline(k, label, domain)?;
    if !extracted_as_asked(k, &Surface::from(net.copy()), piece)? {
        return Ok(None);
    }
    let [[u0, u1], [v0, v1]] = piece;
    spline_record(&net.copy_sub_patch(&Extent2d::from_bounds(u0, v0, u1, v1))?).map(Some)
}

/// A plane label's surface ([`from_parameters`]), its record pcurves its trims scaled by its
/// axes' scales ([`axis_scale`](crate::surface::from_parameters::axis_scale)): the axes `du`, `dv`, or `u_point - origin`, `v_point - origin` for a plane
/// through three points.
fn plane(
    k: &Kernel,
    label: &Record,
    domain: [[f64; 2]; 2],
    du: [f64; 3],
    dv: [f64; 3],
    through: Option<[f64; 3]>,
) -> Result<FaceSurface> {
    let (surface, uv_domain) = from_parameters(k, label, domain)?;
    let o = through.unwrap_or([0.0; 3]);
    let length = |a: [f64; 3]| {
        crate::surface::from_parameters::axis_scale(
            Point3::new(a[0], a[1], a[2]) - Point3::new(o[0], o[1], o[2]),
        )
    };
    Ok(FaceSurface {
        surface,
        uv_domain,
        trims: true,
        scale: [length(du), length(dv)],
    })
}

/// The kinds a revolution may be, in the order they are tried.
const REVOLVED: [SupportKind; 5] = [
    SupportKind::Plane,
    SupportKind::Cylinder,
    SupportKind::Cone,
    SupportKind::Sphere,
    SupportKind::Torus,
];

/// A spline record as the kernel's B-spline surface ([`from_parameters`]) and its box.
fn spline(k: &Kernel, s: &Record, domain: [[f64; 2]; 2]) -> Result<(BSplineSurface, Extent2d)> {
    if !matches!(s, Record::Spline { .. } | Record::RationalSpline { .. }) {
        return Err(SolidError::invalid_input(
            OP,
            "a NURBS form is not a spline",
        ));
    }
    let (surface, uv_domain) = from_parameters(k, s, domain)?;
    match surface.kind() {
        SurfaceKind::BSpline(b) => Ok((b.copy(), uv_domain)),
        _ => Err(SolidError::invalid_input(
            OP,
            "a spline is not the kernel's B-spline",
        )),
    }
}

/// Whether a rational spline is an extruded curve: one direction of degree 1 on two rows (the
/// structure of an extruded circle; the kernel's derivation decides whether it is one).
fn extruded(s: &BSplineSurface) -> bool {
    let Some(n) = s.gw_nurb() else { return false };
    let (p, q) = n.degrees();
    let (nu, nv) = (n.rows().count(), n.rows().next().map_or(0, <[_]>::len));
    (q == 1 && nv == 2 && p >= 2) || (p == 1 && nu == 2 && q >= 2)
}

/// The analytic surface of one of `kinds` proved on the NURBS `net` and holding it, the first
/// that is; otherwise the NURBS itself.
fn recognised(k: &Kernel, net: BSplineSurface, kinds: &[SupportKind]) -> Result<Surface> {
    for &kind in kinds {
        // a derivation stopped by its caller (cancelled, or out of fuel) is no non-match: it
        // goes up, so the NURBS is never returned in place of an answer nobody waited for
        let support = match AnalyticSupport::derive(k, kind, &net) {
            Ok(support) => support,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        match support.build(k, net.copy()) {
            Ok(s) => return Ok(s),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(Surface::from(net))
}

/// The analytic surface of a cylinder, cone, sphere or torus label on its NURBS form `net`:
/// the label's own numbers (its frame, radii and half angle, the angle in the kernel's
/// degrees), proved on the form ([`AnalyticSupport::build`]: the form lies on the label's
/// implicit surface and the analytic surface on the form's parametrisation evaluates as it),
/// holding the form. A label the form does not prove is dropped (owner 22254): the face is its
/// exact NURBS, never the analytic surface of numbers recomputed from the form under the
/// label, and never a refused body.
///
/// # Errors
///
/// Only [`SolidError::Unported`] and cancellation from the proof.
fn labelled(k: &Kernel, label: &Record, net: BSplineSurface) -> Result<Surface> {
    let Some(support) = label_support(label) else {
        return Ok(Surface::from(net));
    };
    match support.build(k, net.copy()) {
        Ok(s) => Ok(s),
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => Err(e),
        Err(_) => Ok(Surface::from(net)),
    }
}

/// A cylinder, cone, sphere or torus label's numbers as the kernel's support: the frame copied
/// as stored (its axes are checked by [`AnalyticSupport::build`]), a cone's half angle in
/// degrees. A torus's tube start moves only its parametrisation, which is its form's here.
fn label_support(label: &Record) -> Option<AnalyticSupport> {
    let placement = |f: &crate::eval::Frame| {
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        crate::geom::axis2_placement::Axis2Placement::from_stored(
            Point3::new(f.origin[0], f.origin[1], f.origin[2]),
            v(f.x_axis),
            v(f.y_axis),
        )
    };
    Some(match label {
        Record::Cylinder { frame, radius } => AnalyticSupport::Cylinder {
            placement: placement(frame),
            radius: *radius,
        },
        Record::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => AnalyticSupport::Cone {
            placement: placement(frame),
            base_radius: *radius_at_origin,
            semi_angle_deg: half_angle.to_degrees(),
        },
        Record::Sphere { frame, radius } => AnalyticSupport::Sphere {
            placement: placement(frame),
            radius: *radius,
        },
        Record::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => AnalyticSupport::Torus {
            placement: placement(frame),
            major_radius: *major_radius,
            minor_radius: *minor_radius,
        },
        _ => return None,
    })
}

const OP_BACK: &str = "surface::face_surface::record_face";

/// A kernel face's surface as the record holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordFace {
    /// What the face is: an analytic or ball-patch label, or the spline itself.
    pub surface: Record,
    /// The NURBS form the face's parameters are on, when it differs from `surface`'s own.
    pub nurbs: Option<Record>,
    /// The face's parameter box in the record's parameters.
    pub domain: [[f64; 2]; 2],
    /// The record's (u, v) of the kernel's: `[su u, sv v]` (a plane's distances along its unit
    /// axes; `[1, 1]` elsewhere, where the record's parameters are the kernel's NURBS's).
    pub scale: [f64; 2],
    /// The record's natural normal (∂S/∂u × ∂S/∂v of the record's parameters) is the
    /// kernel's, the side the face's loops are kept relative to; false where it is the
    /// other side (a plane whose scales have opposite signs), so the loops turn over.
    pub agrees: bool,
}

/// The record of the kernel's face surface `s` over `uv_domain` (the face's box in the
/// kernel's parameters), the inverse of [`face_surface`]:
///
/// - **Plane:** its placement's origin and unit axes, copied (no cross product), its y axis
///   made square to its x to the record's rounding ([`square_plane_axis`]), its box
///   and pcurves its kernel parameters times its scales: the kernel's plane is
///   `origin + su u x + sv v y` in its NURBS parameters, so the record's parameters are an
///   exact image of the kernel's, and their normals agree when `su sv > 0`.
/// - **Cylinder, cone, sphere, torus:** the label of its own kind and its own numbers
///   ([`AnalyticSupport::of`], as [`face_surface`] reads the label back, so a round trip
///   keeps them), frame copied (no cross product), angles in radians, with its NURBS as its
///   form, over the kernel's box. Exact class at bound 0: proved on the form
///   ([`AnalyticSupport::build`]: `lies_on` and the form's own parametrisation); numbers the
///   form does not prove give no label, and the face goes as its NURBS. A cone of
///   half angle under 10⁻¹² and a torus whose tube reaches its axis keep their label too: the
///   record takes them on a face that carries its form.
/// - **Ball patch:** its sphere's label on its net, certified on it
///   ([`BallPatch::create_certified`]); a net the certificate refuses goes as its NURBS.
/// - **B-spline, revolution, extrusion, procedural blend:** its NURBS (a procedural blend's
///   net, until the record has its kind).
///
/// The box ends on the NURBS's natural domain where it overshoots it by the rounding of the
/// kernel's parameters (10⁻¹² of its size: a sphere's latitudes, a cone's apex).
///
/// # Errors
///
/// `InvalidInput` for a plane with a zero or non-finite scale; `Unsupported` for a surface with no NURBS form (an
/// offset, a curve-bounded or STEP surface), which the record cannot carry exactly.
pub fn record_face(k: &Kernel, s: &Surface, uv_domain: &Extent2d) -> Result<RecordFace> {
    use crate::blend::fillet_section::station::as_b_spline;
    use crate::surface::implicit::AnalyticSupport as A;
    let bad = |reason: &'static str| SolidError::invalid_input(OP_BACK, reason);
    let box_ = [
        [uv_domain.u_min(), uv_domain.u_max()],
        [uv_domain.v_min(), uv_domain.v_max()],
    ];
    if let SurfaceKind::Plane(p) = s.kind_with_nurb(k)? {
        A::check(k, s)?;
        let (o, x, y) = p.position().canonical();
        let y = square_plane_axis(x, y).ok_or_else(|| bad("a plane's axes are not square"))?;
        let sc = p.uv_scale();
        if !(sc.x.is_finite() && sc.y.is_finite() && sc.x != 0.0 && sc.y != 0.0) {
            return Err(bad("a plane's scale is zero or not finite"));
        }
        let scaled = |[a, b]: [f64; 2], by: f64| {
            let (a, b) = (a * by, b * by);
            if a <= b {
                [a, b]
            } else {
                [b, a]
            }
        };
        return Ok(RecordFace {
            surface: Record::Plane {
                origin: [o.x, o.y, o.z],
                u_axis: [x.x, x.y, x.z],
                v_axis: [y.x, y.y, y.z],
            },
            nurbs: None,
            domain: [scaled(box_[0], sc.x), scaled(box_[1], sc.y)],
            scale: [sc.x, sc.y],
            agrees: (sc.x > 0.0) == (sc.y > 0.0),
        });
    }
    let label = match s.kind_with_nurb(k)? {
        SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => {
            // The surface's own numbers, proved on its form (`lies_on` and the form's own
            // parametrisation), as [`face_surface`] reads the label back; numbers the form
            // does not prove give no label (owner 22254): the face goes as its exact NURBS.
            let own = A::of(s).ok_or_else(|| bad("an analytic surface of no analytic kind"))?;
            let form = as_b_spline(k, s)?.ok_or_else(|| bad("the surface has no NURBS form"))?;
            let proved = match own.build(k, form.into_owned()) {
                Ok(_) => Some(own),
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Err(_) => None,
            };
            proved.map(support_record).transpose()?
        }
        SurfaceKind::BallPatch(bp) => {
            let c = bp.centre();
            match BallPatch::create_certified(bp.net(), c, bp.radius()) {
                Ok(_) => Some(Record::BallPatch {
                    center: [c.x, c.y, c.z],
                    radius: bp.radius(),
                }),
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Err(_) => None,
            }
        }
        SurfaceKind::BSpline(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::ProceduralBlend(_) => None,
        _ => {
            return Err(SolidError::Unsupported {
                operation: OP_BACK,
                reason: "a face surface with no NURBS form has no exact record",
            })
        }
    };
    let form = as_b_spline(k, s)?.ok_or_else(|| bad("the surface has no NURBS form"))?;
    let nurbs = spline_record(&form)?;
    let natural = form.natural_uv_domain();
    let onto = |[a, b]: [f64; 2], lo: f64, hi: f64| {
        let slack = 1e-12 * (1.0 + a.abs().max(b.abs()));
        let snap = |t: f64| {
            if t < lo && t >= lo - slack {
                lo
            } else if t > hi && t <= hi + slack {
                hi
            } else {
                t
            }
        };
        [snap(a), snap(b)]
    };
    let domain = [
        onto(box_[0], natural.u_min(), natural.u_max()),
        onto(box_[1], natural.v_min(), natural.v_max()),
    ];
    let (surface, nurbs) = match label {
        Some(l) => (l, Some(nurbs)),
        None => (nurbs, None),
    };
    Ok(RecordFace {
        surface,
        nurbs,
        domain,
        scale: [1.0, 1.0],
        agrees: true,
    })
}

/// The record's label of an analytic support: its own numbers, frame copied (no cross
/// product), angles in radians.
fn support_record(support: AnalyticSupport) -> Result<Record> {
    use crate::geom::axis2_placement::Axis2Placement;
    let frame = |p: &Axis2Placement| {
        let (o, x, y) = p.canonical();
        crate::eval::Frame {
            origin: [o.x, o.y, o.z],
            x_axis: [x.x, x.y, x.z],
            y_axis: [y.x, y.y, y.z],
        }
    };
    Ok(match support {
        AnalyticSupport::Cylinder { placement, radius } => Record::Cylinder {
            frame: frame(&placement),
            radius,
        },
        AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        } => Record::Cone {
            frame: frame(&placement),
            radius_at_origin: base_radius,
            half_angle: semi_angle_deg.to_radians(),
        },
        AnalyticSupport::Sphere { placement, radius } => Record::Sphere {
            frame: frame(&placement),
            radius,
        },
        AnalyticSupport::Torus {
            placement,
            major_radius,
            minor_radius,
        } => Record::Torus {
            frame: frame(&placement),
            major_radius,
            minor_radius,
            tube_start: 0.0,
        },
        AnalyticSupport::Plane { .. } => {
            return Err(SolidError::invalid_input(
                OP_BACK,
                "a plane read as another kind",
            ))
        }
    })
}

/// The label of the cylinder, cone, sphere or torus a NURBS form proves, the first of those kinds
/// that is, with the kernel's own numbers ([`AnalyticSupport::derive`], then [`AnalyticSupport::build`]:
/// the form lies on the surface and the surface evaluates as the form); `None` where no kind is
/// proved. For a writer whose format has the surface the form is, where the record holds the face
/// as that form (a round of a circle class, a blend by its definition): the record is not changed.
///
/// # Errors
///
/// `InvalidInput` for a form that is not a spline; those of [`from_parameters`], and `Unported`
/// or `Cancelled` from the proof.
pub fn analytic_label(k: &Kernel, nurbs: &Record, domain: [[f64; 2]; 2]) -> Result<Option<Record>> {
    let (net, _) = spline(k, nurbs, domain)?;
    for kind in [
        SupportKind::Cylinder,
        SupportKind::Cone,
        SupportKind::Sphere,
        SupportKind::Torus,
    ] {
        let support = match AnalyticSupport::derive(k, kind, &net) {
            Ok(support) => support,
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => return Err(e),
            Err(_) => continue,
        };
        match support.build(k, net.copy()) {
            Ok(_) => return support_record(support).map(Some),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(None)
}

/// The analytic surface (cylinder, cone, sphere or ring torus) or canonicalised surface of
/// revolution (`Record::PlacedRevolution`) that a rational B-spline surface proves over its
/// domain, together with whether the recognised record's natural normal is opposite the B-spline's.
///
/// Analytic surfaces are tried first (certified on the NURBS net by [`AnalyticSupport::derive`] and
/// [`AnalyticSupport::build`]); where none matches, [`AnalyticSupport::derive_revolution`] checks
/// for a general rational surface of revolution and canonicalises its axis and meridian half-plane
/// so two pieces rotated about the same axis share one frame. Multi-turn rational cylinders
/// (past 360°, certified on a single-turn prefix and checked over the full net) are also
/// recognised; other multi-turn sweeps and non-rational splines return `Ok(None)`.
///
/// # Errors
///
/// Propagates [`SolidError::Unported`], [`SolidError::Cancelled`] and [`SolidError::OutOfFuel`]
/// from the underlying kernel proofs.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
pub fn recognise_revolved(
    k: &Kernel,
    nurbs: &Record,
    domain: [[f64; 2]; 2],
) -> Result<Option<(Record, bool)>> {
    if !matches!(nurbs, Record::RationalSpline { .. }) {
        return Ok(None);
    }
    let stopped = |e: &SolidError| {
        matches!(
            e,
            SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
        )
    };
    let (net, _) = match spline(k, nurbs, domain) {
        Ok(pair) => pair,
        Err(e) if stopped(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let Ok(src_eval) = crate::eval::SurfaceEval::new(nurbs) else {
        return Ok(None);
    };
    let Some((ref_pt, ref_normal)) = interior_point_and_normal(&src_eval, domain) else {
        return Ok(None);
    };
    let orientation_flips = |candidate: &Record| -> Option<bool> {
        let cand_eval = crate::eval::SurfaceEval::new(candidate).ok()?;
        let uv = cand_eval.project(ref_pt, None, f64::INFINITY)?;
        let (pt, su, sv) = cand_eval.derivs(uv[0], uv[1])?;
        let scale = 1.0 + ref_pt.length();
        if !((pt - ref_pt).length() <= 1e-4 * scale) {
            return None;
        }
        let n = su.cross(sv).unitize().ok()?;
        let dot = n.dot(ref_normal);
        if !(dot.abs() > 0.99) {
            return None;
        }
        Some(dot < 0.0)
    };

    for kind in [
        SupportKind::Cylinder,
        SupportKind::Cone,
        SupportKind::Sphere,
        SupportKind::Torus,
    ] {
        let support = match AnalyticSupport::derive(k, kind, &net) {
            Ok(support) => support,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        let implicit_ok = match crate::surface::implicit::lies_on(&net, &support.implicit()) {
            Ok(ok) => ok,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        if !implicit_ok {
            continue;
        }
        let sweep_ok = match support.build(k, net.copy()) {
            Ok(built) => {
                let sd = built.step_uv_domain();
                (sd.u_max() - sd.u_min()).abs() <= 360.0 + 1e-6
                    && (kind != SupportKind::Torus
                        || (sd.v_max() - sd.v_min()).abs() <= 360.0 + 1e-6)
            }
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => non_overlapping_sweep(&net, &support),
        };
        if !sweep_ok {
            continue;
        }
        let Some(rec) = normalised_analytic_record(support, ref_pt) else {
            continue;
        };
        if let Some(flip) = orientation_flips(&rec) {
            return Ok(Some((rec, flip)));
        }
    }

    if let Some(found) = recognise_placed_revolution_from_net(k, &net, ref_pt, ref_normal, true)? {
        return Ok(Some(found));
    }
    recognise_multi_turn_cylinder(k, nurbs, &net, domain, ref_pt, &orientation_flips)
}

/// The ball a rational spline is the three-sided patch of, as its `Record::BallPatch` label: the
/// corner where three equal rounds meet, whose net has one side drawn together to a point (its
/// pole). [`recognise_revolved`] finds no sphere in such a net, which is of degree 4 along the
/// side across from the pole, where the sphere's recogniser reads arcs of degree 2 (#39921). The
/// label goes on the net as it is, so a face's (u, v), trims and seams are not touched.
///
/// Nothing is fitted. The sphere is the one that touches the net's tangent plane at the pole and
/// passes through the ends of the side across from it, and it is the label only where the
/// certificate [`face_surface`] reads a ball patch with stands: the whole net
/// ([`BallPatch::create_certified`]) and every curve of `boundary` (as [`face_surface`]'s) are on
/// it, at [`sphere::ON_SPHERE_REL_TOL`]. That certificate allows for the sphere's size, so on a
/// sphere vast beside the net it holds for any net: a flat one, whose sphere is the rounding of its
/// height over its tangent plane, or one with a bump in it. So the net must also be off the sphere
/// of twice the radius that touches it at the pole: one that lies on both shows no radius.
///
/// `None` for any other surface, a net with no pole or two, and one that turns half a turn or more
/// about its pole, which is no corner's: a ball patch is extended as a triangle of its sphere.
///
/// # Errors
///
/// Those of [`from_parameters`] and [`Surface::side_diameter`].
pub fn recognise_ball_patch(
    k: &Kernel,
    nurbs: &Record,
    domain: [[f64; 2]; 2],
    boundary: &[RecordCurve],
) -> Result<Option<Record>> {
    let Record::RationalSpline { homogeneous, .. } = nurbs else {
        return Ok(None);
    };
    let (net, _) = spline(k, nurbs, domain)?;
    let surface = Surface::from(net.copy());
    let whole = net.natural_uv_domain();
    let mut pole = None;
    for side in BoxSide::ALL {
        if surface.side_diameter(k, &whole, side)?.lower <= 0.0 && pole.replace(side).is_some() {
            return Ok(None);
        }
    }
    let Some((at, to_centre, radius)) = pole.and_then(|side| ball_at_pole(homogeneous, side))
    else {
        return Ok(None);
    };
    let centre = at + to_centre;
    let center = centre.to_array();
    let proved = boundary
        .iter()
        .all(|c| sphere::curve_on_sphere(c, center, radius, sphere::ON_SPHERE_REL_TOL).is_ok())
        && BallPatch::create_certified(&net, centre, radius).is_ok()
        && !BallPatch::is_on_sphere(
            &net,
            at + to_centre * 2.0,
            2.0 * radius,
            sphere::ON_SPHERE_REL_TOL,
        )?;
    Ok(proved.then_some(Record::BallPatch { center, radius }))
}

/// The pole, the way from it to the centre, and the radius of the one sphere a net (`rows`,
/// homogeneous, `[i along u][j along v]`) whose side `pole` is a point can lie on: tangent at the pole to the net's first legs from it,
/// and through the ends of the side across. `None` where they fix none, or the net's points are
/// not all within half a turn about the pole. Whether the net is on it is the caller's to prove.
fn ball_at_pole(rows: &[Vec<[f64; 4]>], pole: BoxSide) -> Option<(Point3, Vec3, f64)> {
    let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    // the net's lines along the pole's side, from the pole outwards
    let mut lines: Vec<Vec<Vec3>> = if pole.is_u() {
        rows.iter()
            .map(|row| row.iter().map(point).collect())
            .collect()
    } else {
        (0..rows.first()?.len())
            .map(|j| {
                rows.iter()
                    .map(|row| row.get(j).map(point))
                    .collect::<Option<Vec<Vec3>>>()
            })
            .collect::<Option<_>>()?
    };
    if pole.is_high() {
        lines.reverse();
    }
    let at = *lines.first()?.first()?;
    let ends = |line: &[Vec3]| Some((*line.first()? - at, *line.last()? - at));
    let (first_leg, last_leg) = ends(lines.get(1)?)?;
    let (_, normal) = first_leg.cross(last_leg).length_and_unit()?;
    let (start, end) = ends(lines.last()?)?;
    // a point `d` from the pole is on the sphere of centre `t normal` from it where
    // `d . d = 2 t (d . normal)`
    let along = |d: Vec3| d.dot(d) / (2.0 * d.dot(normal));
    let to_centre = 0.5 * (along(start) + along(end));
    let flat = |d: Vec3| d - normal * d.dot(normal);
    let middle = flat(start).length_and_unit()?.1 + flat(end).length_and_unit()?.1;
    let in_half_turn = lines
        .iter()
        .skip(1)
        .flatten()
        .all(|p| flat(*p - at).dot(middle) > 0.0);
    (in_half_turn && to_centre.is_finite()).then(|| (at, normal * to_centre, to_centre.abs()))
}

/// Recognise a rational B-spline surface as a canonical `Record::PlacedRevolution` (without
/// promoting it to an analytic cylinder/cone/sphere/torus), returning the revolution record and
/// whether its natural normal opposes the B-spline's.
pub(crate) fn recognise_placed_revolution(
    k: &Kernel,
    nurbs: &Record,
) -> Result<Option<(Record, bool)>> {
    let Record::RationalSpline {
        u_knots, v_knots, ..
    } = nurbs
    else {
        return Ok(None);
    };
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) = (
        u_knots.first(),
        u_knots.last(),
        v_knots.first(),
        v_knots.last(),
    ) else {
        return Ok(None);
    };
    let domain = [[u0, u1], [v0, v1]];
    let stopped = |e: &SolidError| {
        matches!(
            e,
            SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
        )
    };
    let (net, _) = match spline(k, nurbs, domain) {
        Ok(pair) => pair,
        Err(e) if stopped(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let Ok(src_eval) = crate::eval::SurfaceEval::new(nurbs) else {
        return Ok(None);
    };
    let Some((ref_pt, ref_normal)) = interior_point_and_normal(&src_eval, domain) else {
        return Ok(None);
    };
    recognise_placed_revolution_from_net(k, &net, ref_pt, ref_normal, false)
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn recognise_placed_revolution_from_net(
    k: &Kernel,
    net: &BSplineSurface,
    ref_pt: Vec3,
    ref_normal: Vec3,
    try_analytic_meridian: bool,
) -> Result<Option<(Record, bool)>> {
    let stopped = |e: &SolidError| {
        matches!(
            e,
            SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
        )
    };
    let orientation_flips = |candidate: &Record| -> Option<bool> {
        let cand_eval = crate::eval::SurfaceEval::new(candidate).ok()?;
        let uv = cand_eval.project(ref_pt, None, f64::INFINITY)?;
        let (pt, su, sv) = cand_eval.derivs(uv[0], uv[1])?;
        let scale = 1.0 + ref_pt.length();
        if !((pt - ref_pt).length() <= 1e-4 * scale) {
            return None;
        }
        let n = su.cross(sv).unitize().ok()?;
        let dot = n.dot(ref_normal);
        if !(dot.abs() > 0.99) {
            return None;
        }
        Some(dot < 0.0)
    };

    let built = match AnalyticSupport::derive_revolution(k, net) {
        Ok(surface) => surface,
        Err(e) if stopped(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let SurfaceKind::SurfOfRevolution(rev) = built.kind() else {
        return Ok(None);
    };
    let sd = rev.step_uv_domain();
    if !((sd.u_max() - sd.u_min()).abs() <= 360.0 + 1e-6) {
        return Ok(None);
    }
    let Some(gen_curve) = rev.gen_curve() else {
        return Ok(None);
    };
    let gen_ivl = gen_curve.natural_interval();
    let raw_profile = match crate::curve::from_parameters::record_of(k, gen_curve, &gen_ivl) {
        Ok(c) => c,
        Err(e) if stopped(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let profile_curve = raw_profile.nurbs.as_ref().unwrap_or(&raw_profile.curve);
    let pos = rev.position();
    let Some((origin, axis, profile)) =
        canonical_revolution(pos.origin(), pos.z_axis(), profile_curve)
    else {
        return Ok(None);
    };
    if try_analytic_meridian {
        // A degree-elevated cylinder/cone or non-canonical sphere/torus can bypass `derive` above
        // yet still have an exact straight or circular meridian. Propose the analytic candidate
        // from the canonical meridian and accept it only if `lies_on` proves every Bézier patch
        // lies on it.
        if let Some(candidate) = analytic_from_meridian(origin, axis, &profile) {
            let implicit_ok = match crate::surface::implicit::lies_on(net, &candidate.implicit()) {
                Ok(ok) => ok,
                Err(e) if stopped(&e) => return Err(e),
                Err(_) => false,
            };
            if implicit_ok && non_overlapping_sweep(net, &candidate) {
                if let Some(rec) = normalised_analytic_record(candidate, ref_pt) {
                    if let Some(flip) = orientation_flips(&rec) {
                        return Ok(Some((rec, flip)));
                    }
                }
            }
        }
    }
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // A whole turn keeps its angle 0 on the net's own sweep start, the generator as derived
    // (#27204): the face's seam edges run along that meridian, so turned to the canonical
    // half-plane the surface's seam would cross the face, and its completion fails where that
    // half-plane is off a knot line of the net. A part of a turn (one of the halves #25659 merges)
    // keeps the canonical half-plane, so the halves' records stay the same.
    let whole_turn = (sd.u_max() - sd.u_min()).abs() >= 360.0 - 1e-6;
    let rec = Record::PlacedRevolution {
        profile: Box::new(if whole_turn {
            profile_curve.clone()
        } else {
            profile
        }),
        origin: [origin.x, origin.y, origin.z],
        axis: [axis.x, axis.y, axis.z],
        matrix: identity,
        forward: false,
    };
    Ok(orientation_flips(&rec).map(|flip| (rec, flip)))
}

/// Verify that a rational NURBS proved to lie on an analytic surface of revolution does not
/// wrap past 360° (unless `allow_multi_turn_cylinder`, which instead requires >360° along the
/// winding axis and <=1e-6 along the generator) or fold back on itself along its control polygon.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn non_overlapping_sweep(net: &BSplineSurface, support: &AnalyticSupport) -> bool {
    valid_sweep(net, support, false)
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn valid_sweep(
    net: &BSplineSurface,
    support: &AnalyticSupport,
    allow_multi_turn_cylinder: bool,
) -> bool {
    use core::f64::consts::{PI, TAU};
    let Some(nurb) = net.gw_nurb() else {
        return false;
    };
    let Some(rows) = nurb
        .rows()
        .map(|row| {
            row.iter()
                .map(|c| {
                    let w = if c.w == crate::nurbs::math::NOW {
                        1.0
                    } else {
                        c.w
                    };
                    (w.is_finite()
                        && w > 0.0
                        && c.x.is_finite()
                        && c.y.is_finite()
                        && c.z.is_finite())
                    .then(|| Vec3::new(c.x / w, c.y / w, c.z / w))
                })
                .collect::<Option<Vec<Vec3>>>()
        })
        .collect::<Option<Vec<Vec<Vec3>>>>()
    else {
        return false;
    };
    let (nu, nv) = (rows.len(), rows.first().map_or(0, Vec::len));
    if nu < 2 || nv < 2 || rows.iter().any(|r| r.len() != nv) {
        return false;
    }
    let (origin, axis, torus_major) = match support {
        AnalyticSupport::Cylinder { placement, .. }
        | AnalyticSupport::Cone { placement, .. }
        | AnalyticSupport::Sphere { placement, .. } => {
            let (o, x, y) = placement.canonical();
            (o, x.cross(y), None)
        }
        AnalyticSupport::Torus {
            placement,
            major_radius,
            ..
        } => {
            let (o, x, y) = placement.canonical();
            (o, x.cross(y), Some(*major_radius))
        }
        AnalyticSupport::Plane { .. } => return false,
    };

    let monotone_turn_about = |seq: &[Vec3], o: Vec3, z: Vec3| -> Option<f64> {
        let mut prev: Option<Vec3> = None;
        let mut total = 0.0_f64;
        let mut sign = 0.0_f64;
        for &p in seq {
            let d = p - o;
            let r = d - z * d.dot(z);
            let len = r.length();
            if !(len > 1e-9) {
                continue;
            }
            let dir = r * (1.0 / len);
            if let Some(p_dir) = prev {
                let sin = z.dot(p_dir.cross(dir));
                let cos = p_dir.dot(dir);
                let step = crate::math::det::atan2(sin, cos);
                if !step.is_finite() || step.abs() >= PI - 1e-6 {
                    return None;
                }
                if step.abs() > 1e-9 {
                    if sign == 0.0 {
                        sign = step.signum();
                    } else if step * sign < -1e-9 {
                        return None;
                    }
                }
                total += step;
            }
            prev = Some(dir);
        }
        Some(total.abs())
    };

    let row_reach = |j: usize| -> f64 {
        rows.iter()
            .filter_map(|r| r.get(j))
            .map(|&p| {
                let d = p - origin;
                (d - axis * d.dot(axis)).length()
            })
            .fold(0.0_f64, f64::max)
    };
    let Some(best_j) = (0..nv).max_by(|&a, &b| row_reach(a).total_cmp(&row_reach(b))) else {
        return false;
    };
    let u_seq: Vec<Vec3> = rows.iter().filter_map(|r| r.get(best_j).copied()).collect();
    let Some(u_turn) = monotone_turn_about(&u_seq, origin, axis) else {
        return false;
    };

    let col_reach = |i: usize| -> f64 {
        rows.get(i).map_or(0.0, |r| {
            r.iter()
                .map(|&p| {
                    let d = p - origin;
                    (d - axis * d.dot(axis)).length()
                })
                .fold(0.0_f64, f64::max)
        })
    };
    let Some(best_i) = (0..nu).max_by(|&a, &b| col_reach(a).total_cmp(&col_reach(b))) else {
        return false;
    };
    let Some(v_seq) = rows.get(best_i) else {
        return false;
    };
    let Some(v_turn) = monotone_turn_about(v_seq, origin, axis) else {
        return false;
    };
    if allow_multi_turn_cylinder {
        if !matches!(support, AnalyticSupport::Cylinder { .. })
            || !(u_turn.max(v_turn) > TAU + 1e-6)
            || !(u_turn.min(v_turn) <= 1e-6)
        {
            return false;
        }
    } else if !(u_turn <= TAU + 1e-6 && v_turn <= TAU + 1e-6) {
        return false;
    }

    let meridian = if u_turn >= v_turn { v_seq } else { &u_seq };
    if let Some(major) = torus_major {
        // Check the tube sweep along the meridian direction (the one with smaller axis turn).
        let Some(e_r) = meridian.iter().find_map(|&p| {
            let d = p - origin;
            (d - axis * d.dot(axis)).unitize().ok()
        }) else {
            return false;
        };
        let tube_centre = origin + e_r * major;
        let tube_axis = axis.cross(e_r);
        let Some(tube_turn) = monotone_turn_about(meridian, tube_centre, tube_axis) else {
            return false;
        };
        if !(tube_turn <= TAU + 1e-6) {
            return false;
        }
    } else {
        // Check that the generator direction never folds back on itself (axial monotonicity for
        // cylinders/cones, latitude monotonicity for spheres).
        let monotone_scalar = |vals: &[f64]| -> bool {
            let mut sign = 0.0_f64;
            for (&a, &b) in vals.iter().zip(vals.iter().skip(1)) {
                let step = b - a;
                if !step.is_finite() {
                    return false;
                }
                if step.abs() > 1e-9 {
                    if sign == 0.0 {
                        sign = step.signum();
                    } else if step * sign < -1e-9 {
                        return false;
                    }
                }
            }
            sign != 0.0
        };
        let coords: Vec<f64> = match support {
            AnalyticSupport::Cylinder { .. } | AnalyticSupport::Cone { .. } => {
                meridian.iter().map(|&p| (p - origin).dot(axis)).collect()
            }
            AnalyticSupport::Sphere { .. } => meridian
                .iter()
                .map(|&p| {
                    let d = p - origin;
                    let z = d.dot(axis);
                    let r = (d - axis * z).length();
                    crate::math::det::atan2(z, r)
                })
                .collect(),
            _ => return false,
        };
        if !monotone_scalar(&coords) {
            return false;
        }
    }
    true
}

/// Propose an analytic candidate (cylinder, cone, sphere or ring torus) from a canonicalised
/// revolution meridian in the half-plane `(x_ref, axis)`. The caller MUST certify the candidate
/// against the NURBS net via [`crate::surface::implicit::lies_on`].
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn analytic_from_meridian(
    origin: Vec3,
    axis: Vec3,
    profile: &RecordCurve,
) -> Option<AnalyticSupport> {
    use crate::geom::axis2_placement::Axis2Placement;
    let seed = if axis.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x_ref = (seed - axis * seed.dot(axis)).unitize().ok()?;
    let y_ref = axis.cross(x_ref);
    let eval = crate::eval::CurveEval::new(profile).ok()?;
    let [t0, t1] = match profile {
        RecordCurve::Line { .. } => [0.0, 1.0],
        RecordCurve::Circle { .. } | RecordCurve::Ellipse { .. } => [0.0, core::f64::consts::TAU],
        RecordCurve::Polyline { points } if points.len() >= 2 => [0.0, (points.len() - 1) as f64],
        RecordCurve::Spline { knots, .. } | RecordCurve::RationalSpline { knots, .. } => {
            [*knots.first()?, *knots.last()?]
        }
        _ => return None,
    };
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    let rz = |t: f64| -> Option<(f64, f64)> {
        let p = eval.point(t)? - origin;
        let r = p.dot(x_ref);
        let z = p.dot(axis);
        (r.is_finite() && z.is_finite()).then_some((r, z))
    };
    let (r0, z0) = rz(t0)?;
    let (rm, zm) = rz(0.5 * (t0 + t1))?;
    let (r1, z1) = rz(t1)?;
    let (dr, dz) = (r1 - r0, z1 - z0);
    let chord_sq = dr * dr + dz * dz;
    if !(chord_sq > 1e-18) {
        return None;
    }
    let chord = chord_sq.sqrt();
    let cross = (rm - r0) * dz - (zm - z0) * dr;
    if cross.abs() <= 1e-9 * chord_sq {
        // Straight meridian: cylinder or cone.
        if dz.abs() <= 1e-9 * chord {
            return None;
        }
        if dr.abs() <= 1e-9 * (1.0 + r0.abs() + r1.abs() + dz.abs()) {
            let radius = 0.5 * (r0 + r1);
            if !(radius > 0.0) {
                return None;
            }
            return Some(AnalyticSupport::Cylinder {
                placement: Axis2Placement::from_stored(origin, x_ref, y_ref),
                radius,
            });
        }
        let semi_angle_deg = crate::math::det::atan(dr / dz).to_degrees();
        let base_origin = origin + axis * z0;
        return Some(AnalyticSupport::Cone {
            placement: Axis2Placement::from_stored(base_origin, x_ref, y_ref),
            base_radius: r0,
            semi_angle_deg,
        });
    }
    // Curved meridian: circumcircle of the three points `(r0, z0)`, `(rm, zm)`, `(r1, z1)`.
    let (ar, az) = (rm - r0, zm - z0);
    let (br, bz) = (r1 - r0, z1 - z0);
    let denom = 2.0 * (ar * bz - az * br);
    if !(denom.is_finite() && denom.abs() > 1e-12) {
        return None;
    }
    let a2 = ar * ar + az * az;
    let b2 = br * br + bz * bz;
    let rc = r0 + (a2 * bz - b2 * az) / denom;
    let zc = z0 + (ar * b2 - br * a2) / denom;
    let (dr0, dz0) = (r0 - rc, z0 - zc);
    let radius = (dr0 * dr0 + dz0 * dz0).sqrt();
    if !(rc.is_finite() && zc.is_finite() && radius.is_finite() && radius > 0.0) {
        return None;
    }
    let centre_origin = origin + axis * zc;
    if rc.abs() <= 1e-9 * (1.0 + radius) {
        Some(AnalyticSupport::Sphere {
            placement: Axis2Placement::from_stored(centre_origin, x_ref, y_ref),
            radius,
        })
    } else if rc > radius * (1.0 + 1e-9) {
        Some(AnalyticSupport::Torus {
            placement: Axis2Placement::from_stored(centre_origin, x_ref, y_ref),
            major_radius: rc,
            minor_radius: radius,
        })
    } else {
        None
    }
}

/// An interior point and unit natural normal of `eval` over `domain`.
fn interior_point_and_normal(
    eval: &crate::eval::SurfaceEval,
    domain: [[f64; 2]; 2],
) -> Option<(Vec3, Vec3)> {
    let ([u0, u1], [v0, v1]) = (domain[0], domain[1]);
    if !(u0.is_finite() && u1.is_finite() && v0.is_finite() && v1.is_finite() && u0 < u1 && v0 < v1)
    {
        return None;
    }
    for (fu, fv) in [(0.5, 0.5), (0.37, 0.43), (0.63, 0.57), (0.25, 0.75)] {
        let u = u0 + (u1 - u0) * fu;
        let v = v0 + (v1 - v0) * fv;
        if let Some((pt, su, sv)) = eval.derivs(u, v) {
            if pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite() {
                if let Ok(n) = su.cross(sv).unitize() {
                    return Some((pt, n));
                }
            }
        }
    }
    None
}

/// Convert a derived analytic support to a record surface valid without a separate NURBS form:
/// positive cone half-angle in `(0, pi/2)` with non-negative `radius_at_origin`, and ring torus
/// with `major_radius > minor_radius`.
fn normalised_analytic_record(support: AnalyticSupport, ref_pt: Vec3) -> Option<Record> {
    let make_frame = |o: Vec3, x: Vec3, y: Vec3| crate::eval::Frame {
        origin: [o.x, o.y, o.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
    };
    match support {
        AnalyticSupport::Cylinder { placement, radius } => {
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let (o, x, y) = placement.canonical();
            Some(Record::Cylinder {
                frame: make_frame(o, x, y),
                radius,
            })
        }
        AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        } => {
            let (mut o, x, mut y) = placement.canonical();
            let mut z = x.cross(y);
            let mut half = semi_angle_deg.to_radians();
            let mut r = base_radius;
            if !(half.is_finite() && r.is_finite())
                || half.abs() <= 1e-12
                || half.abs() >= core::f64::consts::FRAC_PI_2 - 1e-12
            {
                return None;
            }
            if half < 0.0 {
                y = -y;
                z = -z;
                half = -half;
            }
            if r < 0.0 {
                let h = (ref_pt - o).dot(z);
                let shifted = r + h * crate::math::det::tan(half);
                if !(shifted.is_finite() && shifted >= 0.0) {
                    return None;
                }
                o += z * h;
                r = shifted;
            }
            Some(Record::Cone {
                frame: make_frame(o, x, y),
                radius_at_origin: r,
                half_angle: half,
            })
        }
        AnalyticSupport::Sphere { placement, radius } => {
            if !(radius.is_finite() && radius > 0.0) {
                return None;
            }
            let (o, x, y) = placement.canonical();
            Some(Record::Sphere {
                frame: make_frame(o, x, y),
                radius,
            })
        }
        AnalyticSupport::Torus {
            placement,
            major_radius,
            minor_radius,
        } => {
            if !(major_radius.is_finite()
                && minor_radius.is_finite()
                && minor_radius > 0.0
                && major_radius > minor_radius * (1.0 + 1e-9))
            {
                return None;
            }
            let (o, x, y) = placement.canonical();
            Some(Record::Torus {
                frame: make_frame(o, x, y),
                major_radius,
                minor_radius,
                tube_start: 0.0,
            })
        }
        AnalyticSupport::Plane { .. } => None,
    }
}

/// Revolution frame with its origin beside the profile, its axis oriented deterministically,
/// and its meridian rotated into a deterministic half-plane fixed solely by the axis.
fn canonical_revolution(
    raw_origin: Vec3,
    raw_axis: Vec3,
    profile: &RecordCurve,
) -> Option<(Vec3, Vec3, RecordCurve)> {
    let mut axis = raw_axis.unitize().ok()?;
    for c in [axis.x, axis.y, axis.z] {
        if c.abs() > 1e-9 {
            if c < 0.0 {
                axis = -axis;
            }
            break;
        }
    }
    // Keep the axis origin beside the profile. Moving it towards the world origin
    // makes the radial subtraction cancel two large axial vectors for a small,
    // distant part. Translation along an axis does not change its revolution.
    let origin = raw_origin;
    let seed = if axis.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x_ref = (seed - axis * seed.dot(axis)).unitize().ok()?;
    let meridian = meridian_direction(origin, axis, profile)?;
    let y_m = axis.cross(meridian);
    let y_ref = axis.cross(x_ref);
    let rot_vec = |v: Vec3| x_ref * v.dot(meridian) + y_ref * v.dot(y_m) + axis * v.dot(axis);
    let rot_pt = |p: Vec3| origin + rot_vec(p - origin);
    let canonical = transform_record_curve(profile, &rot_pt, &rot_vec)?;
    Some((origin, axis, canonical))
}

/// Unit radial direction of `profile`'s meridian plane about `(origin, axis)`.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
pub(crate) fn meridian_direction(origin: Vec3, axis: Vec3, profile: &RecordCurve) -> Option<Vec3> {
    let mut best = Vec3::new(0.0, 0.0, 0.0);
    let mut best_sq = 0.0_f64;
    let mut offer = |p: [f64; 3]| {
        let d = Vec3::new(p[0], p[1], p[2]) - origin;
        let r = d - axis * d.dot(axis);
        let sq = r.length_squared();
        if sq.is_finite() && sq > best_sq {
            best = r;
            best_sq = sq;
        }
    };
    match profile {
        RecordCurve::Line { start, end } => {
            offer(*start);
            offer(*end);
        }
        RecordCurve::Circle { frame, radius } => {
            offer(frame.origin);
            let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
            let x = Vec3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]);
            let y = Vec3::new(frame.y_axis[0], frame.y_axis[1], frame.y_axis[2]);
            for q in [
                o + x * *radius,
                o - x * *radius,
                o + y * *radius,
                o - y * *radius,
            ] {
                offer([q.x, q.y, q.z]);
            }
        }
        RecordCurve::Ellipse { frame, radii } => {
            offer(frame.origin);
            let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
            let x = Vec3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]);
            let y = Vec3::new(frame.y_axis[0], frame.y_axis[1], frame.y_axis[2]);
            for q in [
                o + x * radii[0],
                o - x * radii[0],
                o + y * radii[1],
                o - y * radii[1],
            ] {
                offer([q.x, q.y, q.z]);
            }
        }
        RecordCurve::Polyline { points } | RecordCurve::Spline { points, .. } => {
            for &p in points {
                offer(p);
            }
        }
        RecordCurve::RationalSpline { homogeneous, .. } => {
            for &h in homogeneous {
                if !(h[3].is_finite() && h[3] > 0.0) {
                    return None;
                }
                offer([h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
            }
        }
        RecordCurve::SurfaceIntersection { .. } => return None,
    }
    if !(best_sq > 1e-18) {
        return None;
    }
    best.unitize().ok()
}

/// Apply a rigid point/vector map to a record curve.
pub(crate) fn transform_record_curve(
    curve: &RecordCurve,
    map_pt: &impl Fn(Vec3) -> Vec3,
    map_vec: &impl Fn(Vec3) -> Vec3,
) -> Option<RecordCurve> {
    let pt = |a: [f64; 3]| -> [f64; 3] {
        let p = map_pt(Vec3::new(a[0], a[1], a[2]));
        [p.x, p.y, p.z]
    };
    let vec = |a: [f64; 3]| -> [f64; 3] {
        let v = map_vec(Vec3::new(a[0], a[1], a[2]));
        [v.x, v.y, v.z]
    };
    let frame = |f: &crate::eval::Frame| crate::eval::Frame {
        origin: pt(f.origin),
        x_axis: vec(f.x_axis),
        y_axis: vec(f.y_axis),
    };
    Some(match curve {
        RecordCurve::Line { start, end } => RecordCurve::Line {
            start: pt(*start),
            end: pt(*end),
        },
        RecordCurve::Circle { frame: f, radius } => RecordCurve::Circle {
            frame: frame(f),
            radius: *radius,
        },
        RecordCurve::Ellipse { frame: f, radii } => RecordCurve::Ellipse {
            frame: frame(f),
            radii: *radii,
        },
        RecordCurve::Polyline { points } => RecordCurve::Polyline {
            points: points.iter().map(|&p| pt(p)).collect(),
        },
        RecordCurve::Spline { knots, points } => RecordCurve::Spline {
            knots: knots.clone(),
            points: points.iter().map(|&p| pt(p)).collect(),
        },
        RecordCurve::RationalSpline { knots, homogeneous } => {
            let out = homogeneous
                .iter()
                .map(|&h| {
                    let w = h[3];
                    (w.is_finite() && w > 0.0).then(|| {
                        let p = map_pt(Vec3::new(h[0] / w, h[1] / w, h[2] / w));
                        [p.x * w, p.y * w, p.z * w, w]
                    })
                })
                .collect::<Option<Vec<[f64; 4]>>>()?;
            RecordCurve::RationalSpline {
                knots: knots.clone(),
                homogeneous: out,
            }
        }
        RecordCurve::SurfaceIntersection { .. } => return None,
    })
}

/// The most knot spans along u of one piece of a form that winds ([`wound_label`]): the four
/// quarters of a turn, which [`form::wound_surface`] gives one span each.
const TURN_SPANS: usize = 4;

fn knot_runs(knots: &[f64]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, t) in knots.iter().enumerate() {
        match (runs.last_mut(), i.checked_sub(1).and_then(|j| knots.get(j))) {
            (Some((_, n)), Some(before)) if before == t => *n += 1,
            _ => runs.push((i, 1)),
        }
    }
    runs
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn continuous_knots(knots: &[f64], n_ctrl: usize) -> bool {
    let Some(degree) = knots
        .len()
        .checked_sub(n_ctrl)
        .and_then(|d| d.checked_sub(1))
    else {
        return false;
    };
    if degree == 0
        || knots.iter().any(|k| !k.is_finite())
        || knots
            .iter()
            .zip(knots.iter().skip(1))
            .any(|(a, b)| !(a <= b))
    {
        return false;
    }
    let runs = knot_runs(knots);
    if runs.len() < 2 {
        return false;
    }
    let last_run = runs.len().saturating_sub(1);
    runs.get(1..last_run)
        .is_some_and(|mid| mid.iter().all(|(_, n)| *n <= degree))
}

fn transpose_rational_spline(nurbs: &Record) -> Option<Record> {
    let Record::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = nurbs
    else {
        return None;
    };
    let nu = homogeneous.len();
    let nv = homogeneous.first()?.len();
    if nu == 0 || nv == 0 || homogeneous.iter().any(|r| r.len() != nv) {
        return None;
    }
    let mut transposed = Vec::new();
    for j in 0..nv {
        let mut row = Vec::new();
        for r in homogeneous {
            row.push(*r.get(j)?);
        }
        transposed.push(row);
    }
    Some(Record::RationalSpline {
        u_knots: v_knots.clone(),
        v_knots: u_knots.clone(),
        homogeneous: transposed,
    })
}

fn u_slice_piece(
    u_knots: &[f64],
    v_knots: &[f64],
    homogeneous: &[Vec<[f64; 4]>],
    runs: &[(usize, usize)],
    degree: usize,
    from: usize,
    to: usize,
    v: [f64; 2],
) -> Option<(Record, [[f64; 2]; 2])> {
    let (&(i0, n0), &(i1, n1)) = (runs.get(from)?, runs.get(to)?);
    if n0 < degree || n1 < degree {
        return None;
    }
    let (t0, t1) = (*u_knots.get(i0)?, *u_knots.get(i1)?);
    let inner = u_knots.get(i0 + n0 - degree..i1 + degree)?;
    let mut knots = Vec::new();
    knots.push(t0);
    knots.extend_from_slice(inner);
    knots.push(t1);
    let rows = homogeneous.get(i0 + n0 - degree - 1..i1)?;
    Some((
        Record::RationalSpline {
            u_knots: knots,
            v_knots: v_knots.to_vec(),
            homogeneous: rows.to_vec(),
        },
        [[t0, t1], v],
    ))
}

fn u_prefix_piece(
    nurbs: &Record,
    v: [f64; 2],
    max_spans: usize,
) -> Option<(Record, [[f64; 2]; 2])> {
    let Record::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = nurbs
    else {
        return None;
    };
    let degree = u_knots
        .len()
        .checked_sub(homogeneous.len())?
        .checked_sub(1)?;
    if degree == 0 {
        return None;
    }
    let runs = knot_runs(u_knots);
    let spans = runs.len().checked_sub(1)?;
    let clamped = |r: Option<&(usize, usize)>| r.is_some_and(|(_, n)| *n == degree + 1);
    if spans == 0 || !clamped(runs.first()) || !clamped(runs.last()) {
        return None;
    }
    let to = max_spans.min(spans);
    u_slice_piece(u_knots, v_knots, homogeneous, &runs, degree, 0, to, v)
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn recognise_multi_turn_cylinder(
    k: &Kernel,
    nurbs: &Record,
    net: &BSplineSurface,
    domain: [[f64; 2]; 2],
    ref_pt: Vec3,
    orientation_flips: &impl Fn(&Record) -> Option<bool>,
) -> Result<Option<(Record, bool)>> {
    let Record::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = nurbs
    else {
        return Ok(None);
    };
    let nu = homogeneous.len();
    let nv = homogeneous.first().map_or(0, Vec::len);
    if nu < 2
        || nv < 2
        || homogeneous.iter().any(|r| r.len() != nv)
        || !continuous_knots(u_knots, nu)
        || !continuous_knots(v_knots, nv)
    {
        return Ok(None);
    }
    let stopped = |e: &SolidError| {
        matches!(
            e,
            SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
        )
    };
    let mut candidates = Vec::new();
    for max_spans in [TURN_SPANS, 2, 1] {
        if let Some(piece) = u_prefix_piece(nurbs, domain[1], max_spans) {
            candidates.push(piece);
        }
    }
    if let Some(transposed) = transpose_rational_spline(nurbs) {
        for max_spans in [TURN_SPANS, 2, 1] {
            if let Some(piece) = u_prefix_piece(&transposed, domain[0], max_spans) {
                candidates.push(piece);
            }
        }
    }
    for (piece_rec, piece_dom) in candidates {
        let (piece_net, _) = match spline(k, &piece_rec, piece_dom) {
            Ok(pair) => pair,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        let support = match AnalyticSupport::derive(k, SupportKind::Cylinder, &piece_net) {
            Ok(support) => support,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        let implicit_ok = match crate::surface::implicit::lies_on(net, &support.implicit()) {
            Ok(ok) => ok,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        if !implicit_ok || !valid_sweep(net, &support, true) {
            continue;
        }
        let Some(rec) = normalised_analytic_record(support, ref_pt) else {
            continue;
        };
        if let Some(flip) = orientation_flips(&rec) {
            return Ok(Some((rec, flip)));
        }
    }
    Ok(None)
}

/// The pieces of a spline record cut along u after every [`TURN_SPANS`] knot spans, each with
/// its box (`v` as given): `None` for a record that is not a clamped rational spline, for one
/// of [`TURN_SPANS`] spans or fewer, and where a cut falls on a knot the form is smooth across
/// (a knot of fewer than its degree). At a knot of the degree's multiplicity the form is two
/// forms that share one row of control points, so a piece is a slice of the knots and of the
/// rows: nothing is computed, and every piece is the form itself over its spans.
fn turn_pieces(nurbs: &Record, v: [f64; 2]) -> Option<Vec<(Record, [[f64; 2]; 2])>> {
    let Record::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = nurbs
    else {
        return None;
    };
    let degree = u_knots
        .len()
        .checked_sub(homogeneous.len())?
        .checked_sub(1)?;
    if degree == 0 {
        return None;
    }
    let runs = knot_runs(u_knots);
    let spans = runs.len().checked_sub(1)?;
    let clamped = |r: Option<&(usize, usize)>| r.is_some_and(|(_, n)| *n == degree + 1);
    if spans <= TURN_SPANS || !clamped(runs.first()) || !clamped(runs.last()) {
        return None;
    }
    let mut pieces = Vec::new();
    let mut from = 0;
    while from < spans {
        let to = (from + TURN_SPANS).min(spans);
        pieces.push(u_slice_piece(
            u_knots,
            v_knots,
            homogeneous,
            &runs,
            degree,
            from,
            to,
            v,
        )?);
        from = to;
    }
    Some(pieces)
}

/// The label of the cylinder or cone a NURBS form that winds round its axis more than a turn
/// proves (the form [`form::wound_surface`] makes for a thread's crest or flank: a quarter of a
/// turn to each knot span along u, as many as the face winds), with the kernel's own numbers;
/// `None` where it is not proved, and for a form of a turn or less, which is
/// [`analytic_label`]'s. For a writer whose format has the surface: STEP's cylinder is one turn
/// that a face's boundary may wind round, where the form laps over itself.
///
/// The proof is [`analytic_label`]'s, a turn at a time. The form is cut along u after every
/// four spans ([`turn_pieces`]: slices of its knots and rows, nothing computed). One support is
/// derived from the first piece ([`AnalyticSupport::derive`], which reads a form of one turn;
/// read off a form that laps over itself, its axis came out turned over for some numbers of
/// quarters), and every piece, the first too, must be that same support's
/// ([`AnalyticSupport::build`]: the piece lies on the surface, and the surface with the
/// support's own placement and radii evaluates as the piece). So every point of the form is
/// the support's point at the form's own parameter, and no tolerance is added to those of that
/// proof. A form whose spans are not quarters, or whose angle does not run along u, has a
/// piece the proof refuses, and is not labelled.
///
/// # Errors
///
/// `InvalidInput` for a form that is not a spline; those of [`from_parameters`], and `Unported`
/// or `Cancelled` from the proof.
pub fn wound_label(k: &Kernel, nurbs: &Record, domain: [[f64; 2]; 2]) -> Result<Option<Record>> {
    // the whole form is a spline the kernel takes, as `analytic_label` asks
    spline(k, nurbs, domain)?;
    let Some(pieces) = turn_pieces(nurbs, domain[1]) else {
        return Ok(None);
    };
    let mut nets = Vec::new();
    for (piece, piece_domain) in &pieces {
        nets.push(spline(k, piece, *piece_domain)?.0);
    }
    let Some(first) = nets.first() else {
        return Ok(None);
    };
    let stopped = |e: &SolidError| {
        matches!(
            e,
            SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
        )
    };
    'kinds: for kind in [SupportKind::Cylinder, SupportKind::Cone] {
        let support = match AnalyticSupport::derive(k, kind, first) {
            Ok(support) => support,
            Err(e) if stopped(&e) => return Err(e),
            Err(_) => continue,
        };
        for net in &nets {
            match support.build(k, net.copy()) {
                Ok(_) => {}
                Err(e) if stopped(&e) => return Err(e),
                Err(_) => continue 'kinds,
            }
        }
        return support_record(support).map(Some);
    }
    Ok(None)
}

/// A B-spline surface's NURBS as the record's spline (every weight 1) or rational spline
/// (homogeneous points copied as NLib holds them), rows along u.
///
/// # Errors
///
/// `InvalidInput` for a B-spline surface without its NURB.
pub fn spline_record(s: &BSplineSurface) -> Result<Record> {
    use crate::nurbs::math::NOW;
    let nurb = s
        .gw_nurb()
        .ok_or_else(|| SolidError::invalid_input(OP_BACK, "a B-spline without its NURB"))?;
    let (u_knots, v_knots) = (nurb.u_knots().to_vec(), nurb.v_knots().to_vec());
    let polynomial = nurb.rows().flatten().all(|p| p.w == NOW || p.w == 1.0);
    Ok(if polynomial {
        Record::Spline {
            u_knots,
            v_knots,
            points: nurb
                .rows()
                .map(|r| r.iter().map(|p| [p.x, p.y, p.z]).collect())
                .collect(),
        }
    } else {
        Record::RationalSpline {
            u_knots,
            v_knots,
            homogeneous: nurb
                .rows()
                .map(|r| {
                    r.iter()
                        .map(|p| [p.x, p.y, p.z, if p.w == NOW { 1.0 } else { p.w }])
                        .collect()
                })
                .collect(),
        }
    })
}

#[cfg(test)]
mod tests;
