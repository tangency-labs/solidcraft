//! A procedural blend to its record and back (#2388): [`to_record`] writes the definition
//! and the net as plain data, [`from_record`] makes the blend from it exactly, and
//! [`rebuild`] also re-certifies the net against the definition
//! ([`ProceduralBlend::recertify`]), refusing a net that is off it. This is the record ↔
//! kernel conversion `docs/layers.md` gives `solidcore-ops`: it copies numbers and computes
//! nothing, and moves there when that crate exists.
//!
//! Not upstream. The fork carries a definition through its database only
//! (`SmProceduralBlend::WriteToDB`, [`ProceduralBlend::read_from_db`]).
//!
//! Deviations: none (no upstream counterpart). Recursion: nested supports are walked at
//! most [`BLEND_MAX_DEPTH`] deep, with an explicit depth refused past it.

use super::bead::BeadFace;
use super::chamfer::{ChamferDefinition, ChamferSize, StationSize};
use super::corner::{CornerDefinition, SetbackFill};
use super::exact::{ExactClass, ExactRound};
use super::record::{
    BeadEndRecord, EndOrderRecord, FootBlendRecord, FootRampRecord, MotionRecord,
    SectionBlendRecord, SectionFrameRecord,
};
use super::record::{
    BezierCurveRecord, BlendDefinitionRecord, ChamferKindRecord, ChamferRecord, ChamferSizeRecord,
    ClassInputsRecord, CornerRecord, DraftRecord, EndCornerRecord, ExactClassRecord,
    ExactNetKindRecord, ExactNetRecord, ExactRoundDefinition, ExactRoundRecord, FaceDefinition,
    LeaderMapRecord, MixedCornerRecord, MixedSideRecord, NurbsCurveRecord, NurbsSurfaceRecord,
    OffsetDefinitionRecord, ParameterMapRecord, PlaneRecord, PlaneSupportRecord,
    ProceduralBlendRecord, QuadricKindRecord, QuadricRecord, RadiusRecord, RevolutionRecord,
    SetbackCornerRecord, SetbackRoundRecord, SupportKindRecord, SupportRecord, SweptCornerRecord,
    TightCornerRecord,
};
use super::{BlendDefinitionInput, BlendRef, ProceduralBlend, BLEND_MAX_DEPTH};
use crate::blend::blend_corner::mixed::algebra::{Crv, Side};
use crate::blend::blend_setback::{Face, FaceKind, Round};
use crate::blend::fillet_exact::class::{classify_supports, BlendSpine, ClassInputs};
use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::surface::SurfaceFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certificates::{self, Proof};
use crate::geom::content::{Content, ContentId};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::knots::MAX_DEGREE;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Surface as NurbSurface;
use crate::surface::ball_patch::BallPatch;
use crate::surface::implicit::{AnalyticSupport, LeaderMap, SupportKind};
use crate::surface::offset_definition::OffsetDefinition;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::FaceId;

const OP_TO: &str = "surface::procedural_blend::convert::to_record";
const OP_SUPPORT: &str = "surface::procedural_blend::convert::surface_of_support";
const OP_FROM: &str = "surface::procedural_blend::convert::from_record";
const OP_FACE: &str = "surface::procedural_blend::convert::rebuild_for_face";

/// The record of a procedural blend: its definition (supports by value, nested blends as
/// their own records) and its net, every number as the kernel stores it.
///
/// # Errors
///
/// `Unsupported` for a support that is not a NURBS surface (an offset, a curve-bounded or a
/// STEP surface: the definition's stations evaluate those by their own evaluators, which a
/// record does not carry); `SM_ERR` for a curve or surface without NURB data; those of
/// making an analytic support's NURBS form.
pub fn to_record(k: &Kernel, pb: &ProceduralBlend) -> Result<ProceduralBlendRecord> {
    to_record_at(k, pb, 1)
}

fn to_record_at(k: &Kernel, pb: &ProceduralBlend, depth: u32) -> Result<ProceduralBlendRecord> {
    if depth > BLEND_MAX_DEPTH {
        return Err(SolidError::invalid_input(
            OP_TO,
            "blends nest at most 3 definitions deep",
        ));
    }
    let d = pb.definition();
    let [s0, s1] = pb.supports();
    let supports = [support_record(k, s0, depth)?, support_record(k, s1, depth)?];
    if let Some(StationSize::Angle(_)) = d.chamfer.and_then(ChamferDefinition::station_size) {
        return Err(SolidError::Unsupported {
            operation: OP_TO,
            reason: "a chamfer of a distance and an angle held at every station has no record",
        });
    }
    let radius = match &d.law {
        Some(law) => RadiusRecord::Law(curve_record(law)?),
        None if d
            .chamfer
            .and_then(ChamferDefinition::station_setbacks)
            .is_some() =>
        {
            RadiusRecord::EqualSetback
        }
        None => RadiusRecord::Constant {
            offsets: d.stored_offsets()?,
        },
    };
    let [seed0, seed1] = &d.seeds;
    Ok(ProceduralBlendRecord {
        definition: BlendDefinitionRecord {
            supports,
            sides: d.sides,
            radius,
            order: d.order,
            thumbweight: d.thumbweight,
            leader: curve_record(&d.leader)?,
            seeds: [curve_record(seed0)?, curve_record(seed1)?],
            bound: d.bound,
            map: ParameterMapRecord {
                a: d.map_a,
                b: d.map_b,
                swapped: d.swapped,
            },
            chamfer: d.chamfer.map(chamfer_record),
        },
        net: surface_record(pb.net())?,
    })
}

/// A support's record: a nested blend's own record, or the NURBS form its stations are
/// solved on ([`as_b_spline`]: an analytic support is evaluated as its net), labelled with
/// its analytic kind where reading the record derives that surface back from the form
/// written ([`AnalyticSupport::derive`], then [`AnalyticSupport::build`], as
/// [`exact_from_record`], [`from_record`] and [`corner_from_record`] do), or where the
/// cone or cylinder the surface is places onto that form ([`proved_revolution`]). A circle
/// is its chord and its middle weight, so a span of a few degrees proves by evaluation. A
/// shorter arc fixes its centre only to about the radius over the square of the sweep. The
/// cone or cylinder, when [`proved_revolution`] places it, is written beside the form
/// ([`RevolutionRecord`]). A form that is neither that cone nor proved from its rows goes
/// unlabelled, as a face whose form does not prove its label does
/// (`face_surface::record_face`, owner 22254), and the record reads back.
fn support_record(k: &Kernel, s: &Surface, depth: u32) -> Result<SupportRecord> {
    nurbs_record(k, s, depth, true)
}

/// A corner's net or a draft's source or net: its record with its analytic label as it is,
/// proved or not, since the record requires the label (a swept turn's net is a torus, a
/// drafted plane a plane and a drafted cone a cone: [`CornerRecord::validate`],
/// [`DraftRecord::validate`]).
fn face_record(k: &Kernel, s: &Surface) -> Result<SupportRecord> {
    nurbs_record(k, s, 1, false)
}

/// [`support_record`] (`proved`: a label only where reading derives it back) or
/// [`face_record`].
fn nurbs_record(k: &Kernel, s: &Surface, depth: u32, proved: bool) -> Result<SupportRecord> {
    if let SurfaceKind::ProceduralBlend(inner) = s.kind() {
        return Ok(SupportRecord::Blend(Box::new(to_record_at(
            k,
            inner,
            depth + 1,
        )?)));
    }
    let Some(b) = as_b_spline(k, s)? else {
        return Err(SolidError::Unsupported {
            operation: OP_TO,
            reason: "a support that is not a NURBS surface has no record",
        });
    };
    let form = surface_record(&b)?;
    // the reader's own steps on the form as it reads it
    let stored_form = surface_of(&form)?;
    let revolution = match (revolution_record(s), AnalyticSupport::of(s)) {
        (Some(rev), Some(AnalyticSupport::Cylinder { .. })) => {
            proved_revolution(k, &stored_form, SupportKindRecord::Cylinder, &rev)?.map(|_| rev)
        }
        (Some(rev), Some(AnalyticSupport::Cone { .. })) => {
            proved_revolution(k, &stored_form, SupportKindRecord::Cone, &rev)?.map(|_| rev)
        }
        _ => None,
    };
    let plane = match plane_record(s) {
        Some(pl) if !plane_derives_identically(k, &stored_form, &pl)? => {
            proved_plane(k, &stored_form, SupportKindRecord::Plane, &pl)?.map(|_| pl)
        }
        _ => None,
    };
    let reads_back = |kind: SupportKind| -> Result<bool> {
        match labelled(k, kind, stored_form.copy()) {
            Ok(_) => Ok(true),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => Err(e),
            Err(_) => Ok(false),
        }
    };
    // The label stands when the stored cone or plane places on the form, or when the form proves it.
    let label = match AnalyticSupport::of(s).map(|a| a.kind()) {
        Some(kind) if !proved || revolution.is_some() || plane.is_some() || reads_back(kind)? => {
            Some(kind)
        }
        _ => None,
    };
    let kind = match label {
        None => SupportKindRecord::Free,
        Some(SupportKind::Plane) => SupportKindRecord::Plane,
        Some(SupportKind::Cylinder) => SupportKindRecord::Cylinder,
        Some(SupportKind::Cone) => SupportKindRecord::Cone,
        Some(SupportKind::Sphere) => SupportKindRecord::Sphere,
        Some(SupportKind::Torus) => SupportKindRecord::Torus,
    };
    Ok(SupportRecord::Nurbs {
        kind,
        form,
        revolution,
        plane,
    })
}

