//! A weld bead's end on the foot blend: the faces it holds, the edge use it reads, the pair
//! of faces it is built between.

use crate::blend::blend_refusal::setback_below_resolution;
use crate::blend::fillet_exact::ClassInputs;
use crate::blend::fillet_executive::p1::is_radius_supported;
use crate::blend::fillet_executive::NoRoomReason;
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, WeldGap};
use crate::error::{
    Failure, Fit, FitMeasure, Result, Site, SolidError, TargetEdge, TargetFace, TargetVertex,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Vec2;
use crate::math::EFF_ZERO_RAD;
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::primitive::api_curves::create_line_segment;
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::bead::{BeadArc, BeadDefinition, BeadSpan};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::surface::procedural_blend::exact::ExactRound;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::sweep::api_brep::create_linear_sweep;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId};

pub const OP: &str = "blend::weld_bead";

/// The parameters of `surface` (over `domain`) nearest `point`, from `near` when given;
/// `None` where the drop finds none.
///
/// # Errors
///
/// Those of the drop.
pub fn dropped(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    near: Option<Point2>,
) -> Result<Option<Point2>> {
    let d = surface.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        point,
        domain,
        &crate::surface::surface::p5::DropPointOptions {
            guess_uv: near,
            ..crate::surface::surface::p5::DropPointOptions::default()
        },
    )?;
    Ok(d.success.then_some(d.result_uv))
}

/// Whether `uv`, parameters of the support of `face`, lies on `face` of `target`, its boundary
/// included, by the kernel's classification, leaving `target` as it came in. Where every trim
/// curve the classification visits is already made it reads the part
/// ([`crate::query::face::p2::point_classify_prepared`]). Where one is not (a part saved
/// without some edge uses' uv curves), the classification would make it in the part, so it
/// runs on an exact copy of the part, which is then dropped
/// ([`Brep::with_rollback_untouched`], [`crate::query::face::p2::point_classify`]): one copy
/// per point classified, so each answer is the same whatever was classified before it (a copy
/// kept between points would carry the trims and the trim cache the earlier points made, which
/// the classification reads first).
///
/// # Errors
///
/// Those of the classification and of the copy.
pub fn face_holds(k: &Kernel, target: &mut Brep, face: FaceId, uv: Point2) -> Result<bool> {
    use crate::intersect::point_class::{PointClassType as C, PointClassification};
    use crate::query::face::p2::{point_classify, point_classify_prepared, PointClassifyOptions};
    let tolerance = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT);
    let zone = target.face(face)?.tolerance;
    let options = || PointClassifyOptions {
        src_zone_tol_3d: zone,
        use_uv_classification: true,
        ..PointClassifyOptions::default()
    };
    let mut classification = PointClassification::new(tolerance);
    match point_classify_prepared(k, target, face, uv, &mut classification, options()) {
        Ok(()) => {
            return Ok(matches!(
                classification.point_class(),
                C::Face | C::Edge | C::Vertex | C::Edgeuse
            ));
        }
        Err(e) if e.is_unported() => {}
        Err(e) => return Err(e),
    }
    target.with_rollback_untouched(
        |copy| {
            let mut classification = PointClassification::new(tolerance);
            point_classify(k, copy, face, uv, &mut classification, options())?;
            Ok(matches!(
                classification.point_class(),
                C::Face | C::Edge | C::Vertex | C::Edgeuse
            ))
        },
        |_| false,
    )
}

/// One face of a bead's pair, read at a station of its edge ([`bead_pair`]).
#[derive(Debug, Clone, Copy)]
pub struct PairSide {
    /// The face.
    pub face: FaceId,
    /// Its edge use the bead's side is read on: on the void's side, its face's normal toward
    /// the other face of the pair.
    pub eu: EdgeuseId,
    /// The unit direction from the edge into the face, square to the edge use's tangent.
    pub into: Vec3,
    /// The face use's normal there, as the surface gives it.
    pub normal: Vec3,
    /// The point's parameters on the face's surface.
    pub uv: Point2,
}

