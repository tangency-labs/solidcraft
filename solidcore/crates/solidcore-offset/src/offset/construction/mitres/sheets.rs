//! Stage S1 face-sheet preparation for the Stage S2 mitre construction.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.1 and §6 step 1).
//!
//! | Rust                        | Upstream                                                       |
//! |-----------------------------|----------------------------------------------------------------|
//! | [`PreparedSheet`]           | none (per-face S1 output feeding Stage S2)                     |
//! | [`SheetPlan`]               | none (all surviving sheets, dropped spines, and displacements) |
//! | [`build_offset_sheets`]     | none (replaces `FaceuseOffset` + `ReplaceImplicitOffsets`)     |
//!
//! Deviations: not upstream.
//! - Analytic faces use exact closed forms (`tolerance == 0.0`) with three-way
//!   [`SheetClass`] classification (`Regular`, `Inverted` full-360° axial-preserving
//!   swallowtail with reversed orientation, and `Spine` omitted for across-spine mitring).
//! - General B-spline faces are proved regular and certified against `S + d n` before S2
//!   runs, refusing folds with [`OffsetFailure::Folds`] naming the largest wall (D5).
//! - A repeated offset on a face already carrying an
//!   [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition)
//!   certifies against the original definition's base `S` at `d_prev + d` rather than
//!   offsetting the approximate net; unsupported procedural definitions (blends, sweeps)
//!   are refused with [`OffsetFailure::OffsetBaseKindUnsupported`].
//! - When a general B-spline sheet needs a derived extension reach, the base surface is
//!   extended first and the offset is certified over the extended base so `extended_surface`
//!   keeps its proved [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition).
//! - All displacements are populated before any sheet is built so unmoved-face reach is
//!   derived from adjacent moved faces via [`reach::extension_reach`] and is independent of
//!   face iteration order.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::curve::curve::CurveKind;
use solidcore_kernel::curve::ellipse::Ellipse;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{
    EntityRef, ErrorKind, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER,
};
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, PI};
use solidcore_kernel::nurbs::b_spline_surface::p1::BSplineSurface;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::{
    certify_regular, classify_radius, least_wall, Regularity, SheetClass,
};
use solidcore_kernel::surface::cone::p1::Cone;
use solidcore_kernel::surface::implicit::AnalyticSupport;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::side::BoxSide;
use solidcore_kernel::surface::sphere::Sphere;
use solidcore_kernel::surface::surf_of_revolution::SurfOfRevolution;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::torus::{Torus, TorusOptions};
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p3::with_nurb;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::{face, loopuse, Brep, FaceId, FaceuseId};

use crate::offset::offset_executive::p1::certified_offset_surface;
use crate::offset::offset_executive::reach;

use super::{MitreOptions, OffsetSpec, SheetId, SheetRole, SheetSide};

const OP: &str = "offset::construction::mitres::sheets";

fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

fn missing(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason)
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// An S1 offset sheet prepared for Stage S2 mitring.
#[derive(Debug, Clone)]
pub struct PreparedSheet {
    /// Dense id in [`SheetPlan::sheets`].
    pub id: SheetId,
    /// Original input face this sheet offsets.
    pub source_face: FaceId,
    /// Outward faceuse of `source_face` on the input B-rep.
    pub source_faceuse: FaceuseId,
    /// Side copy (`Forward` for standard shell/offset and thicken top, `Reversed` for thicken bottom).
    pub side: SheetSide,
    /// Signed displacement along the face's outward normal.
    pub displacement: f64,
    /// Regularity classification of the offset surface.
    pub class: SheetClass,
    /// Unextended offset surface (exact analytic or certified B-spline).
    pub base_surface: Surface,
    /// Extended offset surface used for sharp-edge SSI mitring (exact analytic or certified
    /// over the extended base).
    pub extended_surface: Surface,
    /// Proved geometric surface tolerance `τ_f` (`0.0` for exact analytics, certified bound
    /// for B-spline sheets).
    pub tolerance: f64,
    /// Original un-offset surface of `source_face` (used to evaluate exact input face normals
    /// for displacement along `S + d n`).
    pub source_surface: Surface,
    /// Whether `source_faceuse` is oriented opposite to `source_surface`'s natural normal.
    pub source_fu_opposite: bool,
    /// Whether the sheet's outward normal in `Σ` is opposite to `base_surface`'s natural normal.
    pub outward_reversed: bool,
    /// Extension margin applied to build `extended_surface`.
    pub extension_margin: f64,
}

impl PreparedSheet {
    /// Role metadata for the resulting [`super::TrimmedSheet`].
    #[must_use]
    pub fn role(&self) -> SheetRole {
        SheetRole::OffsetFace {
            source: self.source_face,
            displacement: self.displacement,
            class: self.class,
            side: self.side,
        }
    }
}

