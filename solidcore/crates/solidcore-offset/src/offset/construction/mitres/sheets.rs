//! Stage S1 face-sheet assembly for the Stage S2 mitre construction.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.1 and §6 step 1).
//!
//! | Rust                   | Upstream                                                       |
//! |------------------------|----------------------------------------------------------------|
//! | [`SheetPlan`]          | none (S1 outputs feeding S2: exact analytics + certified nets) |
//! | [`build_offset_sheets`] | none (replaces `FaceuseOffset` + `ReplaceImplicitOffsets`)    |
//!
//! Deviations: not upstream. Analytic faces use exact closed forms and three-way
//! [`SheetClass`] classification (`Regular`, `Inverted` swallowtail with reversed
//! orientation, `Spine` dropped for across-spine mitring). General B-spline faces are
//! proved regular and certified against `S + d n` before S2 runs, refusing folds with
//! [`OffsetFailure::Folds`] naming the largest wall (D5). Extension reaches come from
//! [`reach::extension_reach`] and [`reach::extended_by_margin`].

use std::collections::{BTreeMap, BTreeSet};

use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::det;
use solidcore_kernel::math::PI;
use solidcore_kernel::nurbs::b_spline_surface::p1::BSplineSurface;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::offset::construction::sheets::{
    certify_regular, classify_radius, least_wall, Regularity, SheetClass,
};
use solidcore_kernel::surface::cone::p1::Cone;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::sphere::Sphere;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::torus::Torus;
use solidcore_kernel::topology::brep::p1 as bp1;
use solidcore_kernel::topology::brep::p3::with_nurb;
use solidcore_kernel::topology::{face, Brep, FaceId, FaceuseId};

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
pub(crate) struct PreparedSheet {
    /// Dense id in `SheetPlan::sheets`.
    pub id: SheetId,
    /// Original input face this sheet offsets.
    pub source_face: FaceId,
    /// Primary faceuse of `source_face` on the input B-rep.
    pub source_faceuse: FaceuseId,
    /// Side copy (`Forward` for standard shell/offset and thicken top, `Reversed` for thicken bottom).
    pub side: SheetSide,
    /// Signed displacement along the face's outward normal.
    pub displacement: f64,
    /// Regularity classification of the offset surface.
    pub class: SheetClass,
    /// Unextended offset surface (exact analytic or certified B-spline).
    pub base_surface: Surface,
    /// Extended offset surface used for sharp-edge SSI mitring.
    pub extended_surface: Surface,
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
pub(crate) struct SheetPlan {
    /// Surviving offset sheets (`Regular` and `Inverted`), indexed by [`SheetId`].
    pub sheets: Vec<PreparedSheet>,
    /// Lookup from `(source_face, side)` to [`SheetId`].
    pub by_face: BTreeMap<(FaceId, SheetSide), SheetId>,
    /// Faces whose offset collapsed to a 1D/0D spine (`|r + d| < tol`, no sheet emitted).
    pub spine_faces: BTreeSet<FaceId>,
    /// Signed displacement requested per `(source_face, side)`.
    pub displacements: BTreeMap<(FaceId, SheetSide), f64>,
    /// True when the spec is a two-sided thicken of a sheet body.
    pub is_thicken: bool,
}

type DisplacementEntry = (FaceId, SheetSide, f64);

/// Computes the signed displacement for a face under `spec`.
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
fn offset_analytic_surface(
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

fn cone_offset_sign(cone: &Cone) -> f64 {
    (if cone.rev.swap_uv() { -1.0 } else { 1.0 }) * (if cone.inside_out() { -1.0 } else { 1.0 })
}

/// Axial `[z_min, z_max]` extent of `cone`'s current NURB/domain projected onto its axis
/// measured from `cone.rev.position.origin()`.
fn cone_axial_span(k: &Kernel, cone: &Cone) -> Result<(f64, f64)> {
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
    if !z_min.is_finite() || !z_max.is_finite() || z_max <= z_min {
        let h = cone.height(k)?;
        return Ok((0.0, h.abs().max(1.0)));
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
    let r_bot = cone.bot_radius() + dr;
    let r_top = cone.top_radius() + dr;

    // Cylinder (equal radii) or frustum whose both ends collapse or invert together.
    if cone.is_cylinder() {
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
                let (z_min, z_max) = cone_axial_span(k, cone)?;
                let mut pos = cone.rev.position;
                let origin = pos.origin();
                let z_axis = pos.z_axis();
                let margin = (z_max - z_min).max(1.0) * 0.25 + signed_surf_d.abs() * 2.0;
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

    // Non-cylindrical cone: both ends <= 0 means collapsed/inverted; one end > tol truncates at apex.
    let c_bot = classify_radius(r_bot, tol);
    let c_top = classify_radius(r_top, tol);
    if c_bot == SheetClass::Spine && c_top == SheetClass::Spine {
        return Ok(None);
    }
    if r_bot >= tol || r_top >= tol {
        let Some(off) = cone.create_offset_surface(k, signed_surf_d, tol)? else {
            return Ok(None);
        };
        return Ok(Some((Surface::from(off), SheetClass::Regular)));
    }
    // Both ends strictly negative: full 360-degree inverted cone (exact swallowtail).
    let target_bot = r_bot.abs();
    let target_top = r_top.abs();
    let (z_min, z_max) = cone_axial_span(k, cone)?;
    let mut pos = cone.rev.position;
    let origin = pos.origin();
    let z_axis = pos.z_axis();
    pos.set_origin(origin + z_axis * (z_min + off_z_dist));
    let height = (z_max - z_min).max(cone.height(k)?).max(tol * 100.0);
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
            let target_r = r_after.abs();
            let delta_d = sign * (target_r - sphere.radius());
            let Some(off) = sphere.create_offset_surface(k, delta_d, tol)? else {
                return Ok(None);
            };
            Ok(Some((Surface::from(off), SheetClass::Inverted)))
        }
    }
}

fn torus_offset_sign(torus: &Torus) -> f64 {
    (if torus.base().swap_uv() { -1.0 } else { 1.0 })
        * (if torus.inside_out() { -1.0 } else { 1.0 })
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
            let delta_d = sign * (target_r - torus.minor_radius());
            let Some(off) = torus.create_offset_surface(k, delta_d, tol)? else {
                return Ok(None);
            };
            Ok(Some((Surface::from(off), SheetClass::Inverted)))
        }
    }
}