/// Whether deriving a plane from `form` already reproduces `plane` bit-for-bit, so storing
/// `plane` beside `form` would be redundant.
fn plane_derives_identically(
    k: &Kernel,
    form: &BSplineSurface,
    plane: &PlaneSupportRecord,
) -> Result<bool> {
    match AnalyticSupport::derive(k, SupportKind::Plane, form) {
        Ok(AnalyticSupport::Plane {
            placement,
            uv_scale,
            ..
        }) => {
            let o = placement.origin();
            let x = placement.x_axis();
            let y = placement.y_axis();
            Ok([o.x, o.y, o.z] == plane.origin
                && [x.x, x.y, x.z] == plane.x_axis
                && [y.x, y.y, y.z] == plane.y_axis
                && [uv_scale.x, uv_scale.y] == plane.uv_scale)
        }
        Ok(_) | Err(SolidError::InvalidInput { .. }) => Ok(false),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The plane `s` is, as stored. `None` for any other surface.
fn plane_record(s: &Surface) -> Option<PlaneSupportRecord> {
    let AnalyticSupport::Plane {
        placement,
        uv_scale,
        ..
    } = AnalyticSupport::of(s)?
    else {
        return None;
    };
    let o = placement.origin();
    let x = placement.x_axis();
    let y = placement.y_axis();
    Some(PlaneSupportRecord {
        origin: [o.x, o.y, o.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
        uv_scale: [uv_scale.x, uv_scale.y],
    })
}

/// `form` as the plane `plane` names, when the form lies on it and reproduces its affine
/// parametrisation. `None` when the numbers are not a valid plane placement or disagree with
/// the form.
fn proved_plane(
    k: &Kernel,
    form: &BSplineSurface,
    kind: SupportKindRecord,
    plane: &PlaneSupportRecord,
) -> Result<Option<Surface>> {
    if kind != SupportKindRecord::Plane {
        return Ok(None);
    }
    let xyz = |p: [f64; 3]| Point3::new(p[0], p[1], p[2]);
    let origin = xyz(plane.origin);
    let x_axis = xyz(plane.x_axis);
    let y_axis = xyz(plane.y_axis);
    let finite = [origin, x_axis, y_axis]
        .iter()
        .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        && plane.uv_scale[0].is_finite()
        && plane.uv_scale[1].is_finite()
        && plane.uv_scale[0] != 0.0
        && plane.uv_scale[1] != 0.0;
    if !finite {
        return Ok(None);
    }
    let support = AnalyticSupport::Plane {
        placement: Axis2Placement::from_stored(origin, x_axis, y_axis),
        uv_scale: crate::math::Vec2::new(plane.uv_scale[0], plane.uv_scale[1]),
        domain: form.natural_uv_domain(),
    };
    match support.place_on(k, form) {
        Ok(surface) => Ok(Some(surface)),
        Err(e) if e.is_cancelled() || e.is_not_certified() => Err(e),
        Err(SolidError::InvalidInput { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The cone or cylinder `s` is, as stored. `None` for any other surface.
fn revolution_record(s: &Surface) -> Option<RevolutionRecord> {
    let (placement, radius, semi_angle_deg) = match AnalyticSupport::of(s)? {
        AnalyticSupport::Cylinder { placement, radius } => (placement, radius, 0.0),
        AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        } => (placement, base_radius, semi_angle_deg),
        _ => return None,
    };
    let o = placement.origin();
    let x = placement.x_axis();
    let y = placement.y_axis();
    Some(RevolutionRecord {
        origin: [o.x, o.y, o.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
        radius,
        semi_angle_deg,
    })
}

/// `form` as the cone or cylinder `revolution` names, when the form lies on it and those
/// numbers place a cone on the form. `None` when the numbers are not a placement or the
/// form does not lie on that cone. The caller then derives the label from the form.
fn proved_revolution(
    k: &Kernel,
    form: &BSplineSurface,
    kind: SupportKindRecord,
    revolution: &RevolutionRecord,
) -> Result<Option<Surface>> {
    let xyz = |p: [f64; 3]| Point3::new(p[0], p[1], p[2]);
    let origin = xyz(revolution.origin);
    let x_axis = xyz(revolution.x_axis);
    let y_axis = xyz(revolution.y_axis);
    let finite = [origin, x_axis, y_axis]
        .iter()
        .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        && revolution.radius.is_finite()
        && revolution.semi_angle_deg.is_finite();
    if !finite {
        return Ok(None);
    }
    let placement = Axis2Placement::from_stored(origin, x_axis, y_axis);
    let cylinder = revolution.semi_angle_deg == 0.0;
    let support = match (kind, cylinder) {
        (SupportKindRecord::Cylinder, true) => AnalyticSupport::Cylinder {
            placement,
            radius: revolution.radius,
        },
        (SupportKindRecord::Cone, false) => AnalyticSupport::Cone {
            placement,
            base_radius: revolution.radius,
            semi_angle_deg: revolution.semi_angle_deg,
        },
        _ => return Ok(None),
    };
    // The stored axis, radius and angle, once the form lies on them.
    match support.place_on(k, form) {
        Ok(surface) => Ok(Some(surface)),
        Err(e) if e.is_cancelled() || e.is_not_certified() => Err(e),
        Err(SolidError::InvalidInput { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// A NURBS support read back. A stored cone, cylinder or plane places on the form, or the
/// read is refused. A support with neither is the surface derived from its label.
fn surface_of_support(
    k: &Kernel,
    kind: SupportKindRecord,
    form: BSplineSurface,
    revolution: Option<&RevolutionRecord>,
    plane: Option<&PlaneSupportRecord>,
) -> Result<Surface> {
    if let Some(revolution) = revolution {
        return proved_revolution(k, &form, kind, revolution)?.ok_or_else(|| {
            SolidError::invalid_input(
                OP_SUPPORT,
                "a support's cone does not place on its NURBS form",
            )
        });
    }
    if let Some(plane) = plane {
        return proved_plane(k, &form, kind, plane)?.ok_or_else(|| {
            SolidError::invalid_input(
                OP_SUPPORT,
                "a support's plane does not place on its NURBS form",
            )
        });
    }
    match kind_of(kind) {
        None => Ok(Surface::from(form)),
        Some(kind) => labelled(k, kind, form),
    }
}

/// A labelled form's analytic surface, as every reader of a record makes it and
/// [`support_record`] proves it before it writes the label: derived from the form
/// ([`AnalyticSupport::derive`]) and proved its parametrisation ([`AnalyticSupport::build`]).
fn labelled(k: &Kernel, kind: SupportKind, form: BSplineSurface) -> Result<Surface> {
    AnalyticSupport::derive(k, kind, &form).and_then(|a| a.build(k, form))
}

/// The kernel's kind a record's label names.
const fn kind_of(k: SupportKindRecord) -> Option<SupportKind> {
    match k {
        SupportKindRecord::Free => None,
        SupportKindRecord::Plane => Some(SupportKind::Plane),
        SupportKindRecord::Cylinder => Some(SupportKind::Cylinder),
        SupportKindRecord::Cone => Some(SupportKind::Cone),
        SupportKindRecord::Sphere => Some(SupportKind::Sphere),
        SupportKindRecord::Torus => Some(SupportKind::Torus),
    }
}

fn to_u32(x: usize) -> Result<u32> {
    u32::try_from(x).map_err(|_| SolidError::invalid_input(OP_TO, "a count past u32"))
}

/// A NURBS curve's stored numbers.
pub(crate) fn curve_record(c: &BSplineCurve) -> Result<NurbsCurveRecord> {
    let nurb = c
        .nurb
        .as_ref()
        .ok_or_else(|| SolidError::surface(OP_TO, SurfaceFailure::CurveWithoutNurb))?;
    let rational = nurb.is_rational();
    let points_3d = nurb.is_3d();
    let cpts = nurb.cpts();
    Ok(NurbsCurveRecord {
        dim: u32::try_from(c.dim)
            .map_err(|_| SolidError::surface(OP_TO, SurfaceFailure::CurveDimensionTooLarge))?,
        points_3d,
        degree: to_u32(nurb.degree())?,
        knots: nurb.knots().to_vec(),
        points: cpts
            .iter()
            .map(|p| [p.x, p.y, if points_3d { p.z } else { 0.0 }])
            .collect(),
        weights: rational.then(|| cpts.iter().map(|p| p.w).collect()),
    })
}

/// A NURBS surface's stored numbers.
pub(crate) fn surface_record(s: &BSplineSurface) -> Result<NurbsSurfaceRecord> {
    let nurb = s.gw_nurb().ok_or_else(|| {
        Failure::new(OP_TO, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let rational = nurb.is_rational();
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for row in nurb.rows() {
        for p in row {
            points.push([p.x, p.y, p.z]);
            weights.push(p.w);
        }
    }
    Ok(NurbsSurfaceRecord {
        u_degree: to_u32(nurb.p())?,
        v_degree: to_u32(nurb.q())?,
        u_count: to_u32(nurb.n().saturating_add(1))?,
        v_count: to_u32(nurb.m().saturating_add(1))?,
        u_knots: nurb.u_knots().to_vec(),
        v_knots: nurb.v_knots().to_vec(),
        points,
        weights: rational.then_some(weights),
    })
}

/// The blend a record holds, exactly: its supports, curves and net as their stored
/// numbers, the definition made by [`ProceduralBlend::create`] (which refuses an order,
/// side, radius, thumbweight or bound out of range) with the record's map. The net is
/// taken as it is, not checked against the definition: [`rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses
/// ([`ProceduralBlendRecord::validate`]), a degree past the kernel's, knots that decrease,
/// a weight that is not positive, or a singular map; those of
/// [`ProceduralBlend::create`].
pub fn from_record(k: &Kernel, rec: &ProceduralBlendRecord) -> Result<ProceduralBlend> {
    rec.validate()
        .map_err(|e| SolidError::invalid_input(OP_FROM, e.reason))?;
    from_record_at(k, rec, 1)
}

/// [`from_record`] and the net re-certified against the definition
/// ([`ProceduralBlend::recertify`]): the blend a record holds, refused unless its net is
/// proved within the record's bound of its definition.
///
/// # Errors
///
/// Those of [`from_record`] and [`ProceduralBlend::recertify`].
pub fn rebuild(k: &Kernel, rec: &ProceduralBlendRecord) -> Result<ProceduralBlend> {
    let pb = from_record(k, rec)?;
    pb.recertify(k)?;
    Ok(pb)
}

/// [`rebuild`] for the face `face` of a body: a refusal names the face
/// (`SM_ERR_INVALID_INPUT` with [`EntityRef::Face`]), as a body read back from its record
/// reports it; a cancel passes through as it is.
///
/// # Errors
///
/// Those of [`rebuild`], naming `face`.
pub fn rebuild_for_face(
    k: &Kernel,
    face: FaceId,
    rec: &ProceduralBlendRecord,
) -> Result<ProceduralBlend> {
    rebuild(k, rec).map_err(|e| {
        // (a cancel, or a certificate's budget spent, ends the operation; it is no refusal of the face)
        if e.is_cancelled() || e.is_not_certified() {
            return e;
        }
        Failure::new(OP_FACE, SurfaceFailure::RecordDoesNotRebuild)
            .at(EntityRef::Face(face))
            .caused_by(e)
            .into_error()
    })
}

fn from_record_at(k: &Kernel, rec: &ProceduralBlendRecord, depth: u32) -> Result<ProceduralBlend> {
    if depth > BLEND_MAX_DEPTH {
        return Err(SolidError::invalid_input(
            OP_FROM,
            "blends nest at most 3 definitions deep",
        ));
    }
    let d = &rec.definition;
    // a chamfer of setbacks, before any of its supports is made (a corner's or a support's
    // nested blend comes here too)
    if matches!(d.radius, RadiusRecord::Edge) || d.chamfer.is_some_and(|c| c.is_setbacks()) {
        return Err(setbacks_not_built());
    }
    let support_of = |i: usize, s: &SupportRecord| -> Result<Surface> {
        Ok(match s {
            SupportRecord::Nurbs {
                kind,
                form,
                revolution,
                plane,
            } => surface_of_support(
                k,
                *kind,
                surface_of(form)?,
                revolution.as_ref(),
                plane.as_ref(),
            )
            .map_err(|e| match e {
                SolidError::InvalidInput { .. } => SolidError::invalid_input(
                    OP_FROM,
                    if i == 0 {
                        "support 1's NURBS form is not of its kind"
                    } else {
                        "support 2's NURBS form is not of its kind"
                    },
                ),
                other => other,
            })?,
            SupportRecord::Blend(b) => Surface::from(from_record_at(k, b, depth + 1)?),
        })
    };
    let [r0, r1] = &d.supports;
    let supports = [support_of(0, r0)?, support_of(1, r1)?];
    let mut chamfer = d.chamfer.as_ref().map(chamfer_of).transpose()?;
    let (law, offsets) = match &d.radius {
        RadiusRecord::Constant { offsets } => (None, *offsets),
        RadiusRecord::Law(law) => (Some(curve_of(law)?), [0.0, 0.0]),
        RadiusRecord::Edge => return Err(setbacks_not_built()),
        RadiusRecord::EqualSetback => {
            let sizes = chamfer
                .ok_or_else(|| {
                    SolidError::invalid_input(OP_FROM, "a local wedge needs the chamfer's setbacks")
                })?
                .at_every_station()?;
            chamfer = Some(sizes);
            (None, sizes.offsets()?)
        }
    };
    let leader = curve_of(&d.leader)?;
    let [seed0, seed1] = &d.seeds;
    let seeds = [curve_of(seed0)?, curve_of(seed1)?];
    let net = surface_of(&rec.net)?;
    let [s0, s1] = &supports;
    if !(d.map.b[0] != 0.0 && d.map.b[1] != 0.0) {
        return Err(SolidError::invalid_input(
            OP_FROM,
            "its parametrization is singular",
        ));
    }
    let input = BlendDefinitionInput {
        supports: [s0, s1],
        sides: d.sides,
        offsets,
        law: law.as_ref(),
        order: d.order,
        thumbweight: d.thumbweight,
        leader: &leader,
        seeds: [&seeds[0], &seeds[1]],
        bound: d.bound,
        chamfer,
    };
    let mut pb = ProceduralBlend::create(k, &net, &input, |n, w| {
        GnSectionFsg::is_valid(n as usize, w)
    })?;
    pb.def.map_a = d.map.a;
    pb.def.map_b = d.map.b;
    pb.def.swapped = d.map.swapped;
    Ok(pb)
}

/// `degree` as a kernel degree: 1 to `NL_MAXDEG` (the NURBS evaluators size their stack
/// arrays by it, as the database readers check).
fn degree_of(degree: u32) -> Result<usize> {
    let p = degree as usize;
    if !(1..=MAX_DEGREE).contains(&p) {
        return Err(SolidError::invalid_input(
            OP_FROM,
            "a degree is 1 to the kernel's highest",
        ));
    }
    Ok(p)
}

fn non_decreasing(knots: &[f64]) -> Result<()> {
    if knots.windows(2).all(|w| matches!(w, [a, b] if a <= b)) {
        Ok(())
    } else {
        Err(SolidError::invalid_input(
            OP_FROM,
            "a knot vector decreases",
        ))
    }
}

/// The stored point `i` of a record (weighted when rational).
fn stored_point(
    points: &[[f64; 3]],
    weights: Option<&Vec<f64>>,
    i: usize,
    z: bool,
) -> Result<CPoint> {
    let [x, y, pz] = *points.get(i).ok_or_else(|| {
        SolidError::surface(
            OP_FROM,
            SurfaceFailure::Defect {
                why: "a stored point past the record's points was asked for, though its readers ask only below its point count (a surface's u_count * v_count), which the record's check or the kernel's own writing of it guarantees",
            },
        )
    })?;
    let w = match weights {
        Some(ws) => {
            let w = *ws.get(i).ok_or_else(|| {
                SolidError::surface(
                    OP_FROM,
                    SurfaceFailure::Defect {
                        why: "a stored weight past the record's weights was asked for, though a rational record has a weight per point, which its check or the kernel's own writing of it guarantees",
                    },
                )
            })?;
            if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return Err(SolidError::invalid_input(
                    OP_FROM,
                    "a weight is not positive",
                ));
            }
            w
        }
        None => NOW,
    };
    Ok(CPoint::new(x, y, if z { pz } else { NOZ }, w))
}

/// The curve a record holds, its NURB as stored (no knot fix-up).
pub(crate) fn curve_of(r: &NurbsCurveRecord) -> Result<BSplineCurve> {
    let p = degree_of(r.degree)?;
    non_decreasing(&r.knots)?;
    let mut pw = Vec::new();
    for i in 0..r.points.len() {
        pw.push(stored_point(&r.points, r.weights.as_ref(), i, r.points_3d)?);
    }
    let nurb = NurbCurve::new(pw, p, r.knots.clone())?;
    let dim = u64::from(r.dim);
    Ok(BSplineCurve {
        nurb: Some(nurb),
        ..BSplineCurve::new(dim)
    })
}

/// The surface a record holds, its NURB as stored (no knot fix-up).
pub(crate) fn surface_of(r: &NurbsSurfaceRecord) -> Result<BSplineSurface> {
    let p = degree_of(r.u_degree)?;
    let q = degree_of(r.v_degree)?;
    non_decreasing(&r.u_knots)?;
    non_decreasing(&r.v_knots)?;
    let (nu, nv) = (r.u_count as usize, r.v_count as usize);
    let mut net = Vec::new();
    for i in 0..nu {
        let mut row = Vec::new();
        for j in 0..nv {
            let at = i
                .checked_mul(nv)
                .and_then(|x| x.checked_add(j))
                .ok_or_else(|| {
                    SolidError::surface(
                        OP_FROM,
                        SurfaceFailure::Defect {
                            why: "a stored point's index i * v_count + j overflows, though it is below u_count * v_count, the point count, which the record's check or the kernel's own writing of it guarantees",
                        },
                    )
                })?;
            row.push(stored_point(&r.points, r.weights.as_ref(), at, true)?);
        }
        net.push(row);
    }
    let nurb = NurbSurface::new(net, p, q, r.u_knots.clone(), r.v_knots.clone())?;
    Ok(BSplineSurface {
        nurb: Some(nurb).into(),
        ..BSplineSurface::new()
    })
}

const OP_EXACT_TO: &str = "surface::procedural_blend::convert::exact_to_record";
const OP_EXACT_FROM: &str = "surface::procedural_blend::convert::exact_from_record";

/// The record of an exact round (#2485): its definition and its net, the exact surface,
/// as its analytic kind's label and its NURBS form, every number as the kernel stores it.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not an exact round; `Unsupported` for a net of a
/// kind with no label and for a chord with a sagitta (a weld bead's, #15129, which no record
/// holds yet); those of [`to_record`]'s supports and forms.
pub fn exact_to_record(k: &Kernel, surface: &Surface) -> Result<ExactRoundRecord> {
    let Some(BlendRef::Exact { round, net }) = surface.procedural_blend() else {
        return Err(SolidError::invalid_input(
            OP_EXACT_TO,
            "the surface is not an exact round",
        ));
    };
    // a weld bead's chord with a sagitta (#15129): no record holds a sagitta yet, and one read
    // without it would be the flat chord, so it is refused rather than dropped
    if round.sagitta != 0.0 {
        return Err(SolidError::Unsupported {
            operation: OP_EXACT_TO,
            reason: "a chord with a sagitta (a weld bead's) has no record yet",
        });
    }
    let [s0, s1] = &round.supports;
    let supports = [support_record(k, s0, 1)?, support_record(k, s1, 1)?];
    let kind = match net.kind() {
        SurfaceKind::Plane(_) => ExactNetKindRecord::Plane,
        SurfaceKind::Cone(c) if c.cylinder => ExactNetKindRecord::Cylinder,
        SurfaceKind::Cone(_) => ExactNetKindRecord::Cone,
        SurfaceKind::Sphere(_) => ExactNetKindRecord::Sphere,
        SurfaceKind::Torus(_) => ExactNetKindRecord::Torus,
        SurfaceKind::SurfOfRevolution(_) => ExactNetKindRecord::Revolution,
        SurfaceKind::BallPatch(_) => ExactNetKindRecord::BallPatch,
        SurfaceKind::BSpline(_) => ExactNetKindRecord::BSpline,
        _ => {
            return Err(SolidError::Unsupported {
                operation: OP_EXACT_TO,
                reason: "an exact net of this kind has no label",
            })
        }
    };
    let Some(form) = as_b_spline(k, net)? else {
        return Err(SolidError::surface(
            OP_EXACT_TO,
            SurfaceFailure::Defect {
                why: "the exact net has no B-spline form, though it is of a kind with a label (a plane, cone, sphere, torus, surface of revolution, ball patch or B-spline), which as_b_spline always gives one",
            },
        ));
    };
    let i = round.inputs;
    Ok(ExactRoundRecord {
        class: match round.class {
            ExactClass::Line => ExactClassRecord::Line,
            ExactClass::Circle => ExactClassRecord::Circle,
            ExactClass::Point => ExactClassRecord::Point,
            ExactClass::Chord => ExactClassRecord::Chord,
            ExactClass::Conic => ExactClassRecord::Conic,
            ExactClass::ConicPair => ExactClassRecord::ConicPair,
            ExactClass::NodalQuartic => ExactClassRecord::NodalQuartic,
        },
        supports,
        radius: round.radius,
        order: round.order,
        leader: round.leader.as_ref().map(curve_record).transpose()?,
        inputs: ClassInputsRecord {
            uv: [[i.uv[0].x, i.uv[0].y], [i.uv[1].x, i.uv[1].y]],
            offsets: i.offsets,
            centre: [i.centre.x, i.centre.y, i.centre.z],
            tol: i.tol,
            ball_on_collapsed: i.ball_on_collapsed,
            radii_can_change: i.radii_can_change,
        },
        chamfer: round.chamfer.map(chamfer_record),
        leader_map: LeaderMapRecord {
            a: round.map.a,
            b: round.map.b,
            along_v: round.map.along_v,
        },
        net: ExactNetRecord {
            kind,
            form: surface_record(&form)?,
        },
    })
}

/// The exact round a record holds: its supports and net derived from their forms by their
/// labels (the analytic surfaces exact to rounding, their NURBS forms as stored), its
/// definition as stored. The net is not checked against the definition:
/// [`exact_rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses
/// ([`ExactRoundRecord::validate`]) or a form not of its label's kind; those of making the
/// supports, the leader and the net.
pub fn exact_from_record(k: &Kernel, rec: &ExactRoundRecord) -> Result<Surface> {
    rec.validate()
        .map_err(|e| SolidError::invalid_input(OP_EXACT_FROM, e.reason))?;
    let support_of = |s: &SupportRecord| -> Result<Surface> {
        Ok(match s {
            SupportRecord::Nurbs {
                kind,
                form,
                revolution,
                plane,
            } => surface_of_support(
                k,
                *kind,
                surface_of(form)?,
                revolution.as_ref(),
                plane.as_ref(),
            )?,
            SupportRecord::Blend(_) => {
                return Err(SolidError::invalid_input(
                    OP_EXACT_FROM,
                    "an exact round's supports are faces",
                ))
            }
        })
    };
    let [r0, r1] = &rec.supports;
    let supports = [support_of(r0)?, support_of(r1)?];
    let form = surface_of(&rec.net.form)?;
    let analytic = |kind: SupportKind, form: BSplineSurface| labelled(k, kind, form);
    let mut net = match rec.net.kind {
        ExactNetKindRecord::Plane => analytic(SupportKind::Plane, form)?,
        ExactNetKindRecord::Cylinder => analytic(SupportKind::Cylinder, form)?,
        ExactNetKindRecord::Cone => analytic(SupportKind::Cone, form)?,
        ExactNetKindRecord::Sphere => analytic(SupportKind::Sphere, form)?,
        // A circle's round labelled its torus ([`is_circle_round_torus`]) is the revolved arc it
        // was made as: read back as that revolution, it is the round a `Revolution` label gives.
        ExactNetKindRecord::Torus => {
            let revolved = if rec.class == ExactClassRecord::Circle {
                match AnalyticSupport::derive_revolution(k, &form) {
                    Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                        return Err(e)
                    }
                    made => made.ok(),
                }
            } else {
                None
            };
            match revolved {
                Some(net) => net,
                None => analytic(SupportKind::Torus, form)?,
            }
        }
        ExactNetKindRecord::Revolution => AnalyticSupport::derive_labelled_revolution(k, &form)?,
        // (its sphere is the point class's ball, read from the supports below)
        ExactNetKindRecord::BallPatch | ExactNetKindRecord::BSpline => Surface::from(form),
    };
    let i = &rec.inputs;
    let inputs = ClassInputs {
        uv: [
            Point2::new(i.uv[0][0], i.uv[0][1]),
            Point2::new(i.uv[1][0], i.uv[1][1]),
        ],
        offsets: i.offsets,
        centre: Point3::new(i.centre[0], i.centre[1], i.centre[2]),
        tol: i.tol,
        ball_on_collapsed: i.ball_on_collapsed,
        radii_can_change: i.radii_can_change,
    };
    let class = match rec.class {
        ExactClassRecord::Line => ExactClass::Line,
        ExactClassRecord::Circle => ExactClass::Circle,
        ExactClassRecord::Point => ExactClass::Point,
        ExactClassRecord::Chord => ExactClass::Chord,
        ExactClassRecord::Conic => ExactClass::Conic,
        ExactClassRecord::ConicPair => ExactClass::ConicPair,
        ExactClassRecord::NodalQuartic => ExactClass::NodalQuartic,
    };
    let leader = rec.leader.as_ref().map(curve_of).transpose()?;
    let [s0, s1] = &supports;
    if rec.net.kind == ExactNetKindRecord::BallPatch {
        // a ball patch's sphere: the ball of its point class, from its supports
        let blend = classify_supports(k, [s0, s1], &inputs)?;
        if class != ExactClass::Point || blend.spine != BlendSpine::Point {
            return Err(SolidError::invalid_input(
                OP_EXACT_FROM,
                "a ball patch is the net of a point class",
            ));
        }
        let SurfaceKind::BSpline(form) = net.kind() else {
            return Err(SolidError::surface(
                OP_EXACT_FROM,
                SurfaceFailure::Defect {
                    why: "a ball patch's exact net is not a B-spline surface, though it was just made as the surface of its B-spline form",
                },
            ));
        };
        net = Surface::from(BallPatch::create(form, blend.point, blend.radius)?);
    }
    let mut round = match (class, &rec.chamfer) {
        (ExactClass::Chord, Some(c)) => {
            ExactRound::chord(k, [s0, s1], chamfer_of(c)?, leader.as_ref(), inputs)?
        }
        _ => ExactRound::create(k, class, [s0, s1], rec.radius, leader.as_ref(), inputs)?,
    };
    round.map = LeaderMap {
        a: rec.leader_map.a,
        b: rec.leader_map.b,
        along_v: rec.leader_map.along_v,
    };
    net.set_exact_round(Some(round));
    Ok(net)
}

/// [`exact_from_record`] and the net re-certified against the definition
/// ([`ExactRound::recertify`]: the class read again from the supports, the net on its
/// surface), refused unless it is.
///
/// # Errors
///
/// Those of [`exact_from_record`] and [`ExactRound::recertify`].
pub fn exact_rebuild(k: &Kernel, rec: &ExactRoundRecord) -> Result<Surface> {
    let net = exact_from_record(k, rec)?;
    if let Some(blend) = net.procedural_blend() {
        blend.recertify(k)?;
    }
    Ok(net)
}

const OP_ADOPT: &str = "surface::procedural_blend::convert::adopt_definitions";

/// The definition a face's surface carries, without its net, when a body's record keeps it as
/// the face's blend: a procedural blend's, or a round of an exact class's whose net has no
/// analytic label of its own (a surface of revolution, or the rational classes' B-spline). A
/// round whose net is an analytic surface (a plane, cylinder, cone, sphere or torus) or a ball
/// patch keeps that label in the record, and its definition is not written; nor is a definition
/// whose supports a record cannot hold (`Unsupported`, [`to_record`]), which then goes as its
/// net. `None` for any other surface.
///
/// # Errors
///
/// Those of [`to_record`] and [`exact_to_record`] other than `Unsupported`.
pub fn face_definition(k: &Kernel, surface: &Surface) -> Result<Option<FaceDefinition>> {
    if let (Some(offset), SurfaceKind::BSpline(net)) = (surface.offset_definition(), surface.kind())
    {
        // the bound written is the one proved from the numbers written, so a reader proves the same
        // (and, on this kernel, finds that proof kept: [`definition_surface`])
        let mut record = offset.to_record(k)?;
        // "Certify geometry" off, or a sheet built with it off, writes the bound it states, as a
        // blend's (§4.7): its reader with the setting off takes it as stated, and one that proves
        // it is told which faces were built unproved (`adopt_unchecked_definitions`)
        if k.uncertified() || offset.is_uncertified() {
            return Ok(Some(FaceDefinition::Offset(Box::new(record))));
        }
        // (the proof is kept by its numbers' content where the sheet was built: this reads it)
        record.bound = offset.recertify(k, net)?;
        return Ok(Some(FaceDefinition::Offset(Box::new(record))));
    }
    let unrecorded = |e: SolidError| match e {
        SolidError::Unsupported { .. } => Ok(None),
        other => Err(other),
    };
    if let SurfaceKind::ProceduralBlend(pb) = surface.kind() {
        return match to_record(k, pb) {
            Ok(mut rec) => {
                // a blend on a face is certified within its bound (docs/definitions-and-certificates.md
                // §7 inv. 1), and its record rebuilds bit for bit (inv. 9): the proof a reader of this
                // record would run again on this kernel is kept as finished
                // (one built with "Certify geometry" off is not: its reader proves it)
                if let Some(key) =
                    proof_key(k, PROOF_PROCEDURAL, &rec).filter(|_| !pb.is_uncertified())
                {
                    remember_proof(k, key, pb.def.bound);
                    // the body's arrays weigh every point, so a net without weights is read back
                    // with weights of 1: another key, for the same net (#38239)
                    if pb.def.proved_with_room && rec.net.weights.is_none() {
                        rec.net.weights = Some(vec![1.0; rec.net.points.len()]);
                        if let Some(key) = proof_key(k, PROOF_PROCEDURAL, &rec) {
                            remember_proof(k, key, pb.def.bound);
                        }
                    }
                }
                Ok(Some(FaceDefinition::Procedural(Box::new(rec.definition))))
            }
            Err(e) => unrecorded(e),
        };
    }
    let Some(BlendRef::Exact { net, .. }) = surface.procedural_blend() else {
        return Ok(None);
    };
    if !matches!(
        net.kind(),
        SurfaceKind::SurfOfRevolution(_) | SurfaceKind::BSpline(_)
    ) {
        return Ok(None);
    }
    let mut rec = match exact_to_record(k, surface) {
        Ok(rec) => rec,
        Err(e) => return unrecorded(e),
    };
    if is_circle_round_torus(k, &rec, net)? {
        rec.net.kind = ExactNetKindRecord::Torus;
    }
    // certified on its face (§7 inv. 1; an exact round's bound is 0), so kept as a reader's proof
    // of the same record would be ([`definition_surface`])
    if let Some(key) = proof_key(k, PROOF_EXACT, &rec) {
        remember_proof(k, key, 0.0);
    }
    Ok(Some(FaceDefinition::ExactRound(Box::new(
        ExactRoundDefinition {
            class: rec.class,
            supports: rec.supports,
            radius: rec.radius,
            order: rec.order,
            leader: rec.leader,
            inputs: rec.inputs,
            chamfer: rec.chamfer,
            leader_map: rec.leader_map,
            net_kind: rec.net.kind,
        },
    ))))
}

/// Whether `net`, the revolved arc of the circle-class round `rec` records, is a torus: the
/// torus of its NURBS form is derived and proved on that form ([`labelled`]). A ball rolled
/// round a circle sweeps one, so the round's record is labelled with it (Tickets #8049). A
/// chamfer, a conic or curvature-continuous section and a torus the form does not prove (a
/// sweep of a few degrees, a tube far thinner than its ring) keep the revolution's label.
///
/// # Errors
///
/// A cancel or out-of-fuel stop of the derivation or the proof.
fn is_circle_round_torus(k: &Kernel, rec: &ExactRoundRecord, net: &Surface) -> Result<bool> {
    let SurfaceKind::SurfOfRevolution(revolution) = net.kind() else {
        return Ok(false);
    };
    if rec.class != ExactClassRecord::Circle || rec.order != 1 || rec.chamfer.is_some() {
        return Ok(false);
    }
    // the recognisers read the kernel's tolerances, so the key holds them
    let form = revolution.base();
    let key = certificates::key(k, Proof::TorusForm, true, |d| form.content(d));
    let verdict =
        certificates::proved_once(k, key, certificates::Rigor::Proved, || {
            match labelled(k, SupportKind::Torus, form.copy()) {
                Ok(torus) if matches!(torus.kind(), SurfaceKind::Torus(_)) => Ok(1.0),
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
                Ok(_) | Err(_) => Ok(0.0),
            }
        })?;
    Ok(verdict == 1.0)
}

/// The surface a face's definition makes on its net `net` (the face's surface as built from its
/// record, a NURBS surface): the definition made from the record exactly ([`from_record`],
/// [`exact_from_record`]) and the net certified against it again. `Ok(Err(eps))`, with the bound
/// the definition states, where the net is not certified: the definition and its net disagree.
///
/// # Errors
///
/// `InvalidInput` for a net that is not a NURBS surface; those of the rebuilds; a cancel as it is.
pub fn definition_surface(
    k: &Kernel,
    definition: &FaceDefinition,
    net: &Surface,
) -> Result<std::result::Result<Surface, f64>> {
    definition_surface_proved(k, definition, net, Remembered::Taken)
}

/// Not the fork (#23148): [`definition_surface`] with a procedural blend's or an exact round's
/// proof run now, never taken from the kernel's certificates: what a reader on another kernel
/// proves. The writer keeps the proof of the definition it writes as finished
/// ([`face_definition`]), and an exact round's proof made from the record classifies its
/// supports again, so a check that the record reads back elsewhere runs it here. An offset's
/// proof is on the numbers themselves, as kept.
///
/// # Errors
///
/// Those of [`definition_surface`].
pub fn definition_surface_afresh(
    k: &Kernel,
    definition: &FaceDefinition,
    net: &Surface,
) -> Result<std::result::Result<Surface, f64>> {
    definition_surface_proved(k, definition, net, Remembered::Ignored)
}

/// Whether [`definition_surface_proved`] takes a proof the kernel's certificates keep.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Remembered {
    /// Taken where kept, kept where made.
    Taken,
    /// Proved now.
    Ignored,
}

/// [`definition_surface`], its proofs taken from the kernel's certificates or run now.
fn definition_surface_proved(
    k: &Kernel,
    definition: &FaceDefinition,
    net: &Surface,
    remembered: Remembered,
) -> Result<std::result::Result<Surface, f64>> {
    let Some(form) = as_b_spline(k, net)? else {
        return Err(SolidError::invalid_input(
            OP_ADOPT,
            "a blend face's net is not a NURBS surface",
        ));
    };
    let net = surface_record(&form)?;
    // (a cancel, or a certificate's work budget spent, ends the operation; any other failure
    // of the certificate refuses the net)
    let certified = |r: Result<f64>, eps: f64| match r {
        Ok(_) => Ok(Ok(())),
        Err(e) if e.is_cancelled() || e.is_not_certified() => Err(e),
        Err(_) => Ok(Err(eps)),
    };
    Ok(match definition {
        FaceDefinition::Procedural(d) => {
            let record = ProceduralBlendRecord {
                definition: (**d).clone(),
                net,
            };
            let mut pb = from_record(k, &record)?;
            // A fast read takes the stated bound and marks the blend. A certifying read still
            // proves it, and does not mark it.
            if k.uncertified() {
                pb.mark_uncertified();
            }
            let proof = match remembered {
                Remembered::Taken => recertify_remembered(k, &pb, &record),
                Remembered::Ignored => pb.recertify(k),
            };
            certified(proof, d.bound)?.map(|()| Surface::from(pb))
        }
        FaceDefinition::ExactRound(d) => {
            let rec = ExactRoundRecord {
                class: d.class,
                supports: d.supports.clone(),
                radius: d.radius,
                order: d.order,
                leader: d.leader.clone(),
                inputs: d.inputs,
                chamfer: d.chamfer,
                leader_map: d.leader_map,
                net: ExactNetRecord {
                    kind: d.net_kind,
                    form: net,
                },
            };
            let made = exact_from_record(k, &rec)?;
            let proved = match made.procedural_blend() {
                // "Certify geometry" off takes a record's exact round as it is stated (§4.7); it
                // was proved where it was built (`ExactRound::recertify`)
                Some(_) if k.uncertified() => Ok(()),
                Some(blend) => {
                    let proof = match remembered {
                        Remembered::Taken => {
                            proved_remembered(k, PROOF_EXACT, &rec, || blend.recertify(k))
                        }
                        Remembered::Ignored => blend.recertify(k),
                    };
                    certified(proof, 0.0)?
                }
                None => Ok(()),
            };
            proved.map(|()| made)
        }
        FaceDefinition::Offset(d) => {
            let mut definition = OffsetDefinition::from_record(k, d)?;
            let sheet = form.into_owned();
            // a net the certificate refuses for its own reason (a rational one) refuses typed; a net
            // proved past the stored bound is not certified within it, unless the bound is the one
            // stated for these numbers before the proof counted its rounding (#28777): it takes
            // the bound proved now
            let proved = proved_offset(k, d, &definition, &sheet)?;
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(proved <= d.bound) && !definition.take_proof_of_old_bound(k, &sheet, proved)? {
                return Ok(Err(proved));
            }
            // As the procedural arm: a fast read marks the stated bound; a certifying read does not.
            if k.uncertified() {
                crate::surface::offset_definition::mark_uncertified(&mut definition);
            }
            let mut surface = Surface::from(sheet);
            surface.set_offset_definition(definition);
            Ok(surface)
        }
        FaceDefinition::BlendOffset(_) => {
            return Err(SolidError::Unsupported {
                operation: OP_ADOPT,
                reason: "an offset of a blend by its definition needs the first-order certificate, which this kernel does not have",
            });
        }
    })
}

/// The key a proof of `record` is kept under in the kernel's certificates
/// ([`crate::geom::certificates`]): the 128-bit digest of what is proved (`kind`), every bit of
/// the record (its content, each double as its bits: `record_content`), and the kernel's
/// tolerances and fixes. `None` when the kernel keeps no memo
/// ([`Kernel::memoize_curve_caches`] off).
///
/// The blend and offset faces of a record are certified once: when a reader's proof finishes,
/// and when a body is written to its record ([`face_definition`]), since every blend face of a
/// body is certified within its bound (docs/definitions-and-certificates.md §7 inv. 1) and its
/// record rebuilds bit for bit (inv. 9). A body that goes through one operation after another
/// comes back from each as a record, and its blends are certified once where they are made, not
/// again at every import. A procedural blend's entry written that way is its stated bound, at
/// least what the proof gives; the reader asks only whether the net is certified within it.
/// (Until solidcore#3551 this was a memo of its own, keyed by the records' text: an offset sheet
/// of a lofted face is megabytes of it, and a shell of 64 such faces emptied it again and again.)
fn proof_key(k: &Kernel, kind: Proof, record: &dyn Content) -> Option<ContentId> {
    certificates::key_of_record(k, kind, record)
}

/// The proof `prove` gives for `record` (`kind` says what it proves; [`proof_key`]), from the
/// kernel's certificates when it finished that proof before, else proved now and kept. Only
/// a proof that finished is kept, never a refusal or a cancel ([`recertify_remembered`] keeps a
/// procedural blend's refusal apart).
fn proved_remembered(
    k: &Kernel,
    kind: Proof,
    record: &dyn Content,
    prove: impl FnOnce() -> Result<f64>,
) -> Result<f64> {
    // (a record's proof takes a stated bound with "Certify geometry" off: kept at that rigor)
    let key = proof_key(k, kind, record);
    certificates::proved_once(k, key, certificates::Rigor::of(k), prove)
}

/// Keeps `bound` as the proof of `key` in the kernel's certificates, at the kernel's rigor: what
/// a kernel with "Certify geometry" off states without proving it never stands for a proof
/// ([`certificates::Rigor`]).
fn remember_proof(k: &Kernel, key: ContentId, bound: f64) {
    certificates::keep(k, Some(key), bound);
}

/// What [`proved_remembered`] proves for a procedural blend's record.
const PROOF_PROCEDURAL: Proof = Proof::ProceduralBlend;
/// What it proves for an exact round's record.
const PROOF_EXACT: Proof = Proof::ExactRound;

/// `pb`'s [`ProceduralBlend::recertify`], from the kernel's certificates
/// ([`crate::geom::certificates`]) when it recertified the same `record` (the one `pb` was made
/// from) before. A record it could not prove is not tried again either (#38239): a blend's result is read once to be judged and once
/// to be kept, and a proof that fails takes the longest, every frame and every level.
fn recertify_remembered(
    k: &Kernel,
    pb: &ProceduralBlend,
    record: &ProceduralBlendRecord,
) -> Result<f64> {
    let key = proof_key(k, PROOF_PROCEDURAL, record);
    let rigor = certificates::Rigor::of(k);
    // (a kernel with "Certify geometry" off proves nothing, so it neither refuses nor asks)
    let refusal = key.filter(|_| rigor == certificates::Rigor::Proved);
    certificates::proved_once(k, key, rigor, || {
        if refusal.is_some_and(|key| certificates::lock(k).refuses(key)) {
            return Err(SolidError::invalid_input(
                OP_ADOPT,
                "the net was not proved within its bound of its definition before",
            ));
        }
        k.work_counters.add_blend_recertified();
        let proved = pb.recertify(k);
        if let (Some(key), Err(SolidError::InvalidInput { .. })) = (refusal, &proved) {
            certificates::lock(k).refuse(key);
        }
        proved
    })
}

/// The distance an offset sheet's net (`sheet`, its stored numbers `net`) is proved within of its
/// definition `d` (`definition`, made from it): the proof its record's reader runs
/// ([`definition_surface`]), from the kernel's certificates when it ran on the same numbers
/// before (where the sheet was built, or by the record's writer), else run now and kept
/// ([`crate::geom::certificates::Proof::OffsetNet`]). "Certify geometry" off takes the stated
/// bound as it is (§4.7).
fn proved_offset(
    k: &Kernel,
    d: &OffsetDefinitionRecord,
    definition: &OffsetDefinition,
    sheet: &BSplineSurface,
) -> Result<f64> {
    if k.uncertified() {
        return Ok(d.bound);
    }
    definition.recertify(k, sheet)
}

/// The bound to store for an offset face whose definition is `d` and whose net, as its record
/// stores it, is `net`: the distance a reader of the record proves ([`definition_surface`]), on
/// these very numbers, so the reader proves what is stored and finds the proof kept on a kernel
/// sharing this one's memo. A record moved outside the kernel (a rigid placement moves its
/// numbers by its own rounding) stores this for its moved numbers, as the kernel's writer
/// ([`face_definition`]) does for the numbers it writes.
///
/// # Errors
///
/// Those of making the definition and the net from their records, and of the proof (a rational
/// net, a net past the base's domain, a cancel).
pub fn offset_record_bound(
    k: &Kernel,
    d: &OffsetDefinitionRecord,
    net: &NurbsSurfaceRecord,
) -> Result<f64> {
    let definition = OffsetDefinition::from_record(k, d)?;
    let sheet = surface_of(net)?;
    proved_offset(k, d, &definition, &sheet)
}

/// The bound to store for an offset face whose definition is `d` and whose net goes to a record
/// as `net` through arrays that carry a rational net's points divided by their weights: one that
/// holds for the numbers a reader has. The record, and the net read back from it, are each a
/// rounding off the net the kernel proved its bound on. The proof on those numbers can come out a
/// hair above the bound, and the reader then refuses the body (solidcraft#39525: 5.62436e-12 mm
/// proved against 5.62409e-12 stated). Only a difference the rounding explains is taken: past
/// that, or where nothing is proved, the stated bound stays, and the reader refuses the net as it
/// should. A net without weights is carried exactly.
///
/// # Errors
///
/// A cancel.
pub fn offset_record_bound_as_read(
    k: &Kernel,
    d: &OffsetDefinitionRecord,
    net: &NurbsSurfaceRecord,
) -> Result<f64> {
    let Some(weights) = &net.weights else {
        return Ok(d.bound);
    };
    let mut read = net.clone();
    let mut size = 0.0_f64;
    for (p, &w) in read.points.iter_mut().zip(weights) {
        for x in p {
            let divided = *x / w;
            size = size.max(divided.abs());
            *x = divided * w;
        }
    }
    // each way there and back moves a coordinate by at most two roundings
    let rounding = 16.0 * f64::EPSILON * size;
    let mut bound = d.bound;
    for net in [net, &read] {
        match offset_record_bound(k, d, net) {
            Ok(proved) if proved <= d.bound + rounding => bound = bound.max(proved),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(bound)
}

/// Give each face of `faces` its definition back: its net is the face's surface as it was
/// built (a NURBS surface), the definition is made from the record exactly ([`from_record`],
/// [`exact_from_record`]) and the net certified against it again, and the face's surface becomes
/// the blend (`SetSurface`; `key_of` names a face as the body's notifications do). A net its
/// definition does not certify refuses the face ([`SolidError::DefinitionNotCertified`]): a
/// record's blend is never an operand until it is certified (docs/definitions-and-certificates.md
/// §7 inv. 8).
///
/// # Errors
///
/// [`SolidError::DefinitionNotCertified`] naming the first face refused; `InvalidInput` for a
/// face without a NURBS surface; those of the rebuilds and of `SetSurface`. A cancel passes
/// through as it is.
pub fn adopt_definitions(
    k: &Kernel,
    b: &mut crate::topology::Brep,
    key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    faces: &[(FaceId, FaceDefinition)],
) -> Result<()> {
    for (f, definition) in faces {
        let face = *f;
        let made = {
            let surface =
                b.face(face)?.surface.as_ref().ok_or_else(|| {
                    SolidError::invalid_input(OP_ADOPT, "a face without a surface")
                })?;
            definition_surface(k, definition, surface)?
        };
        let made = made.map_err(|eps| SolidError::DefinitionNotCertified {
            operation: OP_ADOPT,
            face: EntityRef::Face(face),
            eps,
        })?;
        // the blend is its net with the definition over it, on the net's parameters: the UV
        // trims the face's uses hold on the net (the record's, as the blend's own trims were
        // written) are its trims still, so they are kept across the surface change, which
        // drops them (`SetSurface`'s `ChangeGeometry`); the gaps it resets were the net's
        let trims = take_uv_trims(b, face)?;
        crate::topology::face::p1::set_surface(
            k,
            b,
            face,
            key_of(EntityRef::Face(face)),
            made,
            true,
        )?;
        put_back_uv_trims(b, trims)?;
    }
    Ok(())
}

/// A face use's UV trim and the drop record beside it, as [`take_uv_trims`] takes them.
type HeldTrim = (
    crate::topology::EdgeuseId,
    crate::curve::curve::Curve,
    Option<Box<crate::surface::surface::p2::DropCurveFail<crate::topology::ObjectHandle>>>,
);

/// Takes the UV trims (and their drop records) off the uses of face `f`'s loops, on both of
/// its face uses, for [`put_back_uv_trims`].
fn take_uv_trims(b: &mut crate::topology::Brep, f: FaceId) -> Result<Vec<HeldTrim>> {
    let mut held = Vec::new();
    for eu in crate::topology::face::p4::upward_edgeuses(b, f, false, None)? {
        let mate = crate::topology::edgeuse::p1::mate(b, eu)?;
        for x in [Some(eu), mate].into_iter().flatten() {
            let r = b.edgeuse_mut(x)?;
            if let Some(c) = r.uv_trim_curve.take() {
                held.push((x, c, r.drop_curve_fail.take()));
            }
        }
    }
    Ok(held)
}

/// Gives each use the UV trim [`take_uv_trims`] took off it back, as it held it.
fn put_back_uv_trims(b: &mut crate::topology::Brep, held: Vec<HeldTrim>) -> Result<()> {
    for (eu, c, fail) in held {
        let r = b.edgeuse_mut(eu)?;
        r.uv_trim_curve = Some(c);
        r.drop_curve_fail = fail;
    }
    Ok(())
}

/// [`adopt_definitions`] for faces the caller knows were built with "Certify geometry" off
/// (docs/definitions-and-certificates.md §4.7): a procedural blend's definition is made from
/// the record and marked ([`ProceduralBlend::is_uncertified`]), its stated bound taken as it is
/// and never refused; any other definition is adopted as [`adopt_definitions`] adopts it.
///
/// # Errors
///
/// Those of [`adopt_definitions`], but for a procedural blend's net not certified.
pub fn adopt_unchecked_definitions(
    k: &Kernel,
    b: &mut crate::topology::Brep,
    key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    faces: &[(FaceId, FaceDefinition)],
) -> Result<()> {
    for (f, definition) in faces {
        if let FaceDefinition::Offset(d) = definition {
            adopt_unchecked_offset(k, b, key_of, *f, d)?;
            continue;
        }
        let FaceDefinition::Procedural(d) = definition else {
            adopt_definitions(k, b, key_of, &[(*f, definition.clone())])?;
            continue;
        };
        let face = *f;
        let made = {
            let surface =
                b.face(face)?.surface.as_ref().ok_or_else(|| {
                    SolidError::invalid_input(OP_ADOPT, "a face without a surface")
                })?;
            let Some(form) = as_b_spline(k, surface)? else {
                return Err(SolidError::invalid_input(
                    OP_ADOPT,
                    "a blend face's net is not a NURBS surface",
                ));
            };
            let record = ProceduralBlendRecord {
                definition: (**d).clone(),
                net: surface_record(&form)?,
            };
            let mut pb = from_record(k, &record)?;
            pb.mark_uncertified();
            Surface::from(pb)
        };
        // the blend is its net with the definition over it, on the net's parameters: the
        // face's uses keep the UV trims the record gives them across the surface change, as
        // [`adopt_definitions`] keeps them (else the first check, bounds or measure of the
        // body made each again, dropping points on the definition S)
        let trims = take_uv_trims(b, face)?;
        crate::topology::face::p1::set_surface(
            k,
            b,
            face,
            key_of(EntityRef::Face(face)),
            made,
            true,
        )?;
        put_back_uv_trims(b, trims)?;
    }
    Ok(())
}

/// [`adopt_unchecked_definitions`] for an offset sheet built with "Certify geometry" off: its
/// definition made from the record exactly, its stated bound taken as it is and marked
/// ([`crate::surface::offset_definition::OffsetDefinition::is_uncertified`]), never refused for
/// want of a proof.
fn adopt_unchecked_offset(
    k: &Kernel,
    b: &mut crate::topology::Brep,
    key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef,
    face: FaceId,
    d: &OffsetDefinitionRecord,
) -> Result<()> {
    let made = {
        let surface = b
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP_ADOPT, "a face without a surface"))?;
        let Some(form) = as_b_spline(k, surface)? else {
            return Err(SolidError::invalid_input(
                OP_ADOPT,
                "an offset face's net is not a NURBS surface",
            ));
        };
        let mut definition = OffsetDefinition::from_record(k, d)?;
        crate::surface::offset_definition::mark_uncertified(&mut definition);
        let mut surface = Surface::from(form.into_owned());
        surface.set_offset_definition(definition);
        surface
    };
    // (the sheet is its net, on the net's parameters: its uses keep their UV trims across the
    // surface change, as [`adopt_definitions`] keeps them)
    let trims = take_uv_trims(b, face)?;
    crate::topology::face::p1::set_surface(k, b, face, key_of(EntityRef::Face(face)), made, true)?;
    put_back_uv_trims(b, trims)?;
    Ok(())
}

/// A chamfer's sizes as their record (#2486).
fn chamfer_record(c: ChamferDefinition) -> ChamferRecord {
    ChamferRecord {
        size: match c.size {
            ChamferSize::Distances(x) => ChamferSizeRecord::Distances(x),
            ChamferSize::DistanceAngle { distance, angle } => {
                ChamferSizeRecord::DistanceAngle { distance, angle }
            }
            ChamferSize::Chord(l) => ChamferSizeRecord::Chord(l),
        },
        wedge: c.wedge,
        kind: ChamferKindRecord::Offsets,
    }
}

/// The refusal of a chamfer whose setbacks hold at every station
/// ([`ChamferKindRecord::Setbacks`], [`RadiusRecord::Edge`]): its record is defined, its
/// construction and certificate not yet, and reading it as offsets would build another body.
fn setbacks_not_built() -> SolidError {
    SolidError::Unsupported {
        operation: OP_CHAMFER_OF,
        reason: "a chamfer whose setbacks hold at every station is not built yet",
    }
}

const OP_CHAMFER_OF: &str = "surface::procedural_blend::convert::chamfer_of";

/// The chamfer's sizes a record holds, checked ([`ChamferDefinition::new`]); a chamfer of
/// setbacks is refused ([`setbacks_not_built`]).
///
/// # Errors
///
/// `Unsupported` for a chamfer of setbacks; those of [`ChamferDefinition::new`].
pub(crate) fn chamfer_of(c: &ChamferRecord) -> Result<ChamferDefinition> {
    if c.is_setbacks() {
        return Err(setbacks_not_built());
    }
    ChamferDefinition::new(
        match c.size {
            ChamferSizeRecord::Distances(x) => ChamferSize::Distances(x),
            ChamferSizeRecord::DistanceAngle { distance, angle } => {
                ChamferSize::DistanceAngle { distance, angle }
            }
            ChamferSizeRecord::Chord(l) => ChamferSize::Chord(l),
        },
        c.wedge,
    )
}

const OP_CORNER_TO: &str = "surface::procedural_blend::convert::corner_to_record";
const OP_CORNER_FROM: &str = "surface::procedural_blend::convert::corner_from_record";

/// The record of a blend corner's face (#2488): its definition and its net (its analytic
/// kind's label and its NURBS form), every number as the kernel stores it.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not a corner's face; those of [`to_record`]'s
/// supports and forms.
pub fn corner_to_record(k: &Kernel, surface: &Surface) -> Result<CornerRecord> {
    let Some(BlendRef::Corner { corner, net }) = surface.procedural_blend() else {
        return Err(SolidError::invalid_input(
            OP_CORNER_TO,
            "the surface is not a corner's face",
        ));
    };
    let xyz = |p: Point3| [p.x, p.y, p.z];
    let face_net = || face_record(k, net);
    Ok(match corner {
        // the Ball's patch is recorded as its B-rep face, its sphere the face's `BallPatch`
        // label over its net, and read back certified by solidcore-convert's `ball_patch`
        CornerDefinition::Ball(_) => {
            return Err(SolidError::invalid_input(
                OP_CORNER_TO,
                "a ball's patch is recorded as its B-rep face, not as a corner record",
            ))
        }
        CornerDefinition::Swept(d) => CornerRecord::Swept(SweptCornerRecord {
            common: support_record(k, &d.common, 1)?,
            axis_point: xyz(d.axis_point),
            axis: xyz(d.axis),
            centres: [xyz(d.centres[0]), xyz(d.centres[1])],
            radius: d.radius,
            tol: d.tol,
            net: face_net()?,
        }),
        CornerDefinition::End(d) => CornerRecord::End(EndCornerRecord {
            support: support_record(k, &d.support, 1)?,
            boundary: d.boundary.iter().map(curve_record).collect::<Result<_>>()?,
            net: face_net()?,
        }),
        CornerDefinition::Setback(d) => {
            let fill = &*d.fill;
            let Some(form) = as_b_spline(k, surface)? else {
                return Err(SolidError::surface(
                    OP_CORNER_TO,
                    SurfaceFailure::NoBSplineForm,
                ));
            };
            CornerRecord::Setback(SetbackCornerRecord {
                faces: fill
                    .faces
                    .iter()
                    .map(|f| PlaneRecord {
                        point: xyz(f.point),
                        normal: xyz(f.normal),
                        quadric: quadric_record(f),
                    })
                    .collect(),
                rounds: fill
                    .rounds
                    .iter()
                    .map(|r| {
                        Ok(SetbackRoundRecord {
                            surface: support_record(k, &r.surface, 1)?,
                            along_u: r.along == SurfParamType::U,
                            end: r.end,
                            corner_above: r.corner_above,
                        })
                    })
                    .collect::<Result<_>>()?,
                order: to_u32(fill.order)?,
                tol: fill.tol,
                convex: fill.convex,
                containment: fill.containment,
                certified: fill.certified,
                spring_lifts: fill.spring_lifts.clone(),
                patch: to_u32(d.patch)?,
                net: surface_record(&form)?,
            })
        }
        CornerDefinition::Mixed(d) => {
            let Some(form) = as_b_spline(k, surface)? else {
                return Err(SolidError::surface(
                    OP_CORNER_TO,
                    SurfaceFailure::NoBSplineForm,
                ));
            };
            let [b1, b2] = &d.blends;
            CornerRecord::Mixed(Box::new(MixedCornerRecord {
                blends: [support_record(k, b1, 1)?, support_record(k, b2, 1)?],
                common: support_record(k, &d.common, 1)?,
                sides: d.sides.iter().map(side_record).collect(),
                bilinear: d.bilinear,
                transposed: d.transposed,
                blend: to_u32(d.blend)?,
                trim_side: to_u32(d.trim_side)?,
                trim_uv: bezier_record(&d.trim_uv),
                conic_side: to_u32(d.conic_side)?,
                tol: d.tol,
                net: surface_record(&form)?,
            }))
        }
        CornerDefinition::TightCorner(d) => {
            // Wall curvature is already carried by SupportRecord. Keep the same
            // fields and stored frame numbers for planar and cylindrical walls.
            let Some(form) = as_b_spline(k, surface)? else {
                return Err(SolidError::surface(
                    OP_CORNER_TO,
                    SurfaceFailure::NoBSplineForm,
                ));
            };
            let s = d.spec();
            let [w0, w1] = d.walls();
            CornerRecord::TightCorner(Box::new(TightCornerRecord {
                base: support_record(k, d.base(), 1)?,
                cylinder: support_record(k, d.cylinder(), 1)?,
                walls: [support_record(k, w0, 1)?, support_record(k, w1, 1)?],
                axis_origin: xyz(s.axis_origin),
                base_normal: xyz(s.base_normal),
                wall_normals: [xyz(s.wall_normals[0]), xyz(s.wall_normals[1])],
                corner_radius: s.corner_radius,
                round_radius: s.round_radius,
                tol: d.tol(),
                net: surface_record(&form)?,
            }))
        }
    })
}

/// A corner's face or support a record holds: its analytic surface derived from its NURBS
/// form by its label (exact to rounding, the form as stored), or the form.
fn corner_surface_of(k: &Kernel, s: &SupportRecord) -> Result<Surface> {
    match s {
        SupportRecord::Nurbs {
            kind,
            form,
            revolution,
            plane,
        } => surface_of_support(
            k,
            *kind,
            surface_of(form)?,
            revolution.as_ref(),
            plane.as_ref(),
        ),
        SupportRecord::Blend(_) => Err(SolidError::invalid_input(
            OP_CORNER_FROM,
            "a corner's face is a NURBS form",
        )),
    }
}

/// The corner's face a record holds: its net and supports derived from their forms by
/// their labels, its definition as stored. The net is not checked against the definition:
/// [`corner_rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses ([`CornerRecord::validate`])
/// or a form not of its label's kind; those of making the supports, curves and net.
pub fn corner_from_record(k: &Kernel, rec: &CornerRecord) -> Result<Surface> {
    rec.validate()
        .map_err(|e| SolidError::invalid_input(OP_CORNER_FROM, e.reason))?;
    let p = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let (net, definition) = match rec {
        CornerRecord::Swept(r) => (
            &r.net,
            CornerDefinition::swept(
                k,
                &corner_surface_of(k, &r.common)?,
                p(r.axis_point),
                p(r.axis),
                [p(r.centres[0]), p(r.centres[1])],
                r.radius,
                r.tol,
            )?,
        ),
        CornerRecord::End(r) => (
            &r.net,
            CornerDefinition::end(
                k,
                &corner_surface_of(k, &r.support)?,
                r.boundary.iter().map(curve_of).collect::<Result<_>>()?,
            )?,
        ),
        CornerRecord::Setback(r) => {
            let mut surfaces = Vec::with_capacity(r.rounds.len());
            for round in &r.rounds {
                surfaces.push(match &round.surface {
                    SupportRecord::Blend(b) => Surface::from(from_record_at(k, b, 1)?),
                    other @ SupportRecord::Nurbs { .. } => corner_surface_of(k, other)?,
                });
            }
            let rounds: Vec<Round<'_>> = r
                .rounds
                .iter()
                .zip(&surfaces)
                .map(|(round, surface)| Round {
                    surface,
                    along: if round.along_u {
                        SurfParamType::U
                    } else {
                        SurfParamType::V
                    },
                    end: round.end,
                    corner_above: round.corner_above,
                })
                .collect();
            let faces: Vec<Face> = r.faces.iter().map(setback_face_of).collect();
            let fill = SetbackFill::create(
                k,
                &faces,
                &rounds,
                r.order as usize,
                r.tol,
                r.convex,
                r.containment,
                r.certified,
            )?
            .with_spring_lifts(r.spring_lifts.clone())?;
            let mut net = Surface::from(surface_of(&r.net)?);
            net.set_corner_definition(CornerDefinition::setback(
                std::sync::Arc::new(fill),
                r.patch as usize,
            )?);
            return Ok(net);
        }
        CornerRecord::Mixed(r) => {
            let blend = |b: &SupportRecord| match b {
                SupportRecord::Blend(b) => Ok(Surface::from(from_record_at(k, b, 1)?)),
                other @ SupportRecord::Nurbs { .. } => corner_surface_of(k, other),
            };
            let blends = [blend(&r.blends[0])?, blend(&r.blends[1])?];
            let sides: Vec<Side> = r.sides.iter().map(side_of).collect();
            let Ok(sides) = <[Side; 4]>::try_from(sides) else {
                return Err(SolidError::invalid_input(
                    OP_CORNER_FROM,
                    "a mixed face has four sides",
                ));
            };
            let mut net = Surface::from(surface_of(&r.net)?);
            net.set_corner_definition(CornerDefinition::mixed(
                k,
                [&blends[0], &blends[1]],
                &corner_surface_of(k, &r.common)?,
                sides,
                (r.bilinear, r.transposed),
                (
                    r.blend as usize,
                    r.trim_side as usize,
                    bezier_of(&r.trim_uv),
                ),
                r.conic_side as usize,
                r.tol,
            )?);
            return Ok(net);
        }
        CornerRecord::TightCorner(r) => {
            // The support kinds select the exact construction during recertification;
            // no new record tag or replacement of the stored planar frame is needed.
            use crate::blend::blend_corner::tight_spec::TightCornerSpec;
            let base = corner_surface_of(k, &r.base)?;
            let cylinder = corner_surface_of(k, &r.cylinder)?;
            let w0 = corner_surface_of(k, &r.walls[0])?;
            let w1 = corner_surface_of(k, &r.walls[1])?;
            let spec = TightCornerSpec {
                axis_origin: p(r.axis_origin),
                base_normal: p(r.base_normal),
                wall_normals: [p(r.wall_normals[0]), p(r.wall_normals[1])],
                corner_radius: r.corner_radius,
                round_radius: r.round_radius,
            }
            .from_stored()?;
            let mut net = Surface::from(surface_of(&r.net)?);
            net.set_corner_definition(CornerDefinition::tight_corner(
                k,
                &base,
                &cylinder,
                [&w0, &w1],
                spec,
                r.tol,
            )?);
            return Ok(net);
        }
    };
    let mut net = corner_surface_of(k, net)?;
    net.set_corner_definition(definition);
    Ok(net)
}

/// [`corner_from_record`] and the net re-certified against the definition
/// ([`CornerDefinition::recertify`]), refused unless it is.
///
/// # Errors
///
/// Those of [`corner_from_record`] and [`CornerDefinition::recertify`].
pub fn corner_rebuild(k: &Kernel, rec: &CornerRecord) -> Result<Surface> {
    let net = corner_from_record(k, rec)?;
    if let Some(blend) = net.procedural_blend() {
        blend.recertify(k)?;
    }
    Ok(net)
}

/// A piecewise Bezier curve's record.
/// A Setback face's quadric as a record (#2343); `None` for a plane.
fn quadric_record(f: &Face) -> Option<QuadricRecord> {
    let kind = match f.kind {
        FaceKind::Plane => return None,
        FaceKind::Cylinder => QuadricKindRecord::Cylinder,
        FaceKind::Cone => QuadricKindRecord::Cone,
        FaceKind::Sphere => QuadricKindRecord::Sphere,
    };
    Some(QuadricRecord {
        kind,
        axis: [f.axis.x, f.axis.y, f.axis.z],
        radius: f.radius,
        slope: f.slope,
        side: f.side,
    })
}

/// A Setback face from its record: its plane, or the quadric it is (#2343).
fn setback_face_of(f: &PlaneRecord) -> Face {
    let p = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let plane = Face::plane(p(f.point), p(f.normal));
    match &f.quadric {
        None => plane,
        Some(q) => Face {
            kind: match q.kind {
                QuadricKindRecord::Cylinder => FaceKind::Cylinder,
                QuadricKindRecord::Cone => FaceKind::Cone,
                QuadricKindRecord::Sphere => FaceKind::Sphere,
            },
            axis: p(q.axis),
            radius: q.radius,
            slope: q.slope,
            side: q.side,
            ..plane
        },
    }
}

fn bezier_record(c: &Crv) -> BezierCurveRecord {
    BezierCurveRecord {
        brk: c.brk.clone(),
        seg: c.seg.clone(),
    }
}

/// The piecewise Bezier curve a record holds.
fn bezier_of(r: &BezierCurveRecord) -> Crv {
    Crv {
        brk: r.brk.clone(),
        seg: r.seg.clone(),
    }
}

/// A Mixed side's record.
fn side_record(s: &Side) -> MixedSideRecord {
    MixedSideRecord {
        c: bezier_record(&s.c),
        dir: bezier_record(&s.dir),
        shared: s.shared,
        val: s.val,
        der: s.der,
        dir_val: s.dir_val,
        dir_der: s.dir_der,
        dir_k: s.dir_k,
        t: bezier_record(&s.t),
        has_t: s.has_t,
    }
}

/// The Mixed side a record holds.
fn side_of(r: &MixedSideRecord) -> Side {
    Side {
        c: bezier_of(&r.c),
        dir: bezier_of(&r.dir),
        shared: r.shared,
        val: r.val,
        der: r.der,
        dir_val: r.dir_val,
        dir_der: r.dir_der,
        dir_k: r.dir_k,
        t: bezier_of(&r.t),
        has_t: r.has_t,
    }
}

const OP_DRAFT_TO: &str = "surface::procedural_blend::convert::draft_to_record";

/// The record of a drafted face's surface (`offset::draft`): its definition and its net (its
/// analytic kind's label and its NURBS form), every number as the kernel stores it.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not a drafted face's; those of the forms.
pub fn draft_to_record(k: &Kernel, surface: &Surface) -> Result<DraftRecord> {
    let Some(BlendRef::Draft { draft, net }) = surface.procedural_blend() else {
        return Err(SolidError::invalid_input(
            OP_DRAFT_TO,
            "the surface is not a drafted face's",
        ));
    };
    let xyz = |p: Point3| [p.x, p.y, p.z];
    let d = draft.draft();
    Ok(DraftRecord {
        source: face_record(k, draft.source())?,
        outward: draft.outward(),
        neutral_origin: xyz(d.neutral_origin()),
        neutral_normal: xyz(d.neutral_normal()),
        pull: xyz(d.pull()),
        angle: d.angle(),
        net: face_record(k, net)?,
    })
}

/// The drafted face's surface a record holds, its definition kept on it, not yet
/// re-certified: [`draft_rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses ([`DraftRecord::validate`]) or
/// a form not of its label's kind; those of making the surfaces.
pub fn draft_from_record(k: &Kernel, rec: &DraftRecord) -> Result<Surface> {
    rec.validate().map_err(|e| {
        SolidError::invalid_input(
            "surface::procedural_blend::convert::draft_from_record",
            e.reason,
        )
    })?;
    let p = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let draft = crate::offset::draft::definition::Draft::from_parts(
        p(rec.neutral_origin),
        p(rec.neutral_normal),
        p(rec.pull),
        rec.angle,
    )?;
    let source = corner_surface_of(k, &rec.source)?;
    let definition =
        crate::offset::draft::definition::DraftDefinition::create(k, &source, rec.outward, draft)?;
    let mut net = corner_surface_of(k, &rec.net)?;
    net.set_draft_definition(definition);
    Ok(net)
}

/// [`draft_from_record`] and the net re-certified against the definition
/// ([`crate::offset::draft::definition::DraftDefinition::recertify`]), refused unless it is.
///
/// # Errors
///
/// Those of [`draft_from_record`] and of the re-certification.
pub fn draft_rebuild(k: &Kernel, rec: &DraftRecord) -> Result<Surface> {
    let net = draft_from_record(k, rec)?;
    if let Some(d) = net.procedural_blend() {
        d.recertify(k)?;
    }
    Ok(net)
}

const OP_SECTION_TO: &str = "surface::procedural_blend::convert::section_blend_to_record";
const OP_SECTION_FROM: &str = "surface::procedural_blend::convert::section_blend_from_record";

/// The record of a multi-section blend's surface (`sweep::section_blend`, #3140): its
/// definition and its net, every number as the kernel stores it.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not a section blend's, or a net that is not a
/// B-spline surface; those of the form.
pub fn section_blend_to_record(surface: &Surface) -> Result<SectionBlendRecord> {
    use crate::sweep::section_blend::EndOrder;
    let Some(BlendRef::SectionBlend { blend, net }) = surface.procedural_blend() else {
        return Err(SolidError::invalid_input(
            OP_SECTION_TO,
            "the surface is not a section blend's",
        ));
    };
    let SurfaceKind::BSpline(form) = net.kind() else {
        return Err(SolidError::invalid_input(
            OP_SECTION_TO,
            "a section blend's net is a B-spline surface",
        ));
    };
    let xyz = |p: Point3| [p.x, p.y, p.z];
    let order = |o: EndOrder| match o {
        EndOrder::G0 => EndOrderRecord::G0,
        EndOrder::G1 => EndOrderRecord::G1,
        EndOrder::G2 => EndOrderRecord::G2,
        EndOrder::G3 => EndOrderRecord::G3,
    };
    let [o0, o1] = blend.orders();
    Ok(SectionBlendRecord {
        sections: blend
            .sections()
            .iter()
            .map(|section| {
                section
                    .iter()
                    .map(|f| SectionFrameRecord {
                        p: xyz(f.p),
                        leave: xyz(f.leave),
                        bend: xyz(f.bend),
                        bend_change: xyz(f.bend_change),
                    })
                    .collect()
            })
            .collect(),
        orders: [order(o0), order(o1)],
        crown: blend.crown(),
        motions: blend
            .motions()
            .iter()
            .map(|m| MotionRecord {
                origin: xyz(m.rotate_n_move.origin()),
                x_axis: xyz(m.rotate_n_move.x_axis()),
                y_axis: xyz(m.rotate_n_move.y_axis()),
                scale: m.scale.map(xyz),
            })
            .collect(),
        closed: blend.closed(),
        net: surface_record(form)?,
    })
}

/// The multi-section blend's surface a record holds, its definition kept on it, not yet
/// re-certified: [`section_blend_rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses
/// ([`SectionBlendRecord::validate`]); those of making the net.
pub fn section_blend_from_record(rec: &SectionBlendRecord) -> Result<Surface> {
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::sweep::section_blend::{EndOrder, Motion, SectionBlendDefinition, SectionFrame};
    rec.validate()
        .map_err(|e| SolidError::invalid_input(OP_SECTION_FROM, e.reason))?;
    let p = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let order = |o: EndOrderRecord| match o {
        EndOrderRecord::G0 => EndOrder::G0,
        EndOrderRecord::G1 => EndOrder::G1,
        EndOrderRecord::G2 => EndOrder::G2,
        EndOrderRecord::G3 => EndOrder::G3,
    };
    let sections = rec
        .sections
        .iter()
        .map(|section| {
            section
                .iter()
                .map(|f| SectionFrame {
                    p: p(f.p),
                    leave: p(f.leave),
                    bend: p(f.bend),
                    bend_change: p(f.bend_change),
                })
                .collect()
        })
        .collect();
    let motions = rec
        .motions
        .iter()
        .map(|m| Motion {
            rotate_n_move: Axis2Placement::from_stored(p(m.origin), p(m.x_axis), p(m.y_axis)),
            scale: m.scale.map(p),
        })
        .collect();
    let [o0, o1] = rec.orders;
    let definition =
        SectionBlendDefinition::from_parts(sections, [order(o0), order(o1)], rec.crown, motions)
            .closing(rec.closed);
    let mut net = Surface::from(surface_of(&rec.net)?);
    net.set_section_blend_definition(definition);
    Ok(net)
}

/// [`section_blend_from_record`] and the net re-certified against the definition
/// ([`crate::sweep::section_blend::SectionBlendDefinition::recertify`]): refused unless the
/// definition rebuilds it exactly.
///
/// # Errors
///
/// Those of [`section_blend_from_record`] and of the re-certification.
pub fn section_blend_rebuild(rec: &SectionBlendRecord) -> Result<Surface> {
    let net = section_blend_from_record(rec)?;
    if let Some(BlendRef::SectionBlend { blend, net: n }) = net.procedural_blend() {
        blend.recertify(n)?;
    }
    Ok(net)
}

const OP_FOOT_TO: &str = "surface::procedural_blend::convert::foot_blend_to_record";
const OP_FOOT_FROM: &str = "surface::procedural_blend::convert::foot_blend_from_record";

/// The record of a foot blend's section face (`blend::foot_blend`, a weld bead's, #15129): its
/// definition and its net, every number as the kernel stores it.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not a foot blend's, a net that is neither a B-spline
/// surface nor a plane, or a plane whose NURBS form does not read back as a plane;
/// `Unsupported` for a support with no NURBS form; those of the forms.
pub fn foot_blend_to_record(k: &Kernel, surface: &Surface) -> Result<FootBlendRecord> {
    use crate::blend::foot_blend::BeadEnd;
    let Some(BlendRef::FootBlend { blend, net }) = surface.procedural_blend() else {
        return Err(SolidError::invalid_input(
            OP_FOOT_TO,
            "the surface is not a foot blend's",
        ));
    };
    // the net as it is: a B-spline surface, or a plane by its NURBS form with the label,
    // written only where reading derives the plane back from the form
    let (net_kind, form) = match net.kind() {
        SurfaceKind::BSpline(form) => (SupportKindRecord::Free, surface_record(form)?),
        SurfaceKind::Plane(_) => {
            let SupportRecord::Nurbs {
                kind: SupportKindRecord::Plane,
                form,
                ..
            } = support_record(k, net, 1)?
            else {
                return Err(SolidError::invalid_input(
                    OP_FOOT_TO,
                    "a foot blend's plane does not read back from its NURBS form as a plane",
                ));
            };
            (SupportKindRecord::Plane, form)
        }
        _ => {
            return Err(SolidError::invalid_input(
                OP_FOOT_TO,
                "a foot blend's net is a B-spline surface or a plane",
            ))
        }
    };
    let parts = blend.parts();
    let [s1, s2] = &parts.supports;
    let end = |e: BeadEnd| match e {
        BeadEnd::Square => BeadEndRecord::Square,
        BeadEnd::Taper => BeadEndRecord::Taper,
        BeadEnd::Round => BeadEndRecord::Round,
    };
    let [e0, e1] = parts.ends;
    let xyz = |p: Point3| [p.x, p.y, p.z];
    let half =
        match parts.half {
            None => None,
            Some(h) => Some(u8::try_from(h).map_err(|_| {
                SolidError::invalid_input(OP_FOOT_TO, "a foot blend's half is 0 or 1")
            })?),
        };
    let (sagitta, second_half) = match parts.face {
        BeadFace::Arc(sagitta) => (sagitta, None),
        BeadFace::Halves([first, second]) => (first, Some(second)),
    };
    Ok(FootBlendRecord {
        supports: [support_record(k, s1, 1)?, support_record(k, s2, 1)?],
        sides: parts.sides,
        leader: curve_record(&parts.leader)?,
        interval: parts.interval,
        legs: parts.legs,
        sagitta,
        second_half,
        half,
        spans: parts.spans,
        ends: [end(e0), end(e1)],
        ramp: parts.ramp.map(|r| FootRampRecord {
            full: r.full,
            tip: r.tip,
            end: end(r.shape),
        }),
        tol: parts.tol,
        motions: parts
            .motions
            .iter()
            .map(|m| MotionRecord {
                origin: xyz(m.rotate_n_move.origin()),
                x_axis: xyz(m.rotate_n_move.x_axis()),
                y_axis: xyz(m.rotate_n_move.y_axis()),
                scale: m.scale.map(xyz),
            })
            .collect(),
        net: form,
        net_kind,
    })
}

/// A face's surface a record holds as a support: read back as every record's support is
/// ([`surface_of_support`]: its stored cone or cylinder, else derived from its label), or the
/// form.
fn face_surface_of(k: &Kernel, s: &SupportRecord) -> Result<Surface> {
    match s {
        SupportRecord::Nurbs {
            kind,
            form,
            revolution,
            plane,
        } => surface_of_support(
            k,
            *kind,
            surface_of(form)?,
            revolution.as_ref(),
            plane.as_ref(),
        ),
        SupportRecord::Blend(_) => Err(SolidError::invalid_input(
            OP_FOOT_FROM,
            "a foot blend's supports are faces",
        )),
    }
}

/// The foot blend's section face a record holds, its definition kept on it, not yet checked
/// against it: [`foot_blend_rebuild`] does that.
///
/// # Errors
///
/// `InvalidInput` for a record its structural check refuses ([`FootBlendRecord::validate`]) or
/// a support form, or the net's, not of its label's kind; those of making the supports, the
/// leader and the net.
pub fn foot_blend_from_record(k: &Kernel, rec: &FootBlendRecord) -> Result<Surface> {
    use crate::blend::foot_blend::BeadEnd;
    use crate::blend::foot_blend::{FootBlendDefinition, FootBlendParts, FootRamp};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::sweep::section_blend::Motion;
    rec.validate()
        .map_err(|e| SolidError::invalid_input(OP_FOOT_FROM, e.reason))?;
    let p = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let end = |e: BeadEndRecord| match e {
        BeadEndRecord::Square => BeadEnd::Square,
        BeadEndRecord::Taper => BeadEnd::Taper,
        BeadEndRecord::Round => BeadEnd::Round,
    };
    let [s1, s2] = &rec.supports;
    let [e0, e1] = rec.ends;
    let definition = FootBlendDefinition::from_parts(FootBlendParts {
        supports: [face_surface_of(k, s1)?, face_surface_of(k, s2)?],
        sides: rec.sides,
        leader: curve_of(&rec.leader)?,
        interval: rec.interval,
        legs: rec.legs,
        face: rec
            .second_half
            .map_or(BeadFace::Arc(rec.sagitta), |second| {
                BeadFace::Halves([rec.sagitta, second])
            }),
        spans: rec.spans.clone(),
        ends: [end(e0), end(e1)],
        ramp: rec.ramp.map(|r| FootRamp {
            full: r.full,
            tip: r.tip,
            shape: end(r.end),
        }),
        half: rec.half.map(usize::from),
        tol: rec.tol,
        motions: rec
            .motions
            .iter()
            .map(|m| Motion {
                rotate_n_move: Axis2Placement::from_stored(p(m.origin), p(m.x_axis), p(m.y_axis)),
                scale: m.scale.map(p),
            })
            .collect(),
    });
    let form = surface_of(&rec.net)?;
    let mut net = if rec.net_kind == SupportKindRecord::Plane {
        labelled(k, SupportKind::Plane, form)?
    } else {
        Surface::from(form)
    };
    net.set_foot_blend_definition(definition);
    Ok(net)
}

/// [`foot_blend_from_record`] and the net checked against the definition
/// ([`crate::blend::foot_blend::FootBlendDefinition::recertify`]): refused unless the
/// definition rebuilds it, to rounding.
///
/// # Errors
///
/// Those of [`foot_blend_from_record`] and of the check.
pub fn foot_blend_rebuild(k: &Kernel, rec: &FootBlendRecord) -> Result<Surface> {
    let net = foot_blend_from_record(k, rec)?;
    if let Some(blend) = net.procedural_blend() {
        blend.recertify(k)?;
    }
    Ok(net)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-degree cone reads back as the axis, radius and semi-angle it was built with.
    /// A placement the patch does not lie on contributes no surface.
    #[test]
    fn a_one_degree_cone_keeps_the_axis_it_was_built_with() {
        use crate::nurbs::knots::Side;
        use crate::surface::cone::Cone;
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        let origin = Point3::new(1000.0, 500.0, 40.0);
        let mut cone = Cone::new_bounded(
            origin,
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            28.5,
            33.0,
            0.0,
            1.0,
            8.0,
            false,
            false,
            false,
        );
        cone.make_nurb(&k).unwrap();
        let built = cone.rev.position.origin();
        let want_radius = cone.base_radius;
        let want_angle = cone.semi_angle_deg;
        let want_x = cone.rev.position.x_axis();
        let surface = Surface::from(cone);
        let rec = nurbs_record(&k, &surface, 1, true).unwrap();
        let SupportRecord::Nurbs {
            kind,
            form,
            revolution: Some(revolution),
            ..
        } = rec
        else {
            panic!("the cone was not stored");
        };
        assert_eq!(kind, SupportKindRecord::Cone);
        let back = surface_of_support(
            &k,
            SupportKindRecord::Cone,
            surface_of(&form).unwrap(),
            Some(&revolution),
            None,
        )
        .unwrap();
        let read = AnalyticSupport::of(&back).unwrap();
        let AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        } = read
        else {
            panic!("the support did not read back as a cone");
        };
        assert!(
            (placement.origin() - built).length() < 1e-9,
            "origin moved from {built:?} to {:?}",
            placement.origin()
        );
        assert!(
            (placement.x_axis() - want_x).length() < 1e-9,
            "x axis moved to {:?}",
            placement.x_axis()
        );
        assert!((base_radius - want_radius).abs() < 1e-9);
        assert!((semi_angle_deg - want_angle).abs() < 1e-9);
        let nurbs = surface_of(&form).unwrap();
        let mut forged = revolution;
        forged.origin[0] += 1.0;
        let refused = proved_revolution(&k, &nurbs, SupportKindRecord::Cone, &forged).unwrap();
        assert!(
            refused.is_none(),
            "a centre the patch does not lie on was used"
        );

        // A one-degree cylinder: semi-angle 0, the same placement and radius.
        let mut cylinder = Cone::new_cylinder_bounded(
            origin,
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
            28.5,
            0.0,
            1.0,
            8.0,
            false,
            false,
            false,
        );
        cylinder.make_nurb(&k).unwrap();
        let cyl_origin = cylinder.rev.position.origin();
        let cyl = Surface::from(cylinder);
        let rec = nurbs_record(&k, &cyl, 1, true).unwrap();
        let SupportRecord::Nurbs {
            kind,
            form,
            revolution: Some(revolution),
            ..
        } = rec
        else {
            panic!("the cylinder was not stored");
        };
        assert_eq!(kind, SupportKindRecord::Cylinder);
        assert_eq!(revolution.semi_angle_deg, 0.0);
        let back = surface_of_support(
            &k,
            SupportKindRecord::Cylinder,
            surface_of(&form).unwrap(),
            Some(&revolution),
            None,
        )
        .unwrap();
        let AnalyticSupport::Cylinder { placement, radius } = AnalyticSupport::of(&back).unwrap()
        else {
            panic!("the support did not read back as a cylinder");
        };
        assert!((placement.origin() - cyl_origin).length() < 1e-9);
        assert!((radius - 28.5).abs() < 1e-9);

        // SolidCraft #26082: a cylinder whose sweep starts 90° from its placement's x-axis
        // must round-trip with consistent STEP points and NURBS normals (not 90° out of phase).
        let rot_origin = Point3::new(18.8, 5.55, 1.75);
        let rot_x = Point3::new(0.0, 0.0, 1.0);
        let rot_y = Point3::new(1.0, 0.0, 0.0);
        let rot_z = rot_x.cross(rot_y);
        let mut rot_cyl = Cone::new_cylinder_bounded(
            rot_origin, rot_x, rot_y, 0.85, 90.0, 270.0, 3.0, false, false, false,
        );
        rot_cyl.make_nurb(&k).unwrap();
        let rot_surf = Surface::from(rot_cyl);
        let rec = nurbs_record(&k, &rot_surf, 1, true).unwrap();
        let SupportRecord::Nurbs {
            kind: SupportKindRecord::Cylinder,
            form,
            revolution: Some(revolution),
            ..
        } = rec
        else {
            panic!("quarter-rotated cylinder was not stored with its revolution record");
        };
        let back = surface_of_support(
            &k,
            SupportKindRecord::Cylinder,
            surface_of(&form).unwrap(),
            Some(&revolution),
            None,
        )
        .unwrap();
        let dom = surface_of(&form).unwrap().natural_uv_domain();
        for fu in [0.1, 0.5, 0.9] {
            let uv = dom.evaluate(fu, 0.5);
            let pt = back.evaluate_point(&k, uv).unwrap();
            let n = back
                .evaluate_normal(&k, uv, Side::Right, Side::Right)
                .unwrap();
            let radial = (pt - rot_origin) - rot_z * (pt - rot_origin).dot(rot_z);
            let unit_radial = radial / radial.length();
            assert!(
                n.dot(unit_radial).abs() > 0.999_999,
                "quarter-rotated cylinder normal disagrees with point: dot={}",
                n.dot(unit_radial)
            );
        }
    }

    /// SolidCraft #24772: a wide planar patch (such as a ±2000 or asymmetric [1000, 5000] sheet
    /// tilted at 60°) keeps the exact placement and parameter scales it was built with when
    /// round-tripped through a support record, and refuses a forged placement that disagrees
    /// with its NURBS form.
    #[test]
    fn a_wide_plane_keeps_the_placement_it_was_built_with() {
        use crate::geom::extent2d::Extent2d;
        use crate::math::Vec2;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let x_dir = Point3::new(0.0, 0.0, -1.0);
        let y_dir = Point3::new(-0.866_025_403_784_438_6, 0.500_000_000_000_000_1, 0.0);
        let normal = x_dir.cross(y_dir);
        let origin = normal * 2.5;
        for dom in [
            Extent2d::from_points(Point2::new(-2000.0, -2000.0), Point2::new(2000.0, 2000.0)),
            Extent2d::from_points(Point2::new(1000.0, 1000.0), Point2::new(5000.0, 5000.0)),
        ] {
            let mut pl = Plane::new(origin, x_dir, y_dir, Vec2::new(1.0, 1.0), &dom);
            pl.make_nurb().unwrap();
            let built_pos = *pl.position();
            let built_scale = pl.uv_scale();
            let surface = Surface::from(pl);
            let rec = nurbs_record(&k, &surface, 1, true).unwrap();
            let SupportRecord::Nurbs {
                kind,
                form,
                revolution: None,
                plane: Some(stored_plane),
            } = rec
            else {
                panic!("the plane was not stored: {rec:?}");
            };
            assert_eq!(kind, SupportKindRecord::Plane);
            let back = surface_of_support(
                &k,
                SupportKindRecord::Plane,
                surface_of(&form).unwrap(),
                None,
                Some(&stored_plane),
            )
            .unwrap();
            let AnalyticSupport::Plane {
                placement,
                uv_scale,
                ..
            } = AnalyticSupport::of(&back).unwrap()
            else {
                panic!("the support did not read back as a plane");
            };
            assert_eq!(placement.origin(), built_pos.origin());
            assert_eq!(placement.x_axis(), built_pos.x_axis());
            assert_eq!(placement.y_axis(), built_pos.y_axis());
            assert_eq!(uv_scale, built_scale);

            let nurbs = surface_of(&form).unwrap();
            let mut forged = stored_plane;
            forged.origin[0] += 1.0;
            let refused = proved_plane(&k, &nurbs, SupportKindRecord::Plane, &forged).unwrap();
            assert!(refused.is_none(), "a forged plane placement was accepted");
        }
    }

    /// `x` moved by its last bit.
    fn nudge(x: &mut f64) {
        *x = f64::from_bits(x.to_bits() + 1);
    }

    /// One change to a record, with what it changes.
    type Change<R> = (String, Box<dyn Fn(&mut R)>);

    fn change<R>(what: impl Into<String>, make: impl Fn(&mut R) + 'static) -> Change<R> {
        (what.into(), Box::new(make))
    }

    /// `changes` to a part of a record that `part` finds.
    fn within<R: 'static, P: 'static>(
        name: &str,
        part: fn(&mut R) -> &mut P,
        changes: Vec<Change<P>>,
    ) -> Vec<Change<R>> {
        changes
            .into_iter()
            .map(|(what, make)| change(format!("{name}: {what}"), move |r| make(part(r))))
            .collect()
    }

    /// Every number of the `n` that `slot` finds, each moved by its last bit.
    fn nudges<R: 'static>(
        name: &str,
        n: usize,
        slot: fn(&mut R, usize) -> &mut f64,
    ) -> Vec<Change<R>> {
        (0..n)
            .map(|i| change(format!("{name} {i}"), move |r| nudge(slot(r, i))))
            .collect()
    }

    fn curve_changes() -> Vec<Change<NurbsCurveRecord>> {
        type C = NurbsCurveRecord;
        vec![
            change("dim", |c: &mut C| c.dim += 1),
            change("points_3d", |c: &mut C| c.points_3d = !c.points_3d),
            change("degree", |c: &mut C| c.degree += 1),
            change("a knot", |c: &mut C| nudge(&mut c.knots[1])),
            change("a knot more", |c: &mut C| c.knots.push(1.0)),
            change("a coordinate", |c: &mut C| nudge(&mut c.points[1][2])),
            change("a zero's sign", |c: &mut C| c.points[0][0] = -0.0),
            change("a point more", |c: &mut C| c.points.push([1.0; 3])),
            change("weights", |c: &mut C| {
                c.weights = Some(vec![1.0; c.points.len()]);
            }),
            change("a weight", |c: &mut C| {
                c.weights = Some(vec![1.0; c.points.len()]);
                nudge(&mut c.weights.as_mut().unwrap()[0]);
            }),
        ]
    }

    fn surface_changes() -> Vec<Change<NurbsSurfaceRecord>> {
        type S = NurbsSurfaceRecord;
        vec![
            change("u_degree", |s: &mut S| s.u_degree += 1),
            change("v_degree", |s: &mut S| s.v_degree += 1),
            change("u_count", |s: &mut S| s.u_count += 1),
            change("v_count", |s: &mut S| s.v_count += 1),
            change("a u knot", |s: &mut S| nudge(&mut s.u_knots[1])),
            change("a v knot", |s: &mut S| nudge(&mut s.v_knots[1])),
            // the same numbers in the same order, one of them in the other list
            change("the last u knot is the first v knot", |s: &mut S| {
                let knot = s.u_knots.pop().unwrap();
                s.v_knots.insert(0, knot);
            }),
            change("a coordinate", |s: &mut S| nudge(&mut s.points[1][2])),
            change("a zero's sign", |s: &mut S| s.points[0][0] = -0.0),
            change("a point more", |s: &mut S| s.points.push([1.0; 3])),
            change("weights", |s: &mut S| {
                s.weights = Some(vec![1.0; s.points.len()]);
            }),
            change("a weight", |s: &mut S| {
                s.weights = Some(vec![1.0; s.points.len()]);
                nudge(&mut s.weights.as_mut().unwrap()[0]);
            }),
        ]
    }

    fn support_changes() -> Vec<Change<SupportRecord>> {
        fn form(s: &mut SupportRecord) -> &mut NurbsSurfaceRecord {
            match s {
                SupportRecord::Nurbs { form, .. } => form,
                SupportRecord::Blend(blend) => &mut blend.net,
            }
        }
        /// The support's axis, first made where it has none.
        fn axis(s: &mut SupportRecord) -> &mut RevolutionRecord {
            let SupportRecord::Nurbs { revolution, .. } = s else {
                panic!("the support is a blend");
            };
            revolution.get_or_insert(RevolutionRecord {
                origin: [1.0; 3],
                x_axis: [1.0; 3],
                y_axis: [1.0; 3],
                radius: 1.0,
                semi_angle_deg: 1.0,
            })
        }
        /// The support's plane, first made where it has none.
        fn placement(s: &mut SupportRecord) -> &mut PlaneSupportRecord {
            let SupportRecord::Nurbs { plane, .. } = s else {
                panic!("the support is a blend");
            };
            plane.get_or_insert(PlaneSupportRecord {
                origin: [1.0; 3],
                x_axis: [1.0; 3],
                y_axis: [1.0; 3],
                uv_scale: [1.0; 2],
            })
        }
        let mut all = within("form", form, surface_changes());
        // (every kind but the supports' own, `Free`)
        for to in [
            SupportKindRecord::Plane,
            SupportKindRecord::Cylinder,
            SupportKindRecord::Cone,
            SupportKindRecord::Sphere,
            SupportKindRecord::Torus,
        ] {
            all.push(change(format!("kind {to:?}"), move |s| {
                if let SupportRecord::Nurbs { kind, .. } = s {
                    *kind = to;
                }
            }));
        }
        all.push(change("an axis", |s| {
            axis(s);
        }));
        all.extend(nudges("axis number", 11, |s, i| {
            let a = axis(s);
            match i {
                0..=2 => &mut a.origin[i],
                3..=5 => &mut a.x_axis[i - 3],
                6..=8 => &mut a.y_axis[i - 6],
                9 => &mut a.radius,
                _ => &mut a.semi_angle_deg,
            }
        }));
        all.push(change("a plane", |s| {
            placement(s);
        }));
        all.extend(nudges("plane number", 11, |s, i| {
            let p = placement(s);
            match i {
                0..=2 => &mut p.origin[i],
                3..=5 => &mut p.x_axis[i - 3],
                6..=8 => &mut p.y_axis[i - 6],
                _ => &mut p.uv_scale[i - 9],
            }
        }));
        all
    }

    fn chamfer_changes() -> Vec<Change<Option<ChamferRecord>>> {
        let mut all = Vec::new();
        for (name, size) in [
            ("distances", ChamferSizeRecord::Distances([1.0, 2.0])),
            ("first distance", ChamferSizeRecord::Distances([1.5, 2.0])),
            ("second distance", ChamferSizeRecord::Distances([1.0, 2.5])),
            (
                "distance and angle",
                ChamferSizeRecord::DistanceAngle {
                    distance: 1.0,
                    angle: 2.0,
                },
            ),
            (
                "the distance",
                ChamferSizeRecord::DistanceAngle {
                    distance: 1.5,
                    angle: 2.0,
                },
            ),
            (
                "the angle",
                ChamferSizeRecord::DistanceAngle {
                    distance: 1.0,
                    angle: 2.5,
                },
            ),
            ("chord", ChamferSizeRecord::Chord(1.0)),
            ("the chord", ChamferSizeRecord::Chord(1.5)),
        ] {
            for kind in [ChamferKindRecord::Offsets, ChamferKindRecord::Setbacks] {
                for wedge in [1.0, 1.5] {
                    all.push(change(
                        format!("{name}, {kind:?}, wedge {wedge}"),
                        move |c: &mut Option<ChamferRecord>| {
                            *c = Some(ChamferRecord { size, wedge, kind });
                        },
                    ));
                }
            }
        }
        all
    }

    /// Each of `changes`, made alone to `record`, gives a key of its own, and the unchanged record
    /// gives its key again.
    fn assert_each_change_has_its_key<R: Content + Clone>(
        kind: Proof,
        record: &R,
        changes: &[Change<R>],
    ) {
        let k = Kernel::default();
        let key = proof_key(&k, kind, record).unwrap();
        assert_eq!(proof_key(&k, kind, &record.clone()), Some(key));
        let mut seen = std::collections::HashMap::from([(key, "the record itself")]);
        for (what, make) in changes {
            let mut changed = record.clone();
            make(&mut changed);
            let key = proof_key(&k, kind, &changed).unwrap();
            if let Some(other) = seen.insert(key, what) {
                panic!("one key for two records: {what}, and {other}");
            }
        }
    }

    /// The record of a round between two planes, of order 2.
    fn round_record() -> ProceduralBlendRecord {
        let (k, pb) = crate::surface::extend::test_support::round_blend(2, false);
        to_record(&k, &pb).unwrap()
    }

    /// The key of a record is its content's digest: the same record and kind give the same key,
    /// another kind another, and a kernel that keeps no memo none.
    #[test]
    fn a_proof_key_is_the_digest_of_the_records_content() {
        let mut k = Kernel::default();
        let record = round_record();
        let a = proof_key(&k, PROOF_PROCEDURAL, &record);
        assert!(a.is_some());
        assert_eq!(a, proof_key(&k, PROOF_PROCEDURAL, &record.clone()));
        assert_ne!(a, proof_key(&k, PROOF_EXACT, &record));
        k.memoize_curve_caches = false;
        assert_eq!(proof_key(&k, PROOF_PROCEDURAL, &record), None);
    }

    /// No two procedural blends' records that differ in one field, by as little as a double's last
    /// bit, share a key: a proof is never taken for another blend.
    #[test]
    fn a_change_to_any_field_of_a_blends_record_changes_its_key() {
        type R = ProceduralBlendRecord;
        let record = round_record();
        let nested = Box::new(record.clone());
        let mut nested_moved = nested.clone();
        nudge(&mut nested_moved.definition.bound);
        let law = record.definition.leader.clone();
        let with_law = law.clone();
        let mut changes: Vec<Change<R>> = vec![
            change("order", |r: &mut R| r.definition.order += 1),
            change("swapped", |r: &mut R| {
                r.definition.map.swapped = !r.definition.map.swapped;
            }),
            change("radius at the edge", |r: &mut R| {
                r.definition.radius = RadiusRecord::Edge;
            }),
            change("equal setbacks", |r: &mut R| {
                r.definition.radius = RadiusRecord::EqualSetback;
            }),
            change("radius law", move |r: &mut R| {
                r.definition.radius = RadiusRecord::Law(with_law.clone());
            }),
            change("a blend as support", move |r: &mut R| {
                r.definition.supports[0] = SupportRecord::Blend(nested.clone());
            }),
            change("a number of a blend as support", move |r: &mut R| {
                r.definition.supports[0] = SupportRecord::Blend(nested_moved.clone());
            }),
        ];
        changes.extend(curve_changes().into_iter().map(|(what, make)| {
            let mut law = law.clone();
            make(&mut law);
            change(format!("radius law: {what}"), move |r: &mut R| {
                r.definition.radius = RadiusRecord::Law(law.clone());
            })
        }));
        changes.extend(nudges("number", 10, |r: &mut R, i| {
            let d = &mut r.definition;
            match i {
                0 | 1 => &mut d.sides[i],
                2 | 3 => match &mut d.radius {
                    RadiusRecord::Constant { offsets } => &mut offsets[i - 2],
                    other => panic!("not a constant radius: {other:?}"),
                },
                4 => &mut d.thumbweight,
                5 => &mut d.bound,
                6 | 7 => &mut d.map.a[i - 6],
                _ => &mut d.map.b[i - 8],
            }
        }));
        changes.extend(within(
            "first support",
            |r: &mut R| &mut r.definition.supports[0],
            support_changes(),
        ));
        changes.extend(within(
            "second support",
            |r: &mut R| &mut r.definition.supports[1],
            support_changes(),
        ));
        changes.extend(within(
            "leader",
            |r: &mut R| &mut r.definition.leader,
            curve_changes(),
        ));
        changes.extend(within(
            "first seed",
            |r: &mut R| &mut r.definition.seeds[0],
            curve_changes(),
        ));
        changes.extend(within(
            "second seed",
            |r: &mut R| &mut r.definition.seeds[1],
            curve_changes(),
        ));
        changes.extend(within(
            "chamfer",
            |r: &mut R| &mut r.definition.chamfer,
            chamfer_changes(),
        ));
        changes.extend(within("net", |r: &mut R| &mut r.net, surface_changes()));
        assert_each_change_has_its_key(PROOF_PROCEDURAL, &record, &changes);
    }

    /// As [`a_change_to_any_field_of_a_blends_record_changes_its_key`], for an exact round's.
    #[test]
    fn a_change_to_any_field_of_an_exact_rounds_record_changes_its_key() {
        type R = ExactRoundRecord;
        let blend = round_record();
        let leader = blend.definition.leader;
        let record = ExactRoundRecord {
            class: ExactClassRecord::Line,
            supports: blend.definition.supports,
            radius: 2.0,
            order: 1,
            leader: None,
            inputs: ClassInputsRecord {
                uv: [[1.0; 2]; 2],
                offsets: [1.0; 2],
                centre: [1.0; 3],
                tol: 1.0,
                ball_on_collapsed: false,
                radii_can_change: false,
            },
            chamfer: None,
            leader_map: LeaderMapRecord {
                a: 1.0,
                b: 1.0,
                along_v: false,
            },
            net: ExactNetRecord {
                kind: ExactNetKindRecord::Plane,
                form: blend.net,
            },
        };
        let with_leader = leader.clone();
        let mut changes: Vec<Change<R>> = vec![
            change("order", |r: &mut R| r.order += 1),
            change("ball_on_collapsed", |r: &mut R| {
                r.inputs.ball_on_collapsed = true;
            }),
            change("radii_can_change", |r: &mut R| {
                r.inputs.radii_can_change = true;
            }),
            change("along_v", |r: &mut R| r.leader_map.along_v = true),
            change("a leader", move |r: &mut R| {
                r.leader = Some(with_leader.clone());
            }),
        ];
        changes.extend(curve_changes().into_iter().map(|(what, make)| {
            let mut leader = leader.clone();
            make(&mut leader);
            change(format!("leader: {what}"), move |r: &mut R| {
                r.leader = Some(leader.clone());
            })
        }));
        for class in [
            ExactClassRecord::Circle,
            ExactClassRecord::Point,
            ExactClassRecord::Chord,
            ExactClassRecord::Conic,
            ExactClassRecord::ConicPair,
            ExactClassRecord::NodalQuartic,
        ] {
            changes.push(change(format!("class {class:?}"), move |r: &mut R| {
                r.class = class;
            }));
        }
        for kind in [
            ExactNetKindRecord::Cylinder,
            ExactNetKindRecord::Cone,
            ExactNetKindRecord::Sphere,
            ExactNetKindRecord::Torus,
            ExactNetKindRecord::Revolution,
            ExactNetKindRecord::BallPatch,
            ExactNetKindRecord::BSpline,
        ] {
            changes.push(change(format!("net {kind:?}"), move |r: &mut R| {
                r.net.kind = kind;
            }));
        }
        changes.extend(nudges("number", 13, |r: &mut R, i| match i {
            0 => &mut r.radius,
            1..=4 => &mut r.inputs.uv[(i - 1) / 2][(i - 1) % 2],
            5 | 6 => &mut r.inputs.offsets[i - 5],
            7..=9 => &mut r.inputs.centre[i - 7],
            10 => &mut r.inputs.tol,
            11 => &mut r.leader_map.a,
            _ => &mut r.leader_map.b,
        }));
        changes.extend(within(
            "first support",
            |r: &mut R| &mut r.supports[0],
            support_changes(),
        ));
        changes.extend(within(
            "second support",
            |r: &mut R| &mut r.supports[1],
            support_changes(),
        ));
        changes.extend(within(
            "chamfer",
            |r: &mut R| &mut r.chamfer,
            chamfer_changes(),
        ));
        changes.extend(within(
            "net",
            |r: &mut R| &mut r.net.form,
            surface_changes(),
        ));
        assert_each_change_has_its_key(PROOF_EXACT, &record, &changes);
    }

    /// tangency-labs/solidcraft#38239: a blend whose net has no weights and was proved with room
    /// is not proved again where its record is read, though the body's arrays give each point a
    /// weight of 1 on the way. Proved without room, or on another kernel, or with a point moved or
    /// a weight that is not 1, it is. The net is a stand-in that no proof passes, so a read let
    /// through took the proof the writer kept.
    #[test]
    fn a_net_read_back_with_weights_of_one_is_proved_again_only_without_room() {
        let (_, mut pb) = crate::surface::extend::test_support::round_blend(2, false);
        for room in [true, false] {
            pb.def.proved_with_room = room;
            let plain = surface_record(&pb.net).unwrap();
            assert_eq!(plain.weights, None, "the net as made has no weights");
            let surface = Surface::from(pb.clone());
            let k = Kernel::default();
            let definition = face_definition(&k, &surface).unwrap().unwrap();
            let proofs = |k: &Kernel, net: &NurbsSurfaceRecord| {
                let before = k.work_counters.blends_recertified();
                let net = Surface::from(surface_of(net).unwrap());
                let made = definition_surface(k, &definition, &net).is_ok_and(|s| s.is_ok());
                (made, k.work_counters.blends_recertified() - before)
            };
            let mut ones = plain.clone();
            ones.weights = Some(vec![1.0; ones.points.len()]);
            assert_eq!(proofs(&k, &plain), (true, 0), "room {room}: as made");
            let read = if room { (true, 0) } else { (false, 1) };
            assert_eq!(proofs(&k, &ones), read, "room {room}: weights of 1");
            assert_eq!(proofs(&Kernel::default(), &ones), (false, 1), "elsewhere");
            let mut moved = ones.clone();
            moved.points[0][0] += 1e-9;
            assert_eq!(proofs(&k, &moved), (false, 1), "room {room}: moved");
            if let Some(w) = ones.weights.as_mut().and_then(|w| w.first_mut()) {
                *w = 1.0 + f64::EPSILON;
            }
            assert_eq!(proofs(&k, &ones), (false, 1), "room {room}: heavier");
        }
    }

    /// solidcore#3551: a record of megabytes (a dense net's) is proved once and found again, where
    /// its text key was larger than the old 8 MiB cap and never kept.
    #[test]
    fn a_record_of_megabytes_is_proved_once() {
        let k = Kernel::default();
        // 16 MiB of weights and 48 MiB of points, past the old cap on its own
        let count = 1 << 21;
        let record = NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: count >> 1,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.1; (count >> 1) as usize + 2],
            points: vec![[0.1; 3]; count as usize],
            weights: Some(vec![0.1; count as usize]),
        };
        let mut proofs = 0;
        let first = proved_remembered(&k, PROOF_PROCEDURAL, &record, || {
            proofs += 1;
            Ok(0.25)
        })
        .unwrap();
        let again = proved_remembered(&k, PROOF_PROCEDURAL, &record, || {
            proofs += 1;
            Ok(0.5)
        })
        .unwrap();
        assert_eq!((first, again, proofs), (0.25, 0.25, 1));
    }

    /// The record conversion's named causes keep the status of the phrase causes they replaced
    /// (a site whose status differs from the cause's own keeps it through `with_status`), with
    /// the kind their condition is: the caller's blend, curve or surface, or a surface kind the
    /// conversion has no code for.
    #[test]
    fn the_record_conversion_causes_keep_the_status_they_replaced() {
        use crate::error::surface::SurfaceFailure;
        use crate::error::ErrorKind;
        let no_nurb = Failure::new(OP_TO, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error();
        let samples = [
            (
                no_nurb,
                SurfaceFailure::NoNurb,
                SM_ERR,
                ErrorKind::InvalidInput,
            ),
            (
                SolidError::surface(OP_TO, SurfaceFailure::CurveWithoutNurb),
                SurfaceFailure::CurveWithoutNurb,
                SM_ERR,
                ErrorKind::InvalidInput,
            ),
            (
                SolidError::surface(OP_TO, SurfaceFailure::CurveDimensionTooLarge),
                SurfaceFailure::CurveDimensionTooLarge,
                SM_ERR,
                ErrorKind::InvalidInput,
            ),
            (
                SolidError::surface(OP_CORNER_TO, SurfaceFailure::NoBSplineForm),
                SurfaceFailure::NoBSplineForm,
                SM_ERR,
                ErrorKind::Unsupported,
            ),
        ];
        for (typed, failure, code, kind) in samples {
            assert_eq!(typed.sm_status(), Some(code), "{typed:?}");
            assert_eq!(typed.upstream_status(), Some(code), "{typed:?}");
            assert_eq!(typed.kind(), kind, "{typed:?}");
            assert_eq!(typed.entity(), None, "{typed:?}");
            assert!(!typed.is_defect(), "{typed:?}");
            assert_eq!(typed.surface_failure(), Some(&failure));
        }
    }

    /// The rebuild refusal keeps the face and status the bare status named, and the rebuild's
    /// own error as its cause.
    #[test]
    fn the_rebuild_refusal_keeps_its_face_and_cause() {
        use crate::error::surface::SurfaceFailure;
        let face = EntityRef::Face(FaceId::from_index(3));
        let why = SolidError::invalid_input(OP_FROM, "its parametrization is singular");
        let typed = Failure::new(OP_FACE, SurfaceFailure::RecordDoesNotRebuild)
            .at(face)
            .caused_by(why.clone())
            .into_error();
        let before = SolidError::Upstream {
            operation: OP_FACE,
            code: crate::error::SM_ERR_INVALID_INPUT,
            entity: Some(face),
        };
        assert_eq!(typed.sm_status(), before.sm_status());
        assert_eq!(typed.upstream_status(), before.upstream_status());
        assert_eq!(typed.kind(), before.kind());
        assert_eq!(typed.operation(), before.operation());
        assert_eq!(typed.entity(), Some(face));
        assert_eq!(typed.is_status_answer(), before.is_status_answer());
        assert_eq!(typed.cause(), Some(&why));
    }
}