/// All S1 offset sheets for an input B-rep and [`OffsetSpec`].
#[derive(Debug)]
pub struct SheetPlan {
    /// Surviving offset sheets (`Regular` and `Inverted`), indexed by [`SheetId`].
    pub sheets: Vec<PreparedSheet>,
    /// Lookup from `(source_face, side)` to [`SheetId`].
    pub by_face: BTreeMap<(FaceId, SheetSide), SheetId>,
    /// `(source_face, side)` pairs whose offset collapsed to a 1D/0D spine (`|r + d| < tol`,
    /// no sheet emitted).
    pub spine_faces: BTreeSet<(FaceId, SheetSide)>,
    /// Signed displacement requested per `(source_face, side)`.
    pub displacements: BTreeMap<(FaceId, SheetSide), f64>,
    /// True when the spec is a two-sided thicken of a sheet body.
    pub is_thicken: bool,
    /// A thicken's unmoved copies whose extension failed, so they keep their face's own domain
    /// (`kept_if_unmoved`): the error's kind and the operation it came from, so a gap S2's
    /// closedness check then finds on such a sheet names it as its cause (#32027).
    pub unextended: BTreeMap<(FaceId, SheetSide), (ErrorKind, &'static str)>,
}

type DisplacementEntry = (FaceId, SheetSide, f64);

/// Computes the signed displacement for each `(face, side)` under `spec`.
fn face_displacements(
    spec: &OffsetSpec,
    faces: &[FaceId],
) -> Result<(Vec<DisplacementEntry>, bool)> {
    let mut entries = Vec::new();
    match spec {
        OffsetSpec::Shell {
            thickness,
            open_faces,
        } => {
            if !thickness.is_finite() {
                return Err(failed(OffsetFailure::DistanceUnresolved {
                    distance: *thickness,
                    resolution: 0.0,
                }));
            }
            for &f in faces {
                let d = if open_faces.contains(&f) {
                    0.0
                } else {
                    *thickness
                };
                entries.push((f, SheetSide::Forward, d));
            }
            Ok((entries, false))
        }
        OffsetSpec::Thicken { d1, d2 } => {
            if !d1.is_finite() || !d2.is_finite() {
                return Err(failed(OffsetFailure::DistanceUnresolved {
                    distance: d2 - d1,
                    resolution: 0.0,
                }));
            }
            for &f in faces {
                push_thickened(&mut entries, f, *d1, *d2);
            }
            Ok((entries, true))
        }
        // Each face from `0` to its own displacement: per face, the entries
        // `Thicken { d1: 0, d2: to[f] }` gives it (#34044).
        OffsetSpec::ThickenEach { to } => {
            for &f in faces {
                let d = to.get(&f).copied().ok_or_else(|| {
                    failed(OffsetFailure::Defect {
                        why: "a per-face thicken lists no displacement for a face of the body",
                    })
                })?;
                if !d.is_finite() {
                    return Err(failed(OffsetFailure::DistanceUnresolved {
                        distance: d,
                        resolution: 0.0,
                    }));
                }
                push_thickened(&mut entries, f, 0.0, d);
            }
            Ok((entries, true))
        }
        OffsetSpec::SolidOffset { distance } => {
            if !distance.is_finite() {
                return Err(failed(OffsetFailure::DistanceUnresolved {
                    distance: *distance,
                    resolution: 0.0,
                }));
            }
            for &f in faces {
                entries.push((f, SheetSide::Forward, *distance));
            }
            Ok((entries, false))
        }
        OffsetSpec::PerFace { displacements } => {
            for &f in faces {
                let d = displacements.get(&f).copied().unwrap_or(0.0);
                if !d.is_finite() {
                    return Err(failed(OffsetFailure::DistanceUnresolved {
                        distance: d,
                        resolution: 0.0,
                    }));
                }
                entries.push((f, SheetSide::Forward, d));
            }
            Ok((entries, false))
        }
    }
}

/// The two sheets of face `f` thickened between `d1` and `d2`: the `max` side `Forward`, the
/// `min` side `Reversed`.
fn push_thickened(entries: &mut Vec<DisplacementEntry>, f: FaceId, d1: f64, d2: f64) {
    entries.push((f, SheetSide::Forward, d1.max(d2)));
    entries.push((f, SheetSide::Reversed, d1.min(d2)));
}

/// Refuses outward offsets of a ring torus (`r_major > tol`) whose minor radius reaches
/// `r_major`, where the torus would close into a horn/spindle torus and fold at the inner equator.
fn check_torus_fold_bound(
    face: FaceId,
    requested_d: f64,
    r_major: f64,
    r_minor: f64,
    r_after: f64,
    tol: f64,
) -> Result<()> {
    if r_major > tol && r_after >= r_major - tol {
        return Err(failed(OffsetFailure::Folds {
            face,
            distance: requested_d,
            largest: (r_major - r_minor).max(0.0),
            at: None,
        }));
    }
    Ok(())
}

/// Classifies an analytic surface offset into `Regular`, `Inverted`, or `Spine`, and builds
/// the exact offset surface when it is not `Spine`.
///
/// `signed_surf_d` is the signed displacement along the surface's own natural normal.
pub(crate) fn offset_analytic_surface(
    k: &Kernel,
    face: FaceId,
    surface: &Surface,
    signed_surf_d: f64,
    requested_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    match surface.kind_with_nurb(k)? {
        SurfaceKind::Plane(plane) => {
            if signed_surf_d == 0.0 {
                return Ok(Some((surface.clone(), SheetClass::Regular)));
            }
            let off = plane.create_offset_surface(k, signed_surf_d)?;
            Ok(Some((Surface::from(off), SheetClass::Regular)))
        }
        SurfaceKind::Cone(cone) => offset_cone(k, cone, signed_surf_d, tol),
        SurfaceKind::Sphere(sphere) => offset_sphere(k, sphere, signed_surf_d, tol),
        SurfaceKind::Torus(torus) => offset_torus(k, face, torus, signed_surf_d, requested_d, tol),
        _ => Ok(None),
    }
}

enum RevolvedOffset {
    Exact {
        surface: Box<Surface>,
        class: SheetClass,
    },
    Spine,
    NonCircular,
}

fn offset_surf_of_revolution(
    k: &Kernel,
    face: FaceId,
    rev: &SurfOfRevolution,
    signed_surf_d: f64,
    requested_d: f64,
    tol: f64,
) -> Result<RevolvedOffset> {
    if signed_surf_d == 0.0 {
        return Ok(RevolvedOffset::Exact {
            surface: Box::new(Surface::from(rev.clone())),
            class: SheetClass::Regular,
        });
    }

    let rev_surf = Surface::from(rev.clone());
    let dom = rev_surf.natural_uv_domain_with_nurb(k)?;
    let uv_mid = dom.mid();
    let pt = rev_surf.evaluate_point(k, uv_mid)?;
    let n = rev_surf
        .evaluate_normal(k, uv_mid, Side::Right, Side::Right)?
        .unitize()?;

    if let Some(nurb) = with_nurb(k, &rev_surf)? {
        if let Some(tor) = Torus::is_nurb_surface_torus(k, &nurb, 1.0)? {
            let t_origin = tor.base.position.origin();
            let t_z = tor.base.position.z_axis().unitize()?;
            let axial = (pt - t_origin).dot(t_z);
            let axis_pt = t_origin + t_z * axial;
            let radial = (pt - t_origin) - t_z * axial;
            if let Ok(radial_dir) = radial.unitize() {
                let tube_center = axis_pt + radial_dir * tor.major_radius();
                if let Ok(out_from_tube) = (pt - tube_center).unitize() {
                    let n_tor_out = out_from_tube * torus_offset_sign(&tor);
                    let tor_aligned = if n.dot(n_tor_out) >= 0.0 {
                        tor
                    } else {
                        let opts = TorusOptions {
                            swap_uv: tor.base.swap_uv(),
                            inside_out: !tor.inside_out(),
                            circle_nurb: None,
                        };
                        Torus::create_canonical(
                            k,
                            &tor.base.position,
                            tor.major_radius(),
                            tor.minor_radius(),
                            opts,
                            None,
                        )?
                    };
                    return match offset_torus(
                        k,
                        face,
                        &tor_aligned,
                        signed_surf_d,
                        requested_d,
                        tol,
                    )? {
                        Some((surface, class)) => Ok(RevolvedOffset::Exact {
                            surface: Box::new(surface),
                            class,
                        }),
                        None => Ok(RevolvedOffset::Spine),
                    };
                }
            }
        }
    }

    let gen = rev.create_generator_from_angle(k, 0.0)?;
    let ell = match gen.kind() {
        CurveKind::Ellipse(ell) => ell.clone(),
        CurveKind::BSpline(_) => {
            let Some(ell) = Ellipse::is_nurb_curve_circle(k, &gen, None)? else {
                return Ok(RevolvedOffset::NonCircular);
            };
            ell
        }
        _ => return Ok(RevolvedOffset::NonCircular),
    };
    if !ell.is_circle_class() {
        return Ok(RevolvedOffset::NonCircular);
    }

    let pos = rev.position;
    let origin = pos.origin();
    let z_axis = pos.z_axis().unitize()?;
    let c_gen = ell.position().origin();
    let r_minor = 0.5 * (ell.radius_x + ell.radius_y);
    let z_off = (c_gen - origin).dot(z_axis);
    let axis_center = origin + z_axis * z_off;
    let radial_vec = c_gen - axis_center;
    let r_major = radial_vec.length();

    if r_major > tol {
        let off_axis = (pt - axis_center) - z_axis * (pt - axis_center).dot(z_axis);
        let radial_at_pt = off_axis.unitize()?;
        let tube_center = axis_center + radial_at_pt * r_major;
        let out_from_tube = (pt - tube_center).unitize()?;
        let sign = if n.dot(out_from_tube) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let r_after = r_minor + sign * signed_surf_d;
        check_torus_fold_bound(face, requested_d, r_major, r_minor, r_after, tol)?;
        match classify_radius(r_after, tol) {
            SheetClass::Spine => Ok(RevolvedOffset::Spine),
            class @ (SheetClass::Regular | SheetClass::Inverted) => {
                let x_tor = radial_vec.unitize()?;
                let y_tor = z_axis.cross(x_tor).unitize()?;
                let tor_pos = Axis2Placement::new(axis_center, x_tor, y_tor);
                let opts = TorusOptions {
                    swap_uv: false,
                    inside_out: sign < 0.0,
                    circle_nurb: None,
                };
                let tor = Torus::create_canonical(k, &tor_pos, r_major, r_after.abs(), opts, None)?;
                Ok(RevolvedOffset::Exact {
                    surface: Box::new(Surface::from(tor)),
                    class,
                })
            }
        }
    } else {
        let out_from_center = (pt - axis_center).unitize()?;
        let sign = if n.dot(out_from_center) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let r_after = r_minor + sign * signed_surf_d;
        match classify_radius(r_after, tol) {
            SheetClass::Spine => Ok(RevolvedOffset::Spine),
            class @ (SheetClass::Regular | SheetClass::Inverted) => {
                let x_sph = pos.x_axis().unitize()?;
                let y_sph = z_axis.cross(x_sph).unitize()?;
                let sph_pos = Axis2Placement::new(axis_center, x_sph, y_sph);
                let sph = Sphere::create_canonical(k, &sph_pos, sign * r_after.abs())?;
                Ok(RevolvedOffset::Exact {
                    surface: Box::new(Surface::from(sph)),
                    class,
                })
            }
        }
    }
}

fn cone_offset_sign(cone: &Cone) -> f64 {
    (if cone.rev.swap_uv() { -1.0 } else { 1.0 }) * (if cone.inside_out() { -1.0 } else { 1.0 })
}

/// Axial `[z_min, z_max]` extent of `cone`'s current domain projected onto its axis
/// measured from `cone.rev.position.origin()`.
fn cone_axial_span(k: &Kernel, cone: &Cone, tol: f64) -> Result<(f64, f64)> {
    let surf = Surface::from(cone.clone());
    let dom = surf.natural_uv_domain_with_nurb(k)?;
    let origin = cone.rev.position.origin();
    let z_axis = cone.rev.position.z_axis();
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for su in [0.0, 0.5, 1.0] {
        let u = dom.min.x + su * (dom.max.x - dom.min.x);
        for sv in [0.0, 0.5, 1.0] {
            let v = dom.min.y + sv * (dom.max.y - dom.min.y);
            let p = surf.evaluate_point(k, Point2::new(u, v))?;
            let z = (p - origin).dot(z_axis);
            if z < z_min {
                z_min = z;
            }
            if z > z_max {
                z_max = z;
            }
        }
    }
    if !z_min.is_finite() || !z_max.is_finite() || z_max - z_min <= tol {
        let bh = cone.bot_height();
        let th = cone.top_height();
        if bh.is_finite() && th.is_finite() && th - bh > tol {
            return Ok((bh, th));
        }
        let h = cone.height(k)?.abs();
        if h <= tol {
            return Err(SolidError::invalid_input(
                OP,
                "cone axial extent does not exceed model tolerance",
            ));
        }
        let z0 = if bh.is_finite() { bh } else { 0.0 };
        return Ok((z0, z0 + h));
    }
    Ok((z_min, z_max))
}

fn offset_cone(
    k: &Kernel,
    cone: &Cone,
    signed_surf_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        return Ok(Some((Surface::from(cone.clone()), SheetClass::Regular)));
    }
    let sign = cone_offset_sign(cone);
    let cos = det::cos(cone.semi_angle_deg * PI / 180.0);
    let sin = det::sin(cone.semi_angle_deg * PI / 180.0);
    let dr = cos * sign * signed_surf_d;
    let off_z_dist = -sin * sign * signed_surf_d;