/// Edge use `eu` of `target` at its edge's curve parameter `t` (clamped to the edge's
/// interval), the part only read: `(into, normal, uv)`, the unit direction from the edge into
/// the face (the face use's normal crossed with the edge use's tangent), that normal, and the
/// point's parameters on the face's surface: from the edge use's uv trim where it has one whose
/// point lies over the edge's (within twice the edge's tolerance, measured square to the
/// surface's normal), else the edge's point dropped onto the surface. These are the readings
/// of [`crate::topology::edgeuse::p3::evaluate_binormal`] in 3D, which builds the face's trimmed
/// surface cache where the edge use has no uv trim, and so attaches uv trims to the face's edge
/// uses that had none: the part's file would change.
///
/// shortcut: no step-off where the tangent or the normal vanishes (refused); upgrade if a
/// joint's middle or a check station can land on a degenerate point of its curve or surface
///
/// # Errors
///
/// Native invalid input for an edge use with no edge or face, an edge with no curve, a face
/// with no surface, a point that does not drop onto the surface, and a zero tangent or
/// normal there; those of the evaluations.
pub fn read_edge_use(
    k: &Kernel,
    target: &Brep,
    eu: EdgeuseId,
    t: f64,
) -> Result<(Vec3, Vec3, Point2)> {
    let edge_id = eu1::edge(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no edge"))?;
    let face = eu1::face(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no face"))?;
    let record = target.edge(edge_id)?;
    let curve = record
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
    let t = record.interval.clamp_value(t);
    let tol = 2.0 * record.tolerance;
    let at = curve.evaluate(k, t, 1, true, true)?;
    let (Some(&point), Some(&d)) = (at.first(), at.get(1)) else {
        return Err(SolidError::invalid_input(
            OP,
            "the edge's curve gave no point or no tangent",
        ));
    };
    let tangent = if eu1::orientation(target, eu)? == OrientType::Opposite {
        -d
    } else {
        d
    };
    let face_record = target.face(face)?;
    let surface = face_record
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
    let normal_at = |uv: Point2| surface.evaluate_normal(k, uv, Side::Left, Side::Left);
    let trimmed = match eu1::uv_trim_curve(target, eu)?.0 {
        Some(trim) => {
            let p = trim.evaluate_point(k, trim.natural_interval().clamp_value(t))?;
            Some(face_record.uv_domain.clamp_point(Point2::new(p.x, p.y)))
        }
        None => None,
    };
    // the trim's point, where it lies over the edge's: the gap square to the surface's normal
    let over = |uv: Point2| -> Result<bool> {
        if tol <= 0.0 {
            return Ok(true);
        }
        let on = surface
            .evaluate(k, uv, 0, 0, EvaluateFlags::default())?
            .first()
            .and_then(|r| r.first())
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "the face's surface gave no point"))?;
        let n = normal_at(uv)?.unitize()?;
        let gap = point - on;
        Ok((gap - n * gap.dot(n)).length() < tol)
    };
    let uv = match trimmed {
        Some(uv) if over(uv)? => uv,
        _ => {
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            dropped(k, surface, &domain, point, trimmed)?.ok_or_else(|| {
                SolidError::invalid_input(OP, "the edge's point does not drop onto its face")
            })?
        }
    };
    let mut normal = normal_at(uv)?;
    let use_of_face = eu1::faceuse(target, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge use with no face use"))?;
    if target.faceuse(use_of_face)?.orientation == OrientType::Opposite {
        normal = -normal;
    }
    // into the face on the edge use's left, as the evaluation's binormal
    let into = normal.cross(tangent).unitize()?;
    Ok((into, normal, uv))
}

/// The two faces a bead along `edge_id` of `target` lies between, read at its curve parameter
/// `t`, the part only read: `pair` in its order (the first is the one the first leg runs
/// along), or the edge's two faces in the order of its edge uses. Of each face's edge uses on
/// the void's side (the infinite region's shell: one on a solid, both on a sheet) the one
/// whose face normal points toward the other face's direction into it, so the bead lies in the
/// angle under 180 degrees between the two, whichever way a sheet's faces run. On a solid that
/// is its one use there, as before the pair.
///
/// # Errors
///
/// Native invalid input for a pair that is not two different faces of the edge, no pair on an
/// edge with more than two faces, fewer than two faces, faces that meet in an outside or a
/// tangent edge (no use of one points toward the other), and another face of the edge whose
/// direction lies strictly between the two (it stands in the corner); those of
/// [`read_edge_use`].
pub fn bead_pair(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
    t: f64,
) -> Result<[PairSide; 2]> {
    let void = target.infinite_region();
    let mut faces: Vec<(FaceId, Vec<EdgeuseId>)> = Vec::with_capacity(2);
    for eu in edge::edgeuses(target, edge_id, None, None)? {
        let Some(face) = eu1::face(target, eu)? else {
            continue;
        };
        let region = match eu1::shell(target, eu)? {
            Some(shell) => target.shell(shell)?.region,
            None => None,
        };
        if void.is_some() && region != void {
            continue;
        }
        match faces.iter_mut().find(|(f, _)| *f == face) {
            Some((_, uses)) => uses.push(eu),
            None => faces.push((face, vec![eu])),
        }
    }
    let on_edge = |f: FaceId| faces.iter().any(|(g, _)| *g == f);
    let [a, b] = match (pair, faces.as_slice()) {
        (Some([a, b]), _) if a != b && on_edge(a) && on_edge(b) => [a, b],
        (Some(_), _) => {
            return Err(SolidError::invalid_input(
                OP,
                "a bead's two faces are two different faces of its edge",
            ))
        }
        (None, [(a, _), (b, _)]) => [*a, *b],
        (None, [_, _, _, ..]) => {
            return Err(SolidError::invalid_input(
                OP,
                "a bead on an edge between more than two faces names its two faces",
            ))
        }
        (None, _) => return Err(SolidError::invalid_input(OP, "an edge between two faces")),
    };
    // every use of every face read once: a face's uses agree on the direction into it, a
    // sheet's two disagree on the normal
    let mut read: Vec<Vec<PairSide>> = Vec::new();
    for (face, uses) in &faces {
        let mut sides = Vec::new();
        for &eu in uses {
            let (into, normal, uv) = read_edge_use(k, target, eu, t)?;
            sides.push(PairSide {
                face: *face,
                eu,
                into,
                normal,
                uv,
            });
        }
        read.push(sides);
    }
    let of = |f: FaceId| read.iter().find(|r| r.first().is_some_and(|s| s.face == f));
    let (Some(ra), Some(rb)) = (of(a), of(b)) else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why:
                    "a face of the bead's pair, found among the edge's faces, had no edge use read",
            },
        ));
    };
    // the use whose normal points toward the other face: `n . u` the sine of the other face's
    // rise off this one's plane (both unit), read against the angle zero; none at or below it
    // is an outside corner (negative) or a tangent edge (zero), where the chord would run
    // through the part or through the edge
    let facing = |sides: &[PairSide], other: &[PairSide]| -> Result<Option<PairSide>> {
        let Some(towards) = other.first().map(|s| s.into) else {
            return Ok(None);
        };
        for s in sides {
            if s.normal.unitize()?.dot(towards) > EFF_ZERO_RAD {
                return Ok(Some(*s));
            }
        }
        Ok(None)
    };
    let (Some(first), Some(second)) = (facing(ra, rb)?, facing(rb, ra)?) else {
        return Err(SolidError::invalid_input(
            OP,
            "a weld bead lies in an inside corner (a concave edge) only, not on an outside or a tangent edge",
        ));
    };
    // no other face of the edge in the corner: its direction strictly between the pair's,
    // on the same turn from each (each sine read against the angle zero)
    let turn = first.into.cross(second.into);
    for sides in &read {
        let Some(other) = sides.first().filter(|s| s.face != a && s.face != b) else {
            continue;
        };
        let margin = EFF_ZERO_RAD * turn.length();
        if first.into.cross(other.into).dot(turn) > margin
            && other.into.cross(second.into).dot(turn) > margin
        {
            return Err(SolidError::invalid_input(
                OP,
                "another face of the edge stands in the corner between the bead's two faces",
            ));
        }
    }
    Ok([first, second])
}

/// How a bead's span ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BeadEnd {
    /// Cut off square to the edge: the bead's section is the end face.
    #[default]
    Square,
    /// A 45-degree ramp down to the end's point on the edge, as long as the bead is high.
    Taper,
    /// Rounded: the bead shrinks to the end's point on the edge within one bead reach, its
    /// outline on each plate ending in a round.
    Round,
}
