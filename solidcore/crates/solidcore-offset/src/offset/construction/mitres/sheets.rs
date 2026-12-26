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
use solidcore_kernel::math::{det, EFF_ZERO, PI};
use solidcore_kernel::nurbs::b_spline_surface::p1::BSplineSurface;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::knots::Side;
use solidcore_kernel::offset::construction::sheets::{
    certify_regular, classify_radius, least_wall, Regularity, SheetClass,
};
use solidcore_kernel::surface::ball_patch::BallPatch;
use solidcore_kernel::surface::cone::p1::Cone;
use solidcore_kernel::surface::implicit::AnalyticSupport;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::procedural_blend::exact::ExactClass;
use solidcore_kernel::surface::procedural_blend::offset::{
    exact_offset, procedural_offset, BlendOffset,
};
use solidcore_kernel::surface::procedural_blend::BlendRef;
use solidcore_kernel::surface::side::BoxSide;
use solidcore_kernel::surface::sphere::Sphere;
use solidcore_kernel::surface::surf_of_revolution::SurfOfRevolution;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::surface::torus::{Torus, TorusOptions};
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p3::with_nurb;
use solidcore_kernel::topology::edgeuse::p1 as eu1;
use solidcore_kernel::topology::{face, loopuse, Brep, FaceId, FaceuseId};

use crate::offset::offset_executive::p1::offset_sheet_surface_for_kernel;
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
            let d_min = d1.min(*d2);
            let d_max = d1.max(*d2);
            for &f in faces {
                entries.push((f, SheetSide::Forward, d_max));
                entries.push((f, SheetSide::Reversed, d_min));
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

/// Classifies an analytic surface offset into `Regular`, `Inverted`, or `Spine`, and builds
/// the exact offset surface when it is not `Spine`.
///
/// `signed_surf_d` is the signed displacement along the surface's own natural normal.
pub(crate) fn offset_analytic_surface(
    k: &Kernel,
    surface: &Surface,
    signed_surf_d: f64,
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
        SurfaceKind::Torus(torus) => offset_torus(k, torus, signed_surf_d, tol),
        _ => Ok(None),
    }
}

enum RevolvedOffset {
    Exact {
        surface: Box<Surface>,
        class: SheetClass,
    },
    Spine,
    Folds {
        largest: f64,
    },
    NonCircular,
}

fn offset_surf_of_revolution(
    k: &Kernel,
    rev: &SurfOfRevolution,
    signed_surf_d: f64,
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
                    let r_after = tor_aligned.minor_radius()
                        + torus_offset_sign(&tor_aligned) * signed_surf_d;
                    if tor_aligned.major_radius() > tor_aligned.minor_radius() + tol
                        && r_after >= tor_aligned.major_radius() - tol
                    {
                        return Ok(RevolvedOffset::Folds {
                            largest: tor_aligned.major_radius() - tor_aligned.minor_radius(),
                        });
                    }
                    return match offset_torus(k, &tor_aligned, signed_surf_d, tol)? {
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
    if !(ell.is_circle_class() || (ell.radius_x - ell.radius_y).abs() <= tol * 10.0) {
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
        if r_major > r_minor + tol && r_after >= r_major - tol {
            return Ok(RevolvedOffset::Folds {
                largest: r_major - r_minor,
            });
        }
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
        if r_major > r_minor + tol && r_after >= r_major - tol {
            return Ok(RevolvedOffset::Folds {
                largest: r_major - r_minor,
            });
        }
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

pub(super) fn cone_offset_sign(cone: &Cone) -> f64 {
    (if cone.rev.swap_uv() { -1.0 } else { 1.0 }) * (if cone.inside_out() { -1.0 } else { 1.0 })
}

/// Axial `[z_min, z_max]` extent of `cone`'s current domain projected onto its axis
/// measured from `cone.rev.position.origin()`.
pub(super) fn cone_axial_span(k: &Kernel, cone: &Cone, tol: f64) -> Result<(f64, f64)> {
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
                pos.set_canonical(
                    origin + z_axis * (z_min - margin),
                    -pos.x_axis(),
                    -pos.y_axis(),
                )?;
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
    pos.set_canonical(
        origin + z_axis * (z0 + off_z_dist),
        -pos.x_axis(),
        -pos.y_axis(),
    )?;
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
    torus: &Torus,
    signed_surf_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        return Ok(Some((Surface::from(torus.clone()), SheetClass::Regular)));
    }
    let sign = torus_offset_sign(torus);
    let r_after = torus.minor_radius() + sign * signed_surf_d;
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

fn offset_ball_patch(
    k: &Kernel,
    ball: &BallPatch,
    signed_surf_d: f64,
    tol: f64,
) -> Result<Option<(Surface, Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        let s = Surface::from(ball.clone());
        return Ok(Some((s.clone(), s, SheetClass::Regular)));
    }
    let mid = ball.net().natural_uv_domain().evaluate(0.5, 0.5);
    let net_surf = Surface::from(ball.net().clone());
    let at = net_surf.evaluate_point(k, mid)?;
    let normal = net_surf.evaluate_normal(k, mid, Side::Left, Side::Left)?;
    let side = if normal.dot(at - ball.centre()) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let r_after = ball.radius() + side * signed_surf_d;
    match classify_radius(r_after, tol) {
        SheetClass::Spine => Ok(None),
        SheetClass::Regular => {
            let off = Surface::from(ball.create_offset_surface(k, signed_surf_d)?);
            Ok(Some((off.clone(), off, SheetClass::Regular)))
        }
        SheetClass::Inverted => {
            let pos = Axis2Placement::new(ball.centre(), Vec3::X, Vec3::Y);
            let sph = Surface::from(Sphere::create_canonical(k, &pos, side * r_after.abs())?);
            Ok(Some((sph.clone(), sph, SheetClass::Inverted)))
        }
    }
}

/// Resolves the true base surface and cumulative signed displacement for a non-analytic
/// surface, honoring kept [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition)
/// chains so a repeated offset certifies against the original definition `S` rather than its
/// approximate net `B`. Procedural blends/drafts without an offset definition fall through to
/// their underlying net surface.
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
    match surface.procedural_blend() {
        None
        | Some(
            BlendRef::Procedural(_)
            | BlendRef::Corner { .. }
            | BlendRef::Draft { .. }
            | BlendRef::SectionBlend { .. }
            | BlendRef::FootBlend { .. },
        ) => {}
        Some(BlendRef::Exact { round, .. }) if round.class() == ExactClass::Chord => {}
        Some(_) => {
            return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
                surface_type: surface.type_code(),
            }));
        }
    }
    if let SurfaceKind::ProceduralBlend(pb) = surface.kind() {
        return Ok((Surface::from(pb.net.clone()), signed_surf_d));
    }
    Ok((surface.clone(), signed_surf_d))
}