    // Cylinder (equal radii).
    if cone.is_cylinder() {
        let r_bot = cone.bot_radius() + dr;
        match classify_radius(r_bot, tol) {
            SheetClass::Spine => return Ok(None),
            SheetClass::Regular => {
                let Some(off) = cone.create_offset_surface(k, signed_surf_d, tol)? else {
                    return Ok(None);
                };
                return Ok(Some((Surface::from(off), SheetClass::Regular)));
            }
            SheetClass::Inverted => {
                // Exact swallowtail cylinder: full 360-degree coaxial cylinder of radius |r_bot|
                // spanning the original cylinder's exact axial range so the antipodal swallowtail
                // quadrant lies inside the NURB domain (§1.1).
                let target_r = r_bot.abs();
                let (z_min, z_max) = cone_axial_span(k, cone, tol)?;
                let mut pos = cone.rev.position;
                let origin = pos.origin();
                let z_axis = pos.z_axis();
                let span = (z_max - z_min).max(cone.height(k)?.abs());
                let margin = span * 0.25 + signed_surf_d.abs() * 2.0;
                pos.set_origin(origin + z_axis * (z_min - margin));
                let height = (z_max - z_min) + 2.0 * margin;
                let off = Cone::create_canonical(
                    k,
                    &pos,
                    target_r,
                    target_r,
                    height,
                    cone.rev.swap_uv(),
                    cone.inside_out(),
                )?;
                return Ok(Some((Surface::from(off), SheetClass::Inverted)));
            }
        }
    }