/// Builds the certified offset surface of a non-analytic (B-spline / revolution / sweep) face,
/// refusing folds with [`OffsetFailure::Folds`] naming the largest wall (D5).
fn offset_general_surface(
    k: &Kernel,
    face: FaceId,
    surface: &Surface,
    signed_surf_d: f64,
    tol: f64,
) -> Result<Option<(Surface, SheetClass)>> {
    if signed_surf_d == 0.0 {
        return Ok(Some((surface.clone(), SheetClass::Regular)));
    }
    // Check analytic recognition first (a B-spline storing an exact plane/cylinder/etc.).
    let analytic = surface.copy_and_add_analytics(k)?;
    if let Some(res) = offset_analytic_surface(k, &analytic, signed_surf_d, tol)? {
        return Ok(Some(res));
    }

    // Try procedural/exact surface offset; if it yields an analytic or non-implicit offset, keep it.
    match surface.create_offset_surface(k, signed_surf_d, tol)? {
        None => return Ok(None),
        Some(off) if !matches!(off.kind(), SurfaceKind::OffsetSurface(_)) => {
            return Ok(Some((off, SheetClass::Regular)));
        }
        Some(_) => {}
    }

    // Free-form B-spline surface: prove regularity first (D5), then certify the offset net (S1).
    let Some(nurb_srf) = with_nurb(k, surface)? else {
        return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
            surface_type: surface.type_code(),
        }));
    };
    let Some(nurb) = nurb_srf.gw_nurb() else {
        return Err(failed(OffsetFailure::OffsetBaseKindUnsupported {
            surface_type: surface.type_code(),
        }));
    };

    match certify_regular(k, nurb, signed_surf_d, None)? {
        Regularity::Regular => {}
        Regularity::Folds { largest, at } => {
            return Err(Failure::new(
                OP,
                OffsetFailure::Folds {
                    face,
                    distance: signed_surf_d,
                    largest,
                    at,
                },
            )
            .with_status(SM_ERR)
            .into_error());
        }
        Regularity::NotCertified => {
            let largest = least_wall(nurb, signed_surf_d, None)?;
            if let Some(largest) = largest {
                if largest <= signed_surf_d.abs() + tol {
                    return Err(Failure::new(
                        OP,
                        OffsetFailure::Folds {
                            face,
                            distance: signed_surf_d,
                            largest,
                            at: None,
                        },
                    )
                    .with_status(SM_ERR)
                    .into_error());
                }
            }
            return Err(Failure::new(
                OP,
                OffsetFailure::NotCertified {
                    face,
                    distance: signed_surf_d,
                },
            )
            .with_status(SM_ERR)
            .into_error());
        }
    }

    let base_bspline = Surface::from(BSplineSurface::from_nurb(nurb.clone(), false));
    let implicit = OffsetSurface::new(k, signed_surf_d, base_bspline, true, SS_UNKNOWN)?;
    let (certified, _bound) = certified_offset_surface(k, &implicit, tol)?;
    Ok(Some((certified, SheetClass::Regular)))
}