/// Proves regularity and builds a certified S1 B-spline offset of `base_surface` by `total_d`,
/// returning `(certified_surface, certified_bound)`. Refuses folds with [`OffsetFailure::Folds`]
/// naming the largest valid wall (D5).
fn certify_general_offset(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    base_surface: &Surface,
    total_d: f64,
    tol: f64,
    on_face: bool,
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

    let face_uv_box = if on_face {
        let surf_dom = base_surface.natural_uv_domain_with_nurb(k)?;
        let face_dom = face::p2::uv_domain(brep, face)?;
        #[allow(clippy::manual_clamp)]
        let u0 = face_dom.min.x.max(surf_dom.min.x).min(surf_dom.max.x);
        #[allow(clippy::manual_clamp)]
        let u1 = face_dom.max.x.max(surf_dom.min.x).min(surf_dom.max.x);
        #[allow(clippy::manual_clamp)]
        let v0 = face_dom.min.y.max(surf_dom.min.y).min(surf_dom.max.y);
        #[allow(clippy::manual_clamp)]
        let v1 = face_dom.max.y.max(surf_dom.min.y).min(surf_dom.max.y);
        if u1 > u0 && v1 > v0 {
            Some([u0, u1, v0, v1])
        } else {
            None
        }
    } else {
        None
    };

    let reg = if let Some(uv_box) = face_uv_box {
        let least = solidcore_kernel::offset::construction::sheets::least_wall_at(
            k,
            gw_nurb,
            total_d,
            Some(uv_box),
        )?;
        match crate::offset::offset_executive::p2::face_regularity(
            k, brep, face, gw_nurb, total_d, uv_box, least,
        )? {
            Regularity::NotCertified => match certify_regular(k, gw_nurb, total_d, None)? {
                Regularity::Regular => Regularity::Regular,
                _ => Regularity::NotCertified,
            },
            other => other,
        }
    } else {
        certify_regular(k, gw_nurb, total_d, None)?
    };
    match reg {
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
            if let Some(largest) = least_wall(k, gw_nurb, total_d, face_uv_box)? {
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
    offset_sheet_surface_for_kernel(k, &off_surf, tol)
}

/// Promotes a `SurfOfExtrusion` or bare `BSpline` carrying no kept definition onto its exact
/// analytic carrier (`Plane`, `Cone`, `Sphere`, `Torus`) when `lies_on` proves exact Bézier
/// membership across all patches. Returns `Some((analytic, normal_flipped))`.
fn try_promote_analytic(
    k: &Kernel,
    surface: &Surface,
    tol: f64,
) -> Result<Option<(Surface, bool)>> {
    if !matches!(
        surface.kind(),
        SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::BSpline(_)
    ) || surface.offset_definition().is_some()
        || surface.procedural_definition().is_some()
    {
        return Ok(None);
    }
    let Some(form) = with_nurb(k, surface)? else {
        return Ok(None);
    };
    let analytic = match form.copy_and_add_analytics(k) {
        Ok(s) => s,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    if !matches!(
        analytic.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    ) {
        return Ok(None);
    }
    let Ok(support) = AnalyticSupport::check(k, &analytic) else {
        return Ok(None);
    };
    if !solidcore_kernel::surface::implicit::lies_on(&form, &support.implicit())? {
        return Ok(None);
    }

    let dom = surface.natural_uv_domain_with_nurb(k)?;
    let mid = dom.evaluate(0.5, 0.5);
    let p_mid = surface.evaluate_point(k, mid)?;
    let n_orig = surface
        .evaluate_normal(k, mid, Side::Right, Side::Right)?
        .unitize()?;
    let an_dom = analytic.natural_uv_domain_with_nurb(k)?;
    let sols = analytic.global_point_solve::<NoObject>(
        k,
        None,
        &an_dom,
        SolverOperation::Minimize,
        p_mid,
        tol.max(1e-6),
        None,
        SolutionRequested::Single,
    )?;
    let Some(sol) = sols.as_slice().first() else {
        return Ok(None);
    };
    let uv_an = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
    let p_an = analytic.evaluate_point(k, uv_an)?;
    let n_an = analytic
        .evaluate_normal(k, uv_an, Side::Right, Side::Right)?
        .unitize()?;
    let dot = n_an.dot(n_orig);
    if p_an.distance(p_mid) > tol.max(1e-5) || dot.abs() <= 0.99 {
        return Ok(None);
    }
    Ok(Some((analytic, dot < 0.0)))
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

fn tangent_open_curved_reach(
    k: &Kernel,
    brep: &mut Brep,
    fu: FaceuseId,
    side: SheetSide,
    d: f64,
    displacements: &BTreeMap<(FaceId, SheetSide), f64>,
) -> Result<f64> {
    let mut max_chord = 0.0_f64;
    let ad = d.abs();
    let loopuses = brep.faceuse(fu)?.loopuses.clone();
    for lu in loopuses {
        k.check_cancelled(OP)?;
        if !loopuse::is_edge_loopuse(brep, lu)? {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(brep, lu)? {
            k.check_cancelled(OP)?;
            let Some(rad) = eu1::radial(brep, eu)? else {
                continue;
            };
            let Some(nb) = eu1::face(brep, rad)? else {
                continue;
            };
            if displacements.get(&(nb, side)).copied().unwrap_or(0.0) != 0.0 {
                continue;
            }
            let Some(surf) = brep.face(nb)?.surface.as_ref() else {
                continue;
            };
            let r = match surf.kind() {
                SurfaceKind::Sphere(s) => s.radius(),
                SurfaceKind::Cone(c) => c.bot_radius().max(c.top_radius()),
                SurfaceKind::Torus(t) => t.major_radius() + t.minor_radius(),
                _ => continue,
            };
            if !r.is_finite() || r <= 0.0 {
                continue;
            }
            let chord = if ad < r {
                (2.0 * r * ad - ad * ad).max(0.0).sqrt()
            } else {
                r
            };
            max_chord = max_chord.max(chord);
        }
    }
    Ok(max_chord)
}

fn extend_cone_full_turn(
    k: &Kernel,
    base: &Surface,
    cone: &Cone,
    reach_dist: f64,
    tol: f64,
) -> Result<Surface> {
    let (z_min, z_max) = cone_axial_span(k, cone, tol)?;
    let axial_margin = reach_dist + 1.0;
    let origin = cone.rev.position.origin();
    let z_axis = cone.rev.position.z_axis();
    let mut pos = cone.rev.position;

    let mut out = if cone.is_cylinder() {
        pos.set_origin(origin + z_axis * (z_min - axial_margin));
        let height = (z_max - z_min) + 2.0 * axial_margin;
        Surface::from(Cone::create_canonical(
            k,
            &pos,
            cone.bot_radius(),
            cone.bot_radius(),
            height,
            cone.rev.swap_uv(),
            cone.inside_out(),
        )?)
    } else {
        let z_lo_cand = z_min - axial_margin;
        let z_hi_cand = z_max + axial_margin;
        let tan_a = cone.tan_semi_angle().abs();
        let r_min_curr = cone.radius(z_min);
        let r_max_curr = cone.radius(z_max);
        let z_lo = if cone.radius(z_lo_cand) > tol {
            z_lo_cand
        } else if tan_a > EFF_ZERO && r_min_curr > 2.0 * tol {
            z_min - 0.5 * (r_min_curr - tol) / tan_a
        } else {
            z_min
        };
        let z_hi = if cone.radius(z_hi_cand) > tol {
            z_hi_cand
        } else if tan_a > EFF_ZERO && r_max_curr > 2.0 * tol {
            z_max + 0.5 * (r_max_curr - tol) / tan_a
        } else {
            z_max
        };
        let r_lo = cone.radius(z_lo).max(0.0);
        let r_hi = cone.radius(z_hi).max(0.0);
        let height = z_hi - z_lo;
        if height <= tol || (r_lo <= tol && r_hi <= tol) {
            return Ok(base.clone());
        }
        pos.set_origin(origin + z_axis * z_lo);
        Surface::from(Cone::create_canonical(
            k,
            &pos,
            r_lo,
            r_hi,
            height,
            cone.rev.swap_uv(),
            cone.inside_out(),
        )?)
    };

    if let Some(BlendRef::Exact { round, .. }) = base.procedural_blend() {
        out.set_exact_round(Some(round.clone()));
    }
    Ok(out)
}

/// The reach of a face's sheet moved by `d`: as far past the face as the neighbours' offsets
/// meet it ([`reach::extension_reach`], the `unmoved` faces held where they are), plus `|d|`.
///
/// # Errors
///
/// Those of [`reach::extension_reach`].
fn moved_face_reach(
    k: &Kernel,
    brep: &mut Brep,
    fu: FaceuseId,
    d: f64,
    unmoved: &[FaceId],
    tangency_tol_rad: f64,
) -> Result<f64> {
    let r = reach::extension_reach(k, brep, fu, d, unmoved, tangency_tol_rad)?;
    Ok(r.unwrap_or(0.0) + d.abs())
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
/// over).
pub(super) fn boundary_margin(tol: f64) -> f64 {
    tol * 100.0 * 4.0
}

/// Extends an exact analytic surface (`Plane`, `Cone`, `Sphere`, `Torus`) along each valid
/// domain side via [`Surface::continued`] so it keeps its exact analytic kind (`SurfaceKind`),
/// rather than demoting into a bounded B-spline via `extended_sides_keeping_parameters`.
/// Partial cones/cylinders (`turn < 360°`) are promoted to full-360° canonical surfaces with
/// axial slack (`reach_dist + 1.0`) because `Surface::continued` caps each angular side at a
/// quarter of the remaining turn, which would chop closed curve-surface intersections open.
pub(super) fn extend_analytic_surface(
    k: &Kernel,
    base: &Surface,
    reach_dist: f64,
) -> Result<Surface> {
    extend_analytic_surface_with_tol(k, base, reach_dist, EFF_ZERO.sqrt())
}

fn extend_analytic_surface_with_tol(
    k: &Kernel,
    base: &Surface,
    reach_dist: f64,
    tol: f64,
) -> Result<Surface> {
    if let SurfaceKind::Cone(cone) = base.kind() {
        if cone.rev().anal_uv_domain.u_interval().length() < 360.0 - 1e-6
            || (reach_dist.is_finite()
                && reach_dist > 0.0
                && !cone.is_cylinder()
                && (cone.bot_radius() <= tol * 2.0 || cone.top_radius() <= tol * 2.0))
        {
            return extend_cone_full_turn(k, base, cone, reach_dist.max(0.0), tol);
        }
    }
    if !(reach_dist.is_finite() && reach_dist > 0.0) {
        return Ok(base.clone());
    }
    let ext_dist = if matches!(base.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)) {
        reach_dist + reach_dist.max(1.0) * 0.25
    } else {
        reach_dist
    };

    let mut current = if AnalyticSupport::check(k, base).is_err() {
        match reach::extended_by_margin(k, base, ext_dist) {
            Ok(ext) => ext,
            Err(SolidError::ExtendRefused { .. }) => base.clone(),
            Err(e) => return Err(e),
        }
    } else {
        let mut current = base.clone();
        for side in BoxSide::ALL {
            k.check_cancelled(OP)?;
            let dom = current.natural_uv_domain_with_nurb(k)?;
            match current.continued(k, &dom, side, ext_dist) {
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
                    current = match reach::extended_by_margin(k, base, ext_dist) {
                        Ok(ext) => ext,
                        Err(SolidError::ExtendRefused { .. }) => base.clone(),
                        Err(e) => return Err(e),
                    };
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        current
    };
    if let Some(BlendRef::Exact { round, .. }) = base.procedural_blend() {
        current.set_exact_round(Some(round.clone()));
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
/// Returns `extended` (keeping its error) unless `unmoved_twin` is set and the error is not
/// cancellation/unported, in which case `base()` is returned with `(kind, operation)`.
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

/// Builds all Stage S1 offset sheets for `brep` under `spec`.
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
    let mut unmoved_by_side: BTreeMap<SheetSide, Vec<FaceId>> = BTreeMap::new();
    for &(f, side, d) in &entries {
        displacements.insert((f, side), d);
        if d == 0.0 {
            unmoved_by_side.entry(side).or_default().push(f);
        }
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

    let mut best_fold: Option<(SolidError, f64)> = None;
    for (face, side, d) in entries {
        let entry_res = (|| -> Result<()> {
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
            let unmoved_slice = unmoved_by_side.get(&side).map_or(&[][..], Vec::as_slice);
            let unmoved_twin = plan.is_thicken && d == 0.0;
            let (raw_reach, reach_dist) = if d == 0.0 {
                let own = unmoved_face_reach(
                    k,
                    brep,
                    fu,
                    side,
                    &plan.displacements,
                    options.tangency_tol_rad,
                )?;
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
                                other_d,
                                unmoved_by_side.get(&other).map_or(&[][..], Vec::as_slice),
                                options.tangency_tol_rad,
                            )?;
                            moved_reaches.insert((face, other), r);
                            r
                        }
                    }
                    _ => 0.0,
                };
                let derived = own.max(across);
                let r = if derived > 0.0 || !plan.is_thicken {
                    derived
                } else {
                    boundary_margin(tol)
                };
                (r, r)
            } else {
                let r = reach::extension_reach(
                    k,
                    brep,
                    fu,
                    d,
                    unmoved_slice,
                    options.tangency_tol_rad,
                )?
                .unwrap_or(0.0);
                let open_curve_r =
                    tangent_open_curved_reach(k, brep, fu, side, d, &plan.displacements)?;
                let total = (r + d.abs()).max(open_curve_r + d.abs());
                moved_reaches.insert((face, side), total);
                (r, total)
            };

            let mut promoted_normal_flipped = false;
            let (base_surface, extended_surface, class, sheet_tol) = if let SurfaceKind::BallPatch(
                ball,
            ) = surface.kind()
            {
                let Some((base, mut extended, class)) =
                    offset_ball_patch(k, ball, signed_surf_d, tol)?
                else {
                    plan.spine_faces.insert((face, side));
                    return Ok(());
                };
                if class == SheetClass::Regular && reach_dist > 0.0 {
                    match extend_analytic_surface_with_tol(k, &base, reach_dist, tol) {
                        Ok(ext) if matches!(ext.kind(), SurfaceKind::BallPatch(_)) => {
                            extended = ext;
                        }
                        Err(e) if e.is_cancelled() => return Err(e),
                        Ok(_) | Err(_) => {}
                    }
                }
                (base, extended, class, 0.0)
            } else {
                enum BlendSheetResult {
                    Spine,
                    Ready(Box<Surface>, Box<Surface>, SheetClass, f64),
                    FallThrough,
                }
                let blend_result = match surface.procedural_blend() {
                    Some(BlendRef::Procedural(p)) => {
                        if signed_surf_d == 0.0 {
                            BlendSheetResult::Ready(
                                Box::new(surface.clone()),
                                Box::new(surface.clone()),
                                SheetClass::Regular,
                                0.0,
                            )
                        } else {
                            match procedural_offset(k, &surface, p, signed_surf_d, tol)? {
                                Some(BlendOffset::Collapsed) => BlendSheetResult::Spine,
                                Some(BlendOffset::Round(s)) => {
                                    let base = *s;
                                    let extended = if reach_dist > 0.0 {
                                        match reach::extended_by_margin(k, &base, reach_dist) {
                                            Ok(ext) => ext,
                                            Err(SolidError::ExtendRefused { .. }) => base.clone(),
                                            Err(e) => return Err(e),
                                        }
                                    } else {
                                        base.clone()
                                    };
                                    BlendSheetResult::Ready(
                                        Box::new(base),
                                        Box::new(extended),
                                        SheetClass::Regular,
                                        tol,
                                    )
                                }
                                None => BlendSheetResult::FallThrough,
                            }
                        }
                    }
                    Some(BlendRef::Exact { round, .. }) if round.class() != ExactClass::Chord => {
                        if signed_surf_d == 0.0 {
                            BlendSheetResult::Ready(
                                Box::new(surface.clone()),
                                Box::new(surface.clone()),
                                SheetClass::Regular,
                                0.0,
                            )
                        } else {
                            let mut kind_only = surface.clone();
                            kind_only.set_exact_round(None);
                            let kind_analytic = matches!(
                                kind_only.kind(),
                                SurfaceKind::Plane(_)
                                    | SurfaceKind::Cone(_)
                                    | SurfaceKind::Sphere(_)
                                    | SurfaceKind::Torus(_)
                            );
                            let kind_res = if kind_analytic {
                                offset_analytic_surface(k, &kind_only, signed_surf_d, tol)?
                            } else if let SurfaceKind::SurfOfRevolution(rev) = kind_only.kind() {
                                match offset_surf_of_revolution(k, rev, signed_surf_d, tol)? {
                                    RevolvedOffset::Spine => None,
                                    RevolvedOffset::Folds { largest } => {
                                        return Err(failed(OffsetFailure::Folds {
                                            face,
                                            distance: d,
                                            largest,
                                            at: None,
                                        }));
                                    }
                                    RevolvedOffset::Exact {
                                        class: SheetClass::Regular,
                                        ..
                                    } => {
                                        let rev_off = Surface::from(rev.create_offset_surface(
                                            k,
                                            signed_surf_d,
                                            tol,
                                        )?);
                                        Some((rev_off, SheetClass::Regular))
                                    }
                                    RevolvedOffset::Exact { surface, class } => {
                                        Some((*surface, class))
                                    }
                                    RevolvedOffset::NonCircular => Some((
                                        Surface::from(OffsetSurface::new(
                                            k,
                                            signed_surf_d,
                                            kind_only.clone(),
                                            true,
                                            SS_UNKNOWN,
                                        )?),
                                        SheetClass::Regular,
                                    )),
                                }
                            } else {
                                Some((
                                    Surface::from(OffsetSurface::new(
                                        k,
                                        signed_surf_d,
                                        kind_only.clone(),
                                        true,
                                        SS_UNKNOWN,
                                    )?),
                                    SheetClass::Regular,
                                ))
                            };
                            match kind_res {
                                None | Some((_, SheetClass::Spine)) => BlendSheetResult::Spine,
                                Some((base, SheetClass::Inverted)) => {
                                    let extended = extend_analytic_surface_with_tol(
                                        k, &base, reach_dist, tol,
                                    )?;
                                    BlendSheetResult::Ready(
                                        Box::new(base),
                                        Box::new(extended),
                                        SheetClass::Inverted,
                                        0.0,
                                    )
                                }
                                Some((base, SheetClass::Regular)) => {
                                    match exact_offset(
                                        k,
                                        &surface,
                                        round,
                                        Some(base),
                                        signed_surf_d,
                                        tol,
                                    )? {
                                        BlendOffset::Collapsed => BlendSheetResult::Spine,
                                        BlendOffset::Round(s) => {
                                            let base = *s;
                                            let st = base.offset_definition().map_or(
                                                0.0,
                                                solidcore_kernel::surface::offset_definition::OffsetDefinition::bound,
                                            );
                                            let extended = extend_analytic_surface_with_tol(
                                                k, &base, reach_dist, tol,
                                            )
                                            .unwrap_or_else(|_| base.clone());
                                            BlendSheetResult::Ready(
                                                Box::new(base),
                                                Box::new(extended),
                                                SheetClass::Regular,
                                                st,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => BlendSheetResult::FallThrough,
                };

                match blend_result {
                    BlendSheetResult::Spine => {
                        plan.spine_faces.insert((face, side));
                        return Ok(());
                    }
                    BlendSheetResult::Ready(base, extended, class, st) => {
                        (*base, *extended, class, st)
                    }
                    BlendSheetResult::FallThrough => {
                        let is_pure_analytic = matches!(
                            surface.kind(),
                            SurfaceKind::Plane(_)
                                | SurfaceKind::Cone(_)
                                | SurfaceKind::Sphere(_)
                                | SurfaceKind::Torus(_)
                        );

                        if is_pure_analytic {
                            let Some((base, class)) =
                                offset_analytic_surface(k, &surface, signed_surf_d, tol)?
                            else {
                                plan.spine_faces.insert((face, side));
                                return Ok(());
                            };
                            if class == SheetClass::Regular {
                                if let (SurfaceKind::Torus(src_tor), SurfaceKind::Torus(off_tor)) =
                                    (surface.kind(), base.kind())
                                {
                                    if src_tor.major_radius() > src_tor.minor_radius() + tol
                                        && off_tor.minor_radius() >= off_tor.major_radius() - tol
                                    {
                                        return Err(failed(OffsetFailure::Folds {
                                            face,
                                            distance: d,
                                            largest: src_tor.major_radius()
                                                - src_tor.minor_radius(),
                                            at: None,
                                        }));
                                    }
                                }
                            }
                            let ext_reach = if matches!(base.kind(), SurfaceKind::Cone(_)) {
                                reach_dist.max(tol.max(1e-3) * 10.0)
                            } else {
                                reach_dist
                            };
                            let (extended, ext_failed) = kept_if_unmoved(
                                || base.clone(),
                                extend_analytic_surface_with_tol(k, &base, ext_reach, tol),
                                unmoved_twin,
                            )?;
                            if let Some(ext_failed) = ext_failed {
                                plan.unextended.insert((face, side), ext_failed);
                            }
                            (base, extended, class, 0.0)
                        } else {
                            let revolved_exact = match surface.kind() {
                                SurfaceKind::SurfOfRevolution(rev) => {
                                    match offset_surf_of_revolution(k, rev, signed_surf_d, tol)? {
                                        RevolvedOffset::Spine => {
                                            plan.spine_faces.insert((face, side));
                                            return Ok(());
                                        }
                                        RevolvedOffset::Folds { largest } => {
                                            return Err(failed(OffsetFailure::Folds {
                                                face,
                                                distance: d,
                                                largest,
                                                at: None,
                                            }));
                                        }
                                        RevolvedOffset::Exact { surface, class } => {
                                            let base = *surface;
                                            let ext_reach =
                                                if matches!(base.kind(), SurfaceKind::Cone(_)) {
                                                    reach_dist.max(tol.max(1e-3) * 10.0)
                                                } else {
                                                    reach_dist
                                                };
                                            let extended = extend_analytic_surface_with_tol(
                                                k, &base, ext_reach, tol,
                                            )?;
                                            Some((base, extended, class, 0.0))
                                        }
                                        RevolvedOffset::NonCircular => None,
                                    }
                                }
                                _ => None,
                            };
                            if let Some(exact) = revolved_exact {
                                exact
                            } else if let Some((analytic, normal_flipped)) =
                                try_promote_analytic(k, &surface, tol)?
                            {
                                let an_d = if normal_flipped {
                                    -signed_surf_d
                                } else {
                                    signed_surf_d
                                };
                                let Some((base, class)) =
                                    offset_analytic_surface(k, &analytic, an_d, tol)?
                                else {
                                    plan.spine_faces.insert((face, side));
                                    return Ok(());
                                };
                                if class == SheetClass::Regular {
                                    if let (
                                        SurfaceKind::Torus(src_tor),
                                        SurfaceKind::Torus(off_tor),
                                    ) = (analytic.kind(), base.kind())
                                    {
                                        if src_tor.major_radius() > src_tor.minor_radius() + tol
                                            && off_tor.minor_radius()
                                                >= off_tor.major_radius() - tol
                                        {
                                            return Err(failed(OffsetFailure::Folds {
                                                face,
                                                distance: d,
                                                largest: src_tor.major_radius()
                                                    - src_tor.minor_radius(),
                                                at: None,
                                            }));
                                        }
                                    }
                                }
                                let ext_reach = if matches!(base.kind(), SurfaceKind::Cone(_)) {
                                    reach_dist.max(tol.max(1e-3) * 10.0)
                                } else {
                                    reach_dist
                                };
                                let extended =
                                    extend_analytic_surface_with_tol(k, &base, ext_reach, tol)?;
                                promoted_normal_flipped = normal_flipped;
                                (base, extended, class, 0.0)
                            } else {
                                let (def_base, total_d) =
                                    resolve_general_base(&surface, signed_surf_d)?;
                                let (base, base_bound) = certify_general_offset(
                                    k, brep, face, &def_base, total_d, tol, true,
                                )?;
                                // Extend the base surface BEFORE certifying so `extended_surface` preserves a
                                // proved `OffsetDefinition` rather than stripping its certificate.
                                // When `raw_reach <= tol` (e.g. a tangent-only fillet whose neighbours
                                // require zero sharp-mitre extrapolation), skip unnecessary extension.
                                let (extended, final_tol) = if unmoved_twin && reach_dist > 0.0 {
                                    let extended =
                                        match reach::extended_by_margin(k, &def_base, reach_dist) {
                                            Ok(ext_base) => certify_general_offset(
                                                k, brep, face, &ext_base, total_d, tol, false,
                                            )
                                            .map(|(ext_off, ext_bound)| {
                                                (ext_off, base_bound.max(ext_bound))
                                            }),
                                            Err(SolidError::ExtendRefused { .. }) => {
                                                Ok((base.clone(), base_bound))
                                            }
                                            Err(e) => Err(e),
                                        };
                                    let (extended, ext_failed) = kept_if_unmoved(
                                        || (base.clone(), base_bound),
                                        extended,
                                        unmoved_twin,
                                    )?;
                                    if let Some(ext_failed) = ext_failed {
                                        plan.unextended.insert((face, side), ext_failed);
                                    }
                                    extended
                                } else if raw_reach > tol {
                                    let mut built: Option<(Surface, f64)> = None;
                                    for margin in [reach_dist, raw_reach] {
                                        k.check_cancelled(OP)?;
                                        match reach::extended_by_margin(k, &def_base, margin) {
                                            Ok(ext_base) => {
                                                match certify_general_offset(
                                                    k, brep, face, &ext_base, total_d, tol, false,
                                                ) {
                                                    Ok((ext_off, ext_bound)) => {
                                                        built = Some((
                                                            ext_off,
                                                            base_bound.max(ext_bound),
                                                        ));
                                                        break;
                                                    }
                                                    Err(e) if e.is_cancelled() => return Err(e),
                                                    Err(_) => {}
                                                }
                                            }
                                            Err(SolidError::ExtendRefused { .. }) => {}
                                            Err(e) => return Err(e),
                                        }
                                    }
                                    if let Some(pair) = built {
                                        pair
                                    } else {
                                        let mut fallback: Option<(Surface, f64)> = None;
                                        for margin in [reach_dist, raw_reach] {
                                            k.check_cancelled(OP)?;
                                            match reach::extended_by_margin(k, &base, margin) {
                                                Ok(ext_off) => {
                                                    fallback = Some((ext_off, base_bound));
                                                    break;
                                                }
                                                Err(SolidError::ExtendRefused { .. }) => {}
                                                Err(ext_err) => return Err(ext_err),
                                            }
                                        }
                                        fallback.unwrap_or_else(|| (base.clone(), base_bound))
                                    }
                                } else {
                                    (base.clone(), base_bound)
                                };
                                (base, extended, SheetClass::Regular, final_tol)
                            }
                        }
                    }
                }
            };

            let flip_for_side = side == SheetSide::Reversed;
            let flip_for_class = class == SheetClass::Inverted;
            let outward_reversed =
                source_fu_opposite ^ flip_for_side ^ flip_for_class ^ promoted_normal_flipped;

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
            Ok(())
        })();
        if let Err(err) = entry_res {
            if let Some(crate::error::Reason::Offset(OffsetFailure::Folds { largest, .. })) =
                err.failure().map(|f| &f.reason)
            {
                let largest = *largest;
                if best_fold.as_ref().is_none_or(|(_, best)| largest < *best) {
                    best_fold = Some((err, largest));
                }
                continue;
            }
            return Err(err);
        }
    }
    if let Some((err, _)) = best_fold {
        return Err(err);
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
    let sols = sheet.source_surface.global_point_solve::<NoObject>(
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

/// Computes the shifted apex on `sheet.base_surface` when `orig_point` sits on the axis
/// of a pointed non-cylindrical `Cone` whose apex moves strictly inward along its body.
pub(super) fn inward_pointed_cone_apex(
    sheet: &PreparedSheet,
    orig_point: Point3,
    tol: f64,
) -> Option<Point3> {
    if sheet.class != SheetClass::Regular || sheet.displacement.abs() <= tol {
        return None;
    }
    let SurfaceKind::Cone(off_cone) = sheet.base_surface.kind() else {
        return None;
    };
    let tan_a = off_cone.tan_semi_angle();
    if tan_a.abs() <= EFF_ZERO {
        return None;
    }
    let origin = off_cone.rev.position.origin();
    let Ok(z_axis) = off_cone.rev.position.z_axis().unitize() else {
        return None;
    };
    let rel = orig_point - origin;
    let z_orig = rel.dot(z_axis);
    let rad = rel - z_axis * z_orig;
    if rad.length() > tol * 10.0 {
        return None;
    }
    // At the original apex `z_orig`, an inward-offset pointed cone has negative
    // signed radius (`< -tol`), whereas an outward-offset cone (`ApexCap`, e.g. WR-531)
    // has positive radius (`> +tol`) and must not use this shifted-apex path.
    if off_cone.radius(z_orig) >= -tol {
        return None;
    }
    let z_apex = off_cone.bot_height() - off_cone.bot_radius() / tan_a;
    if !z_apex.is_finite() {
        return None;
    }
    let apex_pt = origin + z_axis * z_apex;
    if apex_pt.distance(orig_point) > tol {
        Some(apex_pt)
    } else {
        None
    }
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