    // Non-cylindrical cone: evaluate radii at the cone's actual axial span `[z_min, z_max]`
    // so placement, height, and end radii always agree even when the domain does not start
    // at `cone.rev.position.origin()`.
    let (z_min, z_max) = cone_axial_span(k, cone, tol)?;
    let r_min = cone.radius(z_min) + dr;
    let r_max = cone.radius(z_max) + dr;
    let c_bot = classify_radius(r_min, tol);
    let c_top = classify_radius(r_max, tol);
    if c_bot == SheetClass::Spine && c_top == SheetClass::Spine {
        return Ok(None);
    }
    if r_min >= tol || r_max >= tol {
        let Some(off) = cone.create_offset_surface(k, signed_surf_d, tol)? else {
            return Ok(None);
        };
        return Ok(Some((Surface::from(off), SheetClass::Regular)));
    }
    // Both ends past the axis (or one at the apex within `tol` and the other strictly past
    // it): full 360-degree inverted cone (exact swallowtail) placed at `z0 + off_z_dist`
    // with height `z1 - z0` and radii `|cone.radius(z) + dr|`.
    let mut z0 = z_min;
    let mut z1 = z_max;
    let mut target_bot = r_min.abs();
    let mut target_top = r_max.abs();
    let tan_alpha = cone.tan_semi_angle();
    if r_min > 0.0 && tan_alpha.abs() > 0.0 {
        z0 = z_min - r_min / tan_alpha;
        target_bot = 0.0;
    }
    if r_max > 0.0 && tan_alpha.abs() > 0.0 {
        z1 = z_max - r_max / tan_alpha;
        target_top = 0.0;
    }
    let height = z1 - z0;
    if height <= tol {
        return Ok(None);
    }
    let mut pos = cone.rev.position;
    let origin = pos.origin();
    let z_axis = pos.z_axis();
    pos.set_origin(origin + z_axis * (z0 + off_z_dist));
    let off = Cone::create_canonical(
        k,
        &pos,
        target_bot,
        target_top,
        height,
        cone.rev.swap_uv(),
        cone.inside_out(),
    )?;
    Ok(Some((Surface::from(off), SheetClass::Inverted)))
}

fn sphere_offset_sign(sphere: &Sphere) -> f64 {
    (if sphere.base().swap_uv() { -1.0 } else { 1.0 })
        * (if sphere.inside_out() { -1.0 } else { 1.0 })
}

fn offset_sphere(
    k: &Kernel,
    sphere: &Sphere,
    signed_surf_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        return Ok(Some((Surface::from(sphere.clone()), SheetClass::Regular)));
    }
    let sign = sphere_offset_sign(sphere);
    let r_after = sphere.radius() + sign * signed_surf_d;
    match classify_radius(r_after, tol) {
        SheetClass::Spine => Ok(None),
        SheetClass::Regular => {
            let Some(off) = sphere.create_offset_surface(k, signed_surf_d, tol)? else {
                return Ok(None);
            };
            Ok(Some((Surface::from(off), SheetClass::Regular)))
        }
        SheetClass::Inverted => {
            let off = Sphere::create_canonical(k, &sphere.base().position, sign * r_after.abs())?;
            Ok(Some((Surface::from(off), SheetClass::Inverted)))
        }
    }
}