/// Builds the complete S1 [`SheetPlan`] for `brep` under `spec`.
pub(crate) fn build_offset_sheets(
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

    // Unmoved face list for reach::extension_reach (faces with displacement == 0.0).
    let mut unmoved: Vec<FaceId> = Vec::new();
    for &(f, side, d) in &entries {
        if side == SheetSide::Forward && d == 0.0 {
            unmoved.push(f);
        }
    }

    let mut plan = SheetPlan {
        sheets: Vec::new(),
        by_face: BTreeMap::new(),
        spine_faces: BTreeSet::new(),
        displacements: BTreeMap::new(),
        is_thicken,
    };

    for (face, side, d) in entries {
        k.check_cancelled(OP)?;
        plan.displacements.insert((face, side), d);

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

        let built = if let Some(pair) = offset_analytic_surface(k, &surface, signed_surf_d, tol)? {
            Some(pair)
        } else {
            // Distinguish analytic Spine (returned None above) from non-analytic kinds.
            let is_pure_analytic = matches!(
                surface.kind(),
                SurfaceKind::Plane(_)
                    | SurfaceKind::Cone(_)
                    | SurfaceKind::Sphere(_)
                    | SurfaceKind::Torus(_)
            );
            if is_pure_analytic {
                None
            } else {
                offset_general_surface(k, face, &surface, signed_surf_d, tol)?
            }
        };

        let Some((base_surface, class)) = built else {
            plan.spine_faces.insert(face);
            continue;
        };

        // Derived reach past the face for sharp-edge mitres (§5.2 of offset-and-shell.md).
        let reach_dist = if d == 0.0 {
            // Even an unmoved (open) face may need a small reach if a neighbour moves past it.
            let max_d = plan
                .displacements
                .values()
                .map(|v| v.abs())
                .fold(0.0_f64, f64::max);
            if max_d > 0.0 {
                max_d * 2.0
            } else {
                0.0
            }
        } else {
            let r = reach::extension_reach(k, brep, fu, d, &unmoved, options.tangency_tol_rad)?;
            r.unwrap_or(0.0) + d.abs()
        };

        let extended_surface = if reach_dist > 0.0 {
            match reach::extended_by_margin(k, &base_surface, reach_dist) {
                Ok(ext) => ext,
                Err(SolidError::ExtendRefused { .. }) => base_surface.clone(),
                Err(e) => return Err(e),
            }
        } else {
            base_surface.clone()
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

/// Evaluates the input face's outward unit normal at a point `orig_point` on the original
/// surface (the exact direction along which `displacement` moves `S` to `O = S + d n`,
/// unflipped by `SheetSide::Reversed` or `SheetClass::Inverted`).
pub(crate) fn sheet_displacement_normal_at(
    k: &Kernel,
    sheet: &PreparedSheet,
    orig_point: solidcore_kernel::geom::vector3d::Point3,
    tol: f64,
) -> Result<solidcore_kernel::math::Vec3> {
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
            tol.max(1e-7),
            None,
            SolutionRequested::Single,
        )?;
    let uv = match sols.as_slice().first() {
        Some(s) => Point2::new(s.start.param(0)?, s.start.param(1)?),
        None => dom.mid(),
    };
    let n = sheet.source_surface.evaluate_normal(
        k,
        uv,
        solidcore_kernel::nurbs::knots::Side::Right,
        solidcore_kernel::nurbs::knots::Side::Right,
    )?;
    let n = n.unitize()?;
    Ok(if sheet.source_fu_opposite { -n } else { n })
}

/// Evaluates the signed plane equation `(point_on_plane, face_outward_unit_normal)` when
/// `sheet` is planar (`None` for curved sheets). Note: the normal is the input face's
/// outward normal (not flipped for `SheetSide::Reversed`), matching the sign of `displacement`.
pub(crate) fn sheet_plane(
    sheet: &PreparedSheet,
) -> Option<(
    solidcore_kernel::geom::vector3d::Point3,
    solidcore_kernel::math::Vec3,
)> {
    if let SurfaceKind::Plane(plane) = sheet.base_surface.kind() {
        let (origin, n, _) = plane.is_planar();
        let n = n.unitize().ok()?;
        let n = if sheet.source_fu_opposite { -n } else { n };
        return Some((origin, n));
    }
    None
}