fn torus_offset_sign(torus: &Torus) -> f64 {
    (if torus.base.swap_uv() { -1.0 } else { 1.0 }) * (if torus.inside_out() { -1.0 } else { 1.0 })
}

fn offset_torus(
    k: &Kernel,
    face: FaceId,
    torus: &Torus,
    signed_surf_d: f64,
    requested_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        return Ok(Some((Surface::from(torus.clone()), SheetClass::Regular)));
    }
    let sign = torus_offset_sign(torus);
    let r_after = torus.minor_radius() + sign * signed_surf_d;
    check_torus_fold_bound(
        face,
        requested_d,
        torus.major_radius(),
        torus.minor_radius(),
        r_after,
        tol,
    )?;
    match classify_radius(r_after, tol) {
        SheetClass::Spine => Ok(None),
        SheetClass::Regular => {
            let Some(off) = torus.create_offset_surface(k, signed_surf_d, tol)? else {
                return Ok(None);
            };
            Ok(Some((Surface::from(off), SheetClass::Regular)))
        }
        SheetClass::Inverted => {
            let target_r = r_after.abs();
            let opts = TorusOptions {
                swap_uv: torus.base.swap_uv(),
                inside_out: torus.inside_out(),
                circle_nurb: None,
            };
            let off = Torus::create_canonical(
                k,
                &torus.base.position,
                torus.major_radius(),
                target_r,
                opts,
                None,
            )?;
            Ok(Some((Surface::from(off), SheetClass::Inverted)))
        }
    }
}

/// Resolves the true base surface and cumulative signed displacement for a non-analytic
/// surface, honoring kept [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition)
/// chains so a repeated offset certifies against the original definition `S` rather than its
/// approximate net `B`. Refuses procedural blends/sweeps that cannot be certified from their net.
fn resolve_general_base(surface: &Surface, signed_surf_d: f64) -> Result<(Surface, f64)> {
    if let Some(def) = surface.offset_definition() {
        // Follow the definition's exact base when it is a bare B-spline.
        if matches!(def.base().kind(), SurfaceKind::BSpline(_))
            && def.base().procedural_definition().is_none()
        {
            return Ok((def.base().clone(), def.distance() + signed_surf_d));
        }
        return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
            surface_type: surface.type_code(),
        }));
    }
    if surface.procedural_definition().is_some() {
        return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
            surface_type: surface.type_code(),
        }));
    }
    Ok((surface.clone(), signed_surf_d))
}

/// Proves regularity and builds a certified S1 B-spline offset of `base_surface` by `total_d`,
/// returning `(certified_surface, certified_bound)`. Refuses folds with [`OffsetFailure::Folds`]
/// naming the largest valid wall (D5).
fn certify_general_offset(
    k: &Kernel,
    face: FaceId,
    base_surface: &Surface,
    total_d: f64,
    tol: f64,
) -> Result<(Surface, f64)> {
    if total_d == 0.0 {
        return Ok((base_surface.clone(), 0.0));
    }
    let Some(bsp) = with_nurb(k, base_surface)? else {
        return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
            surface_type: base_surface.type_code(),
        }));
    };
    let gw_nurb = bsp
        .gw_nurb()
        .ok_or_else(|| missing(OffsetFailure::FaceHasNoSurface { face }))?;

    match certify_regular(k, gw_nurb, total_d, None)? {
        Regularity::Regular => {}
        Regularity::Folds { largest, at } => {
            return Err(failed(OffsetFailure::Folds {
                face,
                distance: total_d,
                largest,
                at,
            }));
        }
        Regularity::NotCertified => {
            if let Some(largest) = least_wall(k, gw_nurb, total_d, None)? {
                if largest <= total_d.abs() + tol {
                    return Err(failed(OffsetFailure::Folds {
                        face,
                        distance: total_d,
                        largest,
                        at: None,
                    }));
                }
            }
            return Err(failed(OffsetFailure::NotCertified {
                face,
                distance: total_d,
            }));
        }
    }

    let base_bspline = Surface::from(BSplineSurface::from_nurb(gw_nurb.clone(), false));
    let off_surf = OffsetSurface::new(k, total_d, base_bspline, true, SS_UNKNOWN)?;
    certified_offset_surface(k, &off_surf, tol)
}

/// Derives the extension reach for an unmoved face (`d == 0`) from its actual adjacent moved
/// faces in `brep` using [`reach::extension_reach`], independent of face iteration order.
fn unmoved_face_reach(
    k: &Kernel,
    brep: &mut Brep,
    fu: FaceuseId,
    side: SheetSide,
    displacements: &BTreeMap<(FaceId, SheetSide), f64>,
    tangency_tol_rad: f64,
) -> Result<f64> {
    let mut moved_by_dist: Vec<f64> = Vec::new();
    let mut neighbour_faces: BTreeSet<FaceId> = BTreeSet::new();

    let loopuses = brep.faceuse(fu)?.loopuses.clone();
    for lu in loopuses {
        if loopuse::is_edge_loopuse(brep, lu)? {
            for eu in eu1::loopuse_edgeuses(brep, lu)? {
                if let Some(rad) = eu1::radial(brep, eu)? {
                    if let Some(nb) = eu1::face(brep, rad)? {
                        neighbour_faces.insert(nb);
                        if let Some(&nd) = displacements.get(&(nb, side)) {
                            if nd != 0.0
                                && !moved_by_dist.iter().any(|&v| v.to_bits() == nd.to_bits())
                            {
                                moved_by_dist.push(nd);
                            }
                        }
                    }
                }
            }
        }
    }

    if moved_by_dist.is_empty() {
        return Ok(0.0);
    }

    let mut max_reach = 0.0_f64;
    for nd in moved_by_dist {
        // Faces that do NOT move by `nd` are treated as unmoved relative to `nd`, while faces
        // moving by `nd` push their offset planes across `fu` by the exact sector-angle reach.
        let mut unmoved_for_nd: Vec<FaceId> = Vec::new();
        for &nb in &neighbour_faces {
            let nb_d = displacements.get(&(nb, side)).copied().unwrap_or(0.0);
            if nb_d.to_bits() != nd.to_bits() {
                unmoved_for_nd.push(nb);
            }
        }
        if let Some(r) = reach::extension_reach(k, brep, fu, nd, &unmoved_for_nd, tangency_tol_rad)?
        {
            max_reach = max_reach.max(r + nd.abs());
        }
    }
    Ok(max_reach)
}

/// The reach of a face's sheet moved by `d` on `side`: as far past the face as the neighbours'
/// offsets meet it, each neighbour at its own displacement on that side
/// ([`reach::extension_reach_with`]; a face with none is taken as moved by `d`), plus `|d|`.
/// With one displacement on a side, or 0 (unmoved), this is [`reach::extension_reach`] with
/// the unmoved faces held where they are.
///
/// # Errors
///
/// Those of [`reach::extension_reach`].
fn moved_face_reach(
    k: &Kernel,
    brep: &mut Brep,
    fu: FaceuseId,
    (d, side): (f64, SheetSide),
    displacements: &BTreeMap<(FaceId, SheetSide), f64>,
    tangency_tol_rad: f64,
) -> Result<f64> {
    // an unmoved neighbour at +0 exactly, as `extension_reach` holds it
    let other = |nb: FaceId| match displacements.get(&(nb, side)).copied() {
        Some(nd) if nd == 0.0 => 0.0,
        Some(nd) => nd,
        None => d,
    };
    let r = reach::extension_reach_with(k, brep, fu, d, &other, tangency_tol_rad)?;
    Ok(r.unwrap_or(0.0) + d.abs())
}

/// `extended` (an extension of the sheet's `base`, with what it carries: a general sheet's certified
/// bound), or `base` itself where the extension, or the certification of its offset, failed
/// and the sheet is a thicken's unmoved copy (`unmoved_twin`), whose extension is only an aid
/// to the proof and the trims: then with the failure's kind and operation, which the plan keeps
/// ([`SheetPlan::unextended`]). Work given up (a cancellation, a spent budget, an unported
/// call), and any failure for another sheet, stays an error.
///
/// # Errors
///
/// `extended`'s error, but for an unmoved copy's that is not work given up.
fn kept_if_unmoved<T>(
    base: impl FnOnce() -> T,
    extended: Result<T>,
    unmoved_twin: bool,
) -> Result<(T, Option<(ErrorKind, &'static str)>)> {
    match extended {
        Ok(extended) => Ok((extended, None)),
        Err(e) if unmoved_twin && !e.is_unported_or_cancelled() => {
            Ok((base(), Some((e.kind(), e.operation()))))
        }
        Err(e) => Err(e),
    }
}

/// The other side of a thicken's sheets.
const fn side_across(side: SheetSide) -> SheetSide {
    match side {
        SheetSide::Forward => SheetSide::Reversed,
        SheetSide::Reversed => SheetSide::Forward,
    }
}

/// How far a sheet with nothing to reach (or a step wall, whose rails are its bounds) is
/// extended past its boundary edges so each lies inside its surface's domain, not on its
/// bound: the floor S2 already extends its rails and mitre candidates by (`100 tol`, four times
/// over). On the bound, the incidence proof (`curve_on_surfaces`) charges the domain clamp's
/// slack wherever an enclosure of the edge reaches past it, which rounding and interval width
/// always do; `400 tol` clears that once a segment is halved a few times, and stays far
/// below any feature of the model. It is an aid to the proof and the trims only: every edge
/// and face of `Σ` is where it was.
pub(super) fn boundary_margin(tol: f64) -> f64 {
    tol * 100.0 * 4.0
}

/// Extends an exact analytic surface (`Plane`, `Cone`, `Sphere`, `Torus`) along each valid
/// domain side via [`Surface::continued`] so it keeps its exact analytic kind (`SurfaceKind`),
/// rather than demoting into a bounded B-spline via `extended_sides_keeping_parameters`.
pub(super) fn extend_analytic_surface(
    k: &Kernel,
    base: &Surface,
    reach_dist: f64,
) -> Result<Surface> {
    if !(reach_dist.is_finite() && reach_dist > 0.0) {
        return Ok(base.clone());
    }
    if AnalyticSupport::check(k, base).is_err() {
        return match reach::extended_by_margin(k, base, reach_dist) {
            Ok(ext) => Ok(ext),
            Err(SolidError::ExtendRefused { .. }) => Ok(base.clone()),
            Err(e) => Err(e),
        };
    }

    let mut current = base.clone();
    for side in BoxSide::ALL {
        k.check_cancelled(OP)?;
        let dom = current.natural_uv_domain_with_nurb(k)?;
        match current.continued(k, &dom, side, reach_dist) {
            Ok(grown) => current = grown,
            Err(SolidError::ExtendRefused {
                distance: Some(room),
                ..
            }) if room.is_finite() && room > 1e-9 => {
                if let Ok(grown) = current.continued(k, &dom, side, room) {
                    current = grown;
                }
            }
            Err(SolidError::ExtendRefused { .. } | SolidError::InvalidInput { .. }) => {}
            Err(SolidError::Unsupported { .. }) => {
                return match reach::extended_by_margin(k, base, reach_dist) {
                    Ok(ext) => Ok(ext),
                    Err(SolidError::ExtendRefused { .. }) => Ok(base.clone()),
                    Err(e) => Err(e),
                };
            }
            Err(e) => return Err(e),
        }
    }
    Ok(current)
}

/// Builds all Stage S1 offset sheets for `brep` under `spec`.
///
/// Exact analytics stay exact (`tolerance == 0.0`) and are classified into `Regular`,
/// `Inverted` (swallowtail), or `Spine` (omitted). General B-spline faces are proved regular
/// and certified to the B-rep tolerance (refusing folds with D5 [`OffsetFailure::Folds`]),
/// preserving kept [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition)
/// certificates across repeated offsets and derived reach extensions.
///
/// # Errors
///
/// Returns typed [`OffsetFailure`] errors when a requested displacement is non-finite, a face
/// lacks topology/surface geometry, a general surface folds or cannot be certified, or every
/// face collapses to a spine.
pub fn build_offset_sheets(
    k: &Kernel,
    brep: &mut Brep,
    spec: &OffsetSpec,
    options: &MitreOptions,
) -> Result<SheetPlan> {
    let tol = brep.tolerance();
    let faces = bp1::faces(brep, None)?;
    if faces.is_empty() {
        return Err(missing(OffsetFailure::BrepNotGiven));
    }

    let (entries, is_thicken) = face_displacements(spec, &faces)?;

    // Populate ALL requested displacements before building any sheet so unmoved-face reach
    // is completely independent of face iteration order.
    let mut displacements = BTreeMap::new();
    for &(f, side, d) in &entries {
        displacements.insert((f, side), d);
    }

    // Each moved sheet's reach, by face and side: a thicken's unmoved twin takes it too.
    let mut moved_reaches: BTreeMap<(FaceId, SheetSide), f64> = BTreeMap::new();
    let mut plan = SheetPlan {
        sheets: Vec::new(),
        by_face: BTreeMap::new(),
        spine_faces: BTreeSet::new(),
        displacements,
        is_thicken,
        unextended: BTreeMap::new(),
    };

    for (face, side, d) in entries {
        k.check_cancelled(OP)?;

        let face_rec = brep.face(face)?;
        let fu = face::p2::outer_faceuse(brep, face)?
            .or(face_rec.faceuse)
            .ok_or_else(|| missing(OffsetFailure::FaceHasNoFaceuse { face }))?;
        let surface = face_rec
            .surface
            .clone()
            .ok_or_else(|| missing(OffsetFailure::FaceHasNoSurface { face }))?;
        let fu_orient = brep.faceuse(fu)?.orientation;
        let source_fu_opposite = fu_orient == OrientType::Opposite;
        let face_sign = if source_fu_opposite { -1.0 } else { 1.0 };
        let signed_surf_d = face_sign * d;

        // Derived reach past the face for sharp-edge mitres (§5.2 of offset-and-shell.md).
        let reach_dist = if d == 0.0 {
            let own = unmoved_face_reach(
                k,
                brep,
                fu,
                side,
                &plan.displacements,
                options.tangency_tol_rad,
            )?;
            // A thicken's unmoved side (`Thicken { d1: 0, d2: d }`, #32027): its neighbours on
            // that side are unmoved too, so `own` is 0 and the sheet would keep its face's own
            // domain, every boundary edge on its bound, where the incidence proof's slack is
            // not 0 (`curve_on_surfaces`' domain clamp). It reaches as far as its own face's
            // sheet on the other side does (that sheet's |d| and mitre reach), which its step
            // walls' rails run to.
            let other = side_across(side);
            let across = match plan.displacements.get(&(face, other)).copied() {
                Some(other_d) if plan.is_thicken && other_d != 0.0 => {
                    if let Some(&r) = moved_reaches.get(&(face, other)) {
                        r
                    } else {
                        let r = moved_face_reach(
                            k,
                            brep,
                            fu,
                            (other_d, other),
                            &plan.displacements,
                            options.tangency_tol_rad,
                        )?;
                        moved_reaches.insert((face, other), r);
                        r
                    }
                }
                _ => 0.0,
            };
            let derived = own.max(across);
            if derived > 0.0 || !plan.is_thicken {
                derived
            } else {
                boundary_margin(tol)
            }
        } else if let Some(&r) = moved_reaches.get(&(face, side)) {
            r
        } else {
            let r = moved_face_reach(
                k,
                brep,
                fu,
                (d, side),
                &plan.displacements,
                options.tangency_tol_rad,
            )?;
            moved_reaches.insert((face, side), r);
            r
        };
        // A thicken's unmoved copy is extended only as an aid to the proof and the trims: where
        // its extension fails it keeps its face's own domain, and S2's closedness check says
        // so if that leaves an edge unproved (the faces then move apart, said).
        let unmoved_twin = d == 0.0 && plan.is_thicken;

        let is_pure_analytic = matches!(
            surface.kind(),
            SurfaceKind::Plane(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
        );

        let (base_surface, extended_surface, class, sheet_tol) = if is_pure_analytic {
            let Some((base, class)) =
                offset_analytic_surface(k, face, &surface, signed_surf_d, d, tol)?
            else {
                plan.spine_faces.insert((face, side));
                continue;
            };
            let (extended, failed) = kept_if_unmoved(
                || base.clone(),
                extend_analytic_surface(k, &base, reach_dist),
                unmoved_twin,
            )?;
            if let Some(failed) = failed {
                plan.unextended.insert((face, side), failed);
            }
            (base, extended, class, 0.0)
        } else {
            let revolved_exact = match surface.kind() {
                SurfaceKind::SurfOfRevolution(rev) => {
                    match offset_surf_of_revolution(k, face, rev, signed_surf_d, d, tol)? {
                        RevolvedOffset::Spine => {
                            plan.spine_faces.insert((face, side));
                            continue;
                        }
                        RevolvedOffset::Exact { surface, class } => {
                            let base = *surface;
                            let (extended, failed) = kept_if_unmoved(
                                || base.clone(),
                                extend_analytic_surface(k, &base, reach_dist),
                                unmoved_twin,
                            )?;
                            if let Some(failed) = failed {
                                plan.unextended.insert((face, side), failed);
                            }
                            Some((base, extended, class, 0.0))
                        }
                        RevolvedOffset::NonCircular => None,
                    }
                }
                _ => None,
            };
            if let Some(exact) = revolved_exact {
                exact
            } else {
                let (def_base, total_d) = resolve_general_base(&surface, signed_surf_d)?;
                let (base, base_bound) = certify_general_offset(k, face, &def_base, total_d, tol)?;
                // Extend the base surface BEFORE certifying so `extended_surface` preserves a
                // proved `OffsetDefinition` rather than stripping its certificate. An unmoved
                // copy whose extension, or the certification of the extension's offset, fails
                // keeps its face's own domain (`kept_if_unmoved`), the failure kept for the
                // closedness check to name.
                let (extended, final_tol) = if reach_dist > 0.0 {
                    let extended = match reach::extended_by_margin(k, &def_base, reach_dist) {
                        Ok(ext_base) => certify_general_offset(k, face, &ext_base, total_d, tol)
                            .map(|(ext_off, ext_bound)| (ext_off, base_bound.max(ext_bound))),
                        Err(SolidError::ExtendRefused { .. }) => Ok((base.clone(), base_bound)),
                        Err(e) => Err(e),
                    };
                    let (extended, failed) =
                        kept_if_unmoved(|| (base.clone(), base_bound), extended, unmoved_twin)?;
                    if let Some(failed) = failed {
                        plan.unextended.insert((face, side), failed);
                    }
                    extended
                } else {
                    (base.clone(), base_bound)
                };
                (base, extended, SheetClass::Regular, final_tol)
            }
        };

        let flip_for_side = side == SheetSide::Reversed;
        let flip_for_class = class == SheetClass::Inverted;
        let outward_reversed = source_fu_opposite ^ flip_for_side ^ flip_for_class;

        let id = SheetId(plan.sheets.len());
        plan.by_face.insert((face, side), id);
        plan.sheets.push(PreparedSheet {
            id,
            source_face: face,
            source_faceuse: fu,
            side,
            displacement: d,
            class,
            base_surface,
            extended_surface,
            tolerance: sheet_tol,
            source_surface: surface,
            source_fu_opposite,
            outward_reversed,
            extension_margin: reach_dist,
        });
    }

    if plan.sheets.is_empty() {
        // Every face collapsed to its spine (e.g. a closed sphere or torus inset by its radius).
        let first = *faces
            .first()
            .ok_or_else(|| missing(OffsetFailure::BrepNotGiven))?;
        let d = plan
            .displacements
            .get(&(first, SheetSide::Forward))
            .copied()
            .unwrap_or(0.0);
        return Err(Failure::new(
            OP,
            OffsetFailure::Collapses {
                face: first,
                distance: d,
                radius: d.abs(),
            },
        )
        .with_status(SM_ERR)
        .into_error());
    }

    Ok(plan)
}

/// Evaluates the input face's outward unit normal at `orig_point` on `sheet.source_surface`
/// (the exact direction along which `displacement` moves `S` to `O = S + d n`, unflipped by
/// `SheetSide::Reversed` or `SheetClass::Inverted`).
///
/// # Errors
///
/// Returns a typed failure naming `sheet.source_face` if the point cannot be inverted onto
/// `sheet.source_surface` or its normal vanishes; never substitutes an arbitrary domain point.
pub fn sheet_displacement_normal_at(
    k: &Kernel,
    sheet: &PreparedSheet,
    orig_point: Point3,
    tol: f64,
) -> Result<Vec3> {
    if let SurfaceKind::Plane(plane) = sheet.source_surface.kind() {
        let (_, n, _) = plane.is_planar();
        let n = n.unitize()?;
        return Ok(if sheet.source_fu_opposite { -n } else { n });
    }
    let dom = sheet.source_surface.natural_uv_domain_with_nurb(k)?;
    let sols = sheet
        .source_surface
        .global_point_solve::<solidcore_kernel::surface::surface::p4::NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            orig_point,
            tol,
            None,
            SolutionRequested::Single,
        )?;
    let sol = sols.as_slice().first().ok_or_else(|| {
        Failure::new(
            OP,
            OffsetFailure::Defect {
                why: "corner point did not solve onto source surface",
            },
        )
        .at(EntityRef::Face(sheet.source_face))
        .with_status(SM_ERR)
        .into_error()
    })?;
    let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
    let n = sheet
        .source_surface
        .evaluate_normal(k, uv, Side::Right, Side::Right)?;
    let n = n.unitize()?;
    Ok(if sheet.source_fu_opposite { -n } else { n })
}

/// Evaluates the signed plane equation `(point_on_plane, face_outward_unit_normal)` when
/// `sheet` is planar (`None` for curved sheets). Note: the normal is the input face's
/// outward normal (not flipped for `SheetSide::Reversed`), matching the sign of `displacement`.
#[must_use]
pub fn sheet_plane(sheet: &PreparedSheet) -> Option<(Point3, Vec3)> {
    if let SurfaceKind::Plane(plane) = sheet.base_surface.kind() {
        let (origin, n, _) = plane.is_planar();
        let n = n.unitize().ok()?;
        let n = if sheet.source_fu_opposite { -n } else { n };
        return Some((origin, n));
    }
    None
}
