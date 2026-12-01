//! Weld beads as bodies of their own (#15129, the welds epic #15132): a bead built from its own
//! faces, apart from the body it is laid on, which is left as it was. No boolean with the
//! body.
//!
//! A bead lies between two faces of its edge, its pair: named by the caller (the first is the
//! one its first leg runs along), or the edge's two faces where it has exactly two. Of each
//! face's edge uses on the void's side (one on a solid, both on a sheet, whose two sides face
//! the void) the one whose normal points toward the other face is read, so the bead lies in the
//! angle under 180 degrees between them, on a sheet as on a solid ([`bead_pair`]). The edge
//! uses are read from the part without changing it ([`read_edge_use`]): no trimmed surface
//! cache is built and no copy of the part is made.
//!
//! Between planes along a straight edge the exact bead's body ([`beads_apart`]) is its
//! section swept along the edge: the edge's point, the feet at the setbacks on each face, and
//! the arc between them ([`BeadArc`], the exact circle the blend builds the bead face from).
//! Its faces are the bead face, the strips of the two planes between the edge and the feet,
//! and the two section ends. On any joint the bead is built on the foot blend
//! ([`bead_body`], [`crate::blend::foot_blend`]); a span ([`BeadSpan`]) builds its share of
//! the edge only, so an intermittent weld is one body per span.
//!
//! A span ends square to the edge, or tapers, or is rounded ([`BeadEnd`]); the last two only
//! straight between two planes so far, cut from the span's own small planar body: the span is swept past its end first, so each cut crosses
//! the bead's edges instead of passing through its corners, then
//! - a taper is cut by the plane through the span's end on the edge at 45 degrees to the edge,
//!   rising into the span along the bead's middle direction: a ramp as long as the bead is
//!   high, the strips narrowing to the end's point;
//! - a rounded end is cut by the sphere about the edge one bead reach inside the span's end:
//!   the bead's outline on each plate ends in a round, the section shrinking to the end's
//!   point on the edge.
//!
//! A straight edge is a line, or a B-spline whose control points all lie within the edge's
//! tolerance, at least the body's, of the line through its ends (some exporters write every
//! edge as a B-spline: a curve lies in its control points' hull, so the whole edge is that
//! close to the line). Two edges that run on, end to end, between the same two faces (one
//! straight joint split by a vertex, as some exporters write it) get one bead each, square at
//! their shared vertex: two planes meet in one line, so there is no corner between them. The
//! two beads meet flush when their sections match: the same size, its first distance along
//! the same face.
//!
//! Refused before anything is built, the part left as it was, as
//! [`BlendFailure::WeldNotBuilt`] (class `Unsupported`) naming the edge or vertex: a joint
//! that is not a straight edge between two planes ([`WeldGap::CurvedJoint`]: the bead on any
//! joint, the foot blend, comes with its certificate), beads that meet at a vertex between
//! other faces ([`WeldGap::BeadsMeetAtVertex`]: their corner) and a bead with an obtuse toe
//! ([`WeldGap::ObtuseToe`]). As too large (class `FilletTooLarge`), naming the size that
//! builds: a toe past its face's trims ([`NoRoomReason::LegPastFace`], the leg) and a sagitta
//! past its bound ([`NoRoomReason::BeadCutsFace`], the sagitta). As invalid input: a pair
//! that is not an inside corner (an outside or a tangent edge), a pair that is not two
//! different faces of the edge, no pair on an edge with more than two faces, another face of
//! the edge standing in the pair's corner, an edge listed twice, sizes not one per edge, and
//! a leg below the body's resolution
//! ([`BlendFailure::SizeBelowResolution`] naming the edge and the leg, as a chamfer's).
//!
//! The bead face keeps the generic blend's definition, as the blend's own bead face does: the
//! chord (order 0) of the bead's sizes on the edge's two planes, with its sagitta
//! ([`crate::surface::procedural_blend::exact::ExactRound::with_sagitta`]), re-certified on
//! the cylinder through the feet's lines. So a bead apart is exact and saved as one.
//!
//! The bead never trims or changes the body (#15132).
//!
//! Not upstream (solidcore's). No recursion.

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
use crate::primitive::api_primitives::create_sphere;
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
use core::f64::consts::TAU;

const OP: &str = "blend::weld_bead";

/// The refusal of a bead the kernel does not build yet, for `gap`, at `site`.
#[track_caller]
fn not_built(gap: WeldGap, site: Site) -> SolidError {
    Failure::new(OP, BlendFailure::WeldNotBuilt(gap))
        .or_at(site)
        .into_error()
}

/// How many pieces [`toes_on_faces`] cuts the edge into: it checks the toes at their ends.
const TOE_PIECES: u32 = 32;

/// The tolerance a bead's size is checked against: the part's, or the kernel's zone
/// tolerance when that is coarser, since the bead body is swept at the latter
/// (`create_linear_sweep` makes a new body): below it a profile edge degenerates and the
/// sweep fails or makes an empty body, whatever the part's own tolerance (an import's can be
/// 5e-8).
fn resolution(k: &Kernel, target: &Brep) -> f64 {
    target.tolerance().max(k.context.this_zone_tol_3d())
}

/// Checks that each toe lies on its face of `target`, its trims included, not only on the
/// face's plane: per side `(face, surface, u, d)` the toe `d` from the edge along `u`, at the
/// ends of [`TOE_PIECES`] equal pieces of the edge from `start` over `run`. `target` is only
/// read.
///
/// shortcut: checked at those stations, not between them (a notch in a face narrower than a
/// piece is missed); upgrade to the toe line against the face's boundary when a part can be
/// notched that finely
///
/// # Errors
///
/// The refusal [`NoRoomReason::LegPastFace`] naming the edge and the face, with the largest
/// leg on that side whose toes stay on the face at the stations (halved down from the leg
/// until the bracket is `1e-7 (1 + hi)` wide, `hi` its upper end, for legs below about
/// `1e-7 * 2^64`, past which the 64 halvings end first), or 0 where that leg is below the
/// smallest the body builds ([`is_radius_supported`]: eight times its tolerance), as no leg
/// on that side builds; those of the drop and of the classification.
fn toes_on_faces(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    sides: [(FaceId, &Surface, Vec3, f64); 2],
    start: Point3,
    run: Vec3,
) -> Result<()> {
    for (face, surface, u, d) in sides {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let holds = |target: &mut Brep, leg: f64| -> Result<bool> {
            for j in 0..=TOE_PIECES {
                let p = start + run * (f64::from(j) / f64::from(TOE_PIECES)) + u * leg;
                if !toe_on_face(k, target, face, surface, &domain, p)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        if holds(target, d)? {
            continue;
        }
        // the largest leg that holds, halved down until the bracket is a ten-millionth of its
        // upper end: of the leg found, not of the leg asked, so a face far shorter than the leg
        // asked still gets its fit (64 halvings take 1e6 down to well under 1e-7)
        let (mut lo, mut hi) = (0.0_f64, d);
        for _ in 0..64 {
            if hi - lo <= 1e-7 * (1.0 + hi) {
                break;
            }
            let mid = 0.5 * (lo + hi);
            if holds(target, mid)? {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // a toe holds up to the face's tolerance past its edge: the fit named is that much
        // less, which puts the toe on the face itself where the face's edge is square to the
        // toe's travel and no farther past it than the tolerance elsewhere
        let fit = (lo - target.face(face)?.tolerance).max(0.0);
        // a leg below the body's resolution is refused before the toes are read
        // (`setback_below_resolution`), so a retry at it would not build: no leg fits
        let fit = if is_radius_supported(fit, resolution(k, target)) {
            fit
        } else {
            0.0
        };
        let edge = Some(TargetEdge::of_target(edge_id));
        return Err(
            Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::LegPastFace))
                .or_at(Site {
                    edge,
                    face: Some(TargetFace::of_target(face)),
                    at: Some(start + u * fit),
                    ..Site::default()
                })
                .with_fit(Fit::new(fit, FitMeasure::Leg, edge))
                .into_error(),
        );
    }
    Ok(())
}

/// Whether the point `p` on the plane of `face` (its `surface`, over `domain`) lies on `face`
/// of `target`, its boundary included ([`face_holds`]). A point past the surface's own domain
/// drops onto the domain's rim, so it holds only where the surface there is `p` itself (to
/// the face's tolerance). `target` is left as it came in.
///
/// # Errors
///
/// A defect where `p` does not drop onto the surface or the surface gives no point there;
/// those of [`face_holds`].
fn toe_on_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    surface: &Surface,
    domain: &Extent2d,
    p: Point3,
) -> Result<bool> {
    let uv = dropped(k, surface, domain, p, None)?.ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "dropping a toe onto its face's plane found no parameter, though the toe was built in that plane",
            },
        )
    })?;
    let on = surface
        .evaluate(k, uv, 0, 0, EvaluateFlags::default())?
        .first()
        .and_then(|r| r.first())
        .copied()
        .ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "evaluating a face's plane at a parameter of its domain returned no point",
                },
            )
        })?;
    if on.distance(p) > target.face(face)?.tolerance {
        return Ok(false);
    }
    face_holds(k, target, face, uv)
}

/// The parameters of `surface` (over `domain`) nearest `point`, from `near` when given;
/// `None` where the drop finds none.
///
/// # Errors
///
/// Those of the drop.
fn dropped(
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
pub(crate) fn face_holds(k: &Kernel, target: &mut Brep, face: FaceId, uv: Point2) -> Result<bool> {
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
pub(crate) struct PairSide {
    /// The face.
    pub(crate) face: FaceId,
    /// Its edge use the bead's side is read on: on the void's side, its face's normal toward
    /// the other face of the pair.
    pub(crate) eu: EdgeuseId,
    /// The unit direction from the edge into the face, square to the edge use's tangent.
    pub(crate) into: Vec3,
    /// The face use's normal there, as the surface gives it.
    pub(crate) normal: Vec3,
    /// The point's parameters on the face's surface.
    pub(crate) uv: Point2,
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
pub(crate) fn read_edge_use(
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
pub(crate) fn bead_pair(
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

/// One bead's frame: where its edge runs, its section at the edge's start, and its sizes.
struct Frame {
    /// The edge's start (the start of its curve's interval).
    start: Point3,
    /// The unit direction along the edge.
    dir: Vec3,
    /// The edge's length.
    length: f64,
    /// The feet's offsets from the edge's point, in the plane square to the edge.
    feet: [Vec3; 2],
    /// The arc between the feet, at the edge's start; none for a flat bead (sagitta 0), whose
    /// face is the chord.
    arc: Option<BeadArc>,
    /// The unit direction from the edge into the bead, square to it: to the chord's middle.
    up: Vec3,
    /// How far the bead reaches from the edge (its section's farthest point), and how high it
    /// stands along `up`.
    reach: f64,
    height: f64,
    /// The bead's sizes and sagitta.
    bead: BeadDefinition,
    /// The edge's two planes, the first the one `size`'s first distance runs along.
    supports: [Surface; 2],
    /// What the chord's class is read with: the planes at the edge, the ball's centre and its
    /// signed offsets.
    inputs: ClassInputs,
}

/// The bead along the straight edge `edge_id` of `target` between two planes, at `size` and
/// `sagitta`, between the faces of `pair` ([`bead_pair`]: the edge's two faces when `None`),
/// the first of `size`'s distances along the pair's first face. `target` is mutable only for
/// the toes' classification ([`face_holds`]), which leaves it as it came in.
///
/// # Errors
///
/// [`WeldGap::CurvedJoint`] naming the edge for an edge not proved straight ([`straight`]) or
/// a face of the pair that is neither a plane nor a B-spline proved flat ([`flat_plane`]); [`WeldGap::ObtuseToe`] naming the edge for legs whose toe
/// is obtuse;
/// native invalid input for an edge with no curve, and those of [`bead_pair`];
/// [`BlendFailure::SizeBelowResolution`] naming the edge for a leg below the smallest
/// size a fillet builds on `target`; [`NoRoomReason::BeadCutsFace`] naming the edge, with the
/// sagitta that builds, for a sagitta past its bound; those of the evaluations.
fn frame(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    size: ChamferSize,
    sagitta: f64,
    pair: Option<[FaceId; 2]>,
    within: &[BeadSpan],
) -> Result<Frame> {
    let curve = target
        .edge(edge_id)?
        .curve
        .clone()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
    let at_edge = Site::edge(TargetEdge::of_target(edge_id));
    if !matches!(curve.kind(), CurveKind::Line(_) | CurveKind::BSpline(_)) {
        return Err(not_built(WeldGap::CurvedJoint, at_edge));
    }
    let interval = edge::interval(target, edge_id)?;
    let at = |t: f64| -> Result<Point3> {
        curve
            .evaluate(k, interval.evaluate(t), 0, false, false)?
            .first()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "the edge's curve gave no point"))
    };
    let start = at(0.0)?;
    let end = at(1.0)?;
    // a new or split edge's own tolerance may be 0: at least the body's, as elsewhere
    let tol = edge::tolerance(target, edge_id)?.max(target.tolerance());
    if !straight(&curve, start, end, tol)? {
        return Err(not_built(WeldGap::CurvedJoint, at_edge));
    }
    let run = end - start;
    let length = run.length();
    let dir = run.unitize()?;
    // the pair's two faces, each read on its use toward the other (an inside corner, checked
    // there): its direction into it from the edge and its normal
    let middle = interval.evaluate(0.5);
    // a face of the pair that is no plane first, before its corner is read (a B-spline face
    // counts once it is proved flat, below)
    for face in edge_faces(target, edge_id)? {
        if pair.is_some_and(|p| !p.contains(&face)) {
            continue;
        }
        let planar =
            target.face(face)?.surface.as_ref().is_some_and(|s| {
                matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::BSpline(_))
            });
        if !planar {
            return Err(not_built(WeldGap::CurvedJoint, at_edge));
        }
    }
    let mut sides: Vec<(FaceId, Vec3, Surface, Surface, Point2)> = Vec::with_capacity(2);
    for side in bead_pair(k, target, edge_id, pair, middle)? {
        let face = side.face;
        let surface = target
            .face(face)?
            .surface
            .clone()
            .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
        // into the face square to the line the bead runs along (the section's plane, as
        // `BeadArc::new` reads it): a B-spline edge's tangent may lean off that line, so the
        // edge use's direction into the face gives only the side
        let across = side.normal.cross(dir);
        let binormal = across * across.dot(side.into).signum();
        let normal = side.normal.unitize()?;
        // the bead's support: the face's plane, or the exact plane a flat B-spline face lies
        // within its tolerance of (its own surface stays for the toes)
        let (support, uv) = if matches!(surface.kind(), SurfaceKind::Plane(_)) {
            (surface.clone(), side.uv)
        } else {
            let tol = target.face(face)?.tolerance.max(target.tolerance());
            flat_plane(&surface, start, dir, normal, start + run * 0.5, tol)?
                .ok_or_else(|| not_built(WeldGap::CurvedJoint, at_edge))?
        };
        sides.push((face, binormal.unitize()?, surface, support, uv));
    }
    let [(face1, u1, f1, s1, uv1), (face2, u2, f2, s2, uv2)] =
        <[_; 2]>::try_from(sides).map_err(|_| {
            SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the bead's pair gave other than its two faces",
                },
            )
        })?;
    let wedge = det::atan2(u1.cross(u2).length(), u1.dot(u2));
    let chamfer = ChamferDefinition::new(size, wedge)?;
    let [d1, d2] = chamfer.setbacks();
    // a leg is a setback, how far a toe lies from the edge along its face, whether given as a
    // distance or computed from an angle: one below the smallest size a fillet builds on the
    // body (an angle so small its second leg is far below the body's tolerance) puts the toe
    // on the edge within tolerance, a sliver, refused as the chamfer refuses it (#21138).
    // Checked before the sagitta's bound: the sliver's tiny chord would otherwise be
    // reported as a sagitta too large, hiding the leg that is wrong
    setback_below_resolution(OP, edge_id, [d1, d2], resolution(k, target))
        .map_err(|e| e.or_at(at_edge))?;
    // the legs before the sagitta: an obtuse toe and a toe past its face do not depend on the
    // sagitta, so a retry at the sagitta that fits is not refused for a leg. Legs with an
    // obtuse toe fold the chamfer's ball (its offsets are not both positive), and the
    // cylinder's side is read from that ball, so they are refused here
    // (`ChamferDefinition::offsets` refuses nothing else)
    let Ok(offsets) = chamfer.offsets() else {
        return Err(not_built(WeldGap::ObtuseToe, at_edge));
    };
    // over what the bead covers: all of the edge, or its spans (a toe off its face where
    // no span runs is no toe of the bead's)
    let whole = [BeadSpan::WHOLE];
    let covered: &[BeadSpan] = if within.is_empty() { &whole } else { within };
    for span in covered {
        toes_on_faces(
            k,
            target,
            edge_id,
            [(face1, &f1, u1, d1), (face2, &f2, u2, d2)],
            start + run * span.from,
            run * (span.to - span.from),
        )?;
    }
    // a sagitta past its bound: refused with the bound, the size that builds
    if let Err(refused) = (BeadDefinition { chamfer, sagitta }).check() {
        return Err(sagitta_refusal(edge_id, refused.bound));
    }
    let bead = BeadDefinition::new(chamfer, sagitta)?;
    let feet = [u1 * d1, u2 * d2];
    let up_raw = (feet[0] + feet[1]) * 0.5;
    let up = up_raw.unitize()?;
    let arc = (sagitta != 0.0)
        .then(|| BeadArc::new(start + feet[0], start + feet[1], dir, up_raw, sagitta))
        .transpose()?;
    // a flat bead's section is the triangle: its feet are its farthest points
    let reach = d1
        .max(d2)
        .max(arc.as_ref().map_or(0.0, |a| arc_extreme(a, start, None)));
    let height = (feet[0].dot(up)).max(feet[1].dot(up)).max(
        arc.as_ref()
            .map_or(0.0, |a| arc_extreme(a, start, Some(up))),
    );
    // the ball's centre at the edge's start: its offsets from the planes along the normals
    // into the wedge, its feet the bead's (the chamfer's offsets, positive)
    let into = (u2 - u1 * u1.dot(u2)).unitize()?;
    let centre = start + feet[0] + into * offsets[0];
    // signed along each plane's own normal, as the blend reads them
    let mut signed = [0.0; 2];
    for ((o, (surface, uv)), (foot, r)) in signed
        .iter_mut()
        .zip([(&s1, uv1), (&s2, uv2)])
        .zip(feet.iter().zip(offsets))
    {
        let normal = surface
            .evaluate_normal(k, uv, Side::Left, Side::Left)?
            .unitize()?;
        *o = (centre - (start + *foot)).dot(normal).signum() * r;
    }
    let inputs = ClassInputs {
        uv: [uv1, uv2],
        offsets: signed,
        centre,
        // the field's contract: placements are decided within the body's tolerance (the
        // faces'), not the edge's, which may be 0 or an import's loose one
        tol: target.tolerance(),
        ball_on_collapsed: false,
        radii_can_change: false,
    };
    Ok(Frame {
        start,
        dir,
        length,
        feet,
        arc,
        up,
        reach,
        height,
        bead,
        supports: [s1, s2],
        inputs,
    })
}

/// The refusal of a bead whose sagitta is past `bound` along `edge`: the bound is open, so the
/// fit is the float below it, and a retry at the fit builds.
fn sagitta_refusal(edge: EdgeId, bound: f64) -> SolidError {
    use crate::blend::fillet_executive::NoRoomReason;
    use crate::error::{Fit, FitMeasure};
    let edge = TargetEdge::of_target(edge);
    // bits, not next_down, for the 1.85 MSRV
    let fit = if bound > 0.0 {
        f64::from_bits(bound.to_bits() - 1)
    } else {
        0.0
    };
    Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::BeadCutsFace))
        .or_at(Site::edge(edge))
        .with_fit(Fit::new(fit, FitMeasure::Sagitta, Some(edge)))
        .into_error()
}

/// The arc's extreme from `from`: its greatest distance from it (`along` `None`) or its
/// greatest extent along the unit `along`, where that is reached inside the arc (else 0: the
/// feet bound it then). On a circle the distance from a point is greatest along the ray from
/// the point through the centre, the extent along a direction at the centre plus the radius
/// along it; each varies one way between the arc's ends otherwise.
fn arc_extreme(arc: &BeadArc, from: Point3, along: Option<Vec3>) -> f64 {
    let towards = match along {
        Some(d) => d,
        None => match (arc.centre - from).unitize() {
            Ok(d) => d,
            Err(_) => return 0.0,
        },
    };
    let mut angle = det::atan2(towards.dot(arc.y), towards.dot(arc.x));
    if angle < 0.0 {
        angle += TAU;
    }
    if angle > arc.turn {
        return 0.0;
    }
    match along {
        Some(d) => (arc.centre - from).dot(d) + arc.radius,
        None => (arc.centre - from).length() + arc.radius,
    }
}

/// The plane through `start` with unit normal `normal`, its x axis `dir` (along the edge), and
/// the uv of `middle` on it, when `surface` is a B-spline with positive weights whose control
/// points all lie within `tol` of that plane: the surface lies in their convex hull, so the
/// whole face is that flat, and the bead is built on the plane. `None` otherwise (also for
/// other kinds).
///
/// # Errors
///
/// Those of reading the control net.
fn flat_plane(
    surface: &Surface,
    start: Point3,
    dir: Vec3,
    normal: Vec3,
    middle: Point3,
    tol: f64,
) -> Result<Option<(Surface, Point2)>> {
    let SurfaceKind::BSpline(s) = surface.kind() else {
        return Ok(None);
    };
    let net = s.control_point_net()?;
    let y = normal.cross(dir).unitize()?;
    // the support's normal: the part of `normal` square to `dir`, the normal of the plane
    // `Plane::new(start, dir, y, ..)` builds, so the net is tested against that very plane
    let normal = dir.cross(y).unitize()?;
    if !net.weights.iter().all(|&w| w > 0.0)
        || !net
            .points
            .iter()
            .all(|&p| (p - start).dot(normal).abs() <= tol)
    {
        return Ok(None);
    }
    // the domain reaches every control point, so every toe on the face lies inside it
    let reach = net
        .points
        .iter()
        .map(|&p| p.distance(start))
        .fold(1.0, f64::max);
    let plane = Surface::from(Plane::new(
        start,
        dir,
        y,
        Vec2::new(1.0, 1.0),
        &Extent2d::from_bounds(-reach, -reach, reach, reach),
    ));
    let m = middle - start;
    Ok(Some((plane, Point2::new(m.dot(dir), m.dot(y)))))
}

/// Whether `curve` is proved to lie within `tol` of the line through `start` and `end` (its
/// edge's ends): a line, or a B-spline with positive weights whose control points all lie
/// that close to the line. A B-spline lies in its control points' convex hull, so the whole
/// curve does; the bead is then built along the line, within `tol` of it.
/// Ends closer than `tol` prove nothing.
///
/// # Errors
///
/// Those of reading the control points.
fn straight(curve: &Curve, start: Point3, end: Point3, tol: f64) -> Result<bool> {
    let (points, weights) = match curve.kind() {
        CurveKind::Line(_) => return Ok(true),
        CurveKind::BSpline(c) => c.control_polygon()?,
        _ => return Ok(false),
    };
    if (end - start).length() <= tol || !weights.iter().all(|&w| w > 0.0) {
        return Ok(false);
    }
    let dir = (end - start).unitize()?;
    Ok(points.iter().all(|&p| {
        let v = p - start;
        (v - dir * v.dot(dir)).length() <= tol
    }))
}

impl Frame {
    /// The bead swept from `t0` to `t1` along the edge (distances from its start; either may
    /// lie past the edge's ends).
    fn sweep(&self, k: &mut Kernel, t0: f64, t1: f64) -> Result<Brep> {
        // swept counter-clockwise about the sweep (the feet's turn about the edge)
        let ccw = self.feet[0].cross(self.feet[1]).dot(self.dir) > 0.0;
        let (base, way) = if ccw { (t0, self.dir) } else { (t1, -self.dir) };
        let shift = self.dir * base;
        let edge = self.start + shift;
        let f1 = edge + self.feet[0];
        let f2 = edge + self.feet[1];
        let face = match &self.arc {
            Some(arc) => {
                let mut placement = Axis2Placement::default();
                placement.set_canonical(arc.centre + shift, arc.x, arc.y)?;
                Curve::from(BSplineCurve::create_circle_segment(
                    3,
                    &placement,
                    arc.radius,
                    0.0,
                    arc.turn.to_degrees(),
                    NurbCircleParam::Quadratic,
                )?)
            }
            None => Curve::from(create_line_segment(f1, f2)?),
        };
        let curves = [
            Curve::from(create_line_segment(edge, f1)?),
            face,
            Curve::from(create_line_segment(f2, edge)?),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut body = create_linear_sweep(k, &refs, way, t1 - t0, true)?;
        self.define_bead_face(k, &mut body)?;
        Ok(body)
    }

    /// Gives the swept body's bead face the chord's definition with the bead's sagitta,
    /// re-certified on it: its one face that is not a plane, or for a flat bead the plane
    /// through both feet's lines (its normal along the chord's square in the section).
    ///
    /// # Errors
    ///
    /// Native invalid input for a body with no such face or more than one; those of the
    /// normals, the definition and its re-certification.
    fn define_bead_face(&self, k: &Kernel, body: &mut Brep) -> Result<()> {
        let chord_normal = (self.feet[1] - self.feet[0]).cross(self.dir).unitize()?;
        let mut picked: Vec<FaceId> = Vec::new();
        for &f in body.face_list() {
            let Some(surface) = body.face(f)?.surface.as_ref() else {
                continue;
            };
            let is_plane = matches!(surface.kind(), SurfaceKind::Plane(_));
            let bead_face = match self.arc {
                Some(_) => !is_plane,
                // the chord's plane: square to the chord and to the edge (the other planes
                // hold the edge or are square to it)
                None => {
                    is_plane
                        && surface
                            .evaluate_normal(k, Point2::new(0.5, 0.5), Side::Left, Side::Left)?
                            .unitize()?
                            .dot(chord_normal)
                            .abs()
                            > 1.0 - 1e-9
                }
            };
            if bead_face {
                picked.push(f);
            }
        }
        let [face] = picked.as_slice() else {
            return Err(SolidError::invalid_input(
                OP,
                "a bead body has one bead face beside its planes",
            ));
        };
        let [a, b] = &self.supports;
        let round = ExactRound::chord(k, [a, b], self.bead.chamfer, None, self.inputs)?
            .with_sagitta(self.bead.sagitta)?;
        let surface = body
            .face_mut(*face)?
            .surface
            .as_mut()
            .ok_or_else(|| SolidError::invalid_input(OP, "a bead face with no surface"))?;
        round.recertify(k, surface)?;
        surface.set_exact_round(Some(round));
        Ok(())
    }

    /// The box past the plane through `at` square to the unit `normal`, on the side `normal`
    /// points to, `half` wide each way and `half` deep: big enough to hold every part of a
    /// span's body past the plane.
    fn cutter(k: &mut Kernel, at: Point3, normal: Vec3, half: f64) -> Result<Brep> {
        let [u, v] = square_to(normal)?;
        let corners = [
            at + u * half + v * half,
            at - u * half + v * half,
            at - u * half - v * half,
            at + u * half - v * half,
        ];
        let sides = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&a, &b)| create_line_segment(a, b).map(Curve::from))
            .collect::<Result<Vec<_>>>()?;
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        create_linear_sweep(k, &refs, normal, half, true)
    }

    /// One span `[t0, t1]` (distances along the edge) with `ends` at its start and its end.
    fn span(&self, k: &mut Kernel, t0: f64, t1: f64, ends: [BeadEnd; 2]) -> Result<Brep> {
        // the sphere of a rounded end, a little past the bead's reach so it never touches the
        // bead's faces tangentially
        let round = 1.05 * self.reach;
        let need = |end: BeadEnd| match end {
            BeadEnd::Square => 0.0,
            BeadEnd::Taper => self.height,
            BeadEnd::Round => round,
        };
        let [start, end] = ends;
        if t1 - t0 < need(start) + need(end) {
            return Err(SolidError::invalid_input(
                OP,
                "a span shorter than its two ends need (a bead height tapered, a bead reach rounded, at each)",
            ));
        }
        if ends == [BeadEnd::Square; 2] {
            return self.sweep(k, t0, t1);
        }
        // swept past each shaped end, so each cut crosses the bead's edges
        let past = 1.5 * self.reach.max(self.height) + 1.0;
        let beyond = |e: BeadEnd| if e == BeadEnd::Square { 0.0 } else { past };
        let mut body = self.sweep(k, t0 - beyond(start), t1 + beyond(end))?;
        let half = 4.0 * (self.reach + past) + 1.0;
        for (t, out, shape) in [(t0, -self.dir, start), (t1, self.dir, end)] {
            if shape == BeadEnd::Square {
                continue;
            }
            let tip = self.start + self.dir * t;
            let cutter = if shape == BeadEnd::Taper {
                let normal = (out + self.up).unitize()?;
                Self::cutter(k, tip, normal, half)?
            } else {
                let centre = tip - out * round;
                let outside = Self::cutter(k, centre, out, half)?;
                let sphere = create_sphere(k, centre, round)?;
                boolean_difference(k, outside, sphere)?
            };
            body = boolean_difference(k, body, cutter)?;
        }
        Ok(body)
    }
}

/// Refuses, before anything is built, an edge listed twice in `edges` (native invalid input)
/// and two of `edges` of `target` that meet at a vertex (a bead not built yet, naming the
/// vertex: their corner). With `run_on`, two edges whose beads lie between the same two faces
/// may meet at a vertex: two planes meet in one line, so the edges run on along it (the
/// planar bead's frames refuse faces that are not planes) and their beads end square there,
/// flush when their sections match. An edge's two faces are `pairs[i]` where named, else its
/// own two faces; on an edge between more than two faces with no pair named they are none,
/// and its corners are refused. The foot blend's entry point passes `false`: it joins no
/// pieces of one joint yet.
///
/// # Errors
///
/// Those named; those of the edges' vertices and faces.
fn refuse_repeats_and_corners(
    target: &Brep,
    edges: &[EdgeId],
    pairs: &[Option<[FaceId; 2]>],
    run_on: bool,
) -> Result<()> {
    // an edge listed twice would be two beads in one place
    for (i, e) in edges.iter().enumerate() {
        if edges.get(..i).is_some_and(|before| before.contains(e)) {
            return Err(SolidError::invalid_input(OP, "each edge is listed once"));
        }
    }
    // beads meeting at a vertex need a corner piece
    let mut seen: std::collections::BTreeMap<VertexId, usize> = std::collections::BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        let (start, end) = edge::start_end_vertices(target, e)?;
        for v in [start, end].into_iter().flatten() {
            let Some(j) = seen.insert(v, i).filter(|&j| j != i) else {
                continue;
            };
            if run_on {
                let mine = bead_faces(target, e, pairs.get(i).copied().flatten())?;
                let theirs = edges
                    .get(j)
                    .map(|&other| bead_faces(target, other, pairs.get(j).copied().flatten()))
                    .transpose()?
                    .flatten();
                if let (Some(mine), Some(theirs)) = (mine, theirs) {
                    if mine.iter().all(|f| theirs.contains(f)) {
                        continue;
                    }
                }
            }
            return Err(not_built(
                WeldGap::BeadsMeetAtVertex,
                Site::vertex(TargetVertex::of_target(v)),
            ));
        }
    }
    Ok(())
}

/// The weld beads along `edges` of `target`, each as a body of its own built from its own
/// faces, in the order of `edges`; `target` is left as it was, its file included, whether the
/// beads are built or refused. Edge i's bead lies between the faces `pairs[i]` (two faces of
/// that edge, the first the one its size's first distance runs along; `pairs` is one per
/// edge, or empty) or, where none is given, the edge's two faces in the order of its edge uses
/// ([`bead_pair`]): on a sheet as on a solid, in the angle under 180 degrees between them.
/// Each edge is straight between two planes in an inside corner (a line, or a
/// B-spline whose control points lie within the edge's tolerance, at least the body's, of the
/// line through its ends); two edges that meet end to end between the same two faces get a
/// bead each, square at their shared vertex and flush there when their sections match (the
/// same size, its first distance along the same face: name the pair, as each edge's
/// first face, the default, may differ); `sizes` are one per
/// edge (the chamfer's setbacks, the bead's toes) and `sagitta` is the arc's height over the
/// chord (`> 0` convex, `< 0` concave, `0` flat, [`BeadDefinition`]). A convex bead
/// overhanging its toe is built: no trimming is involved.
///
/// `target` is mutable only for the toes' classification on their faces ([`face_holds`]),
/// which leaves it as it came in.
///
/// # Errors
///
/// Native invalid input for sizes not one per edge, `pairs` neither empty nor one per edge, an
/// edge listed twice and those of [`bead_pair`] (a pair not two different faces of its edge,
/// no pair on an edge with more than two faces, an edge not in an inside corner between its
/// pair: an outside or a tangent edge, another face standing in the pair's corner);
/// [`BlendFailure::SizeBelowResolution`]
/// naming the edge for a leg below the smallest size a fillet builds on `target` (eight
/// times its tolerance), whether given or computed from an angle;
/// [`NoRoomReason::BeadCutsFace`] for a bead past its bound ([`BeadDefinition::new`]), with the
/// smallest sagitta that fits over all of `edges` and naming that edge; each edge's legs and
/// toes are checked before its sagitta and their refusal on any edge comes first, so a retry
/// at that sagitta is not refused for a leg; and
/// [`NoRoomReason::LegPastFace`] with the leg that fits, naming the face, for a toe past its
/// face's trims; [`BlendFailure::WeldNotBuilt`] for two of `edges` that meet at a
/// vertex and do not lie between the same two faces ([`WeldGap::BeadsMeetAtVertex`], naming
/// it), an edge that is not straight between
/// two planes ([`WeldGap::CurvedJoint`]) or legs with an obtuse toe ([`WeldGap::ObtuseToe`]),
/// naming the edge; those of the evaluations and the sweeps. Every refusal comes before any
/// bead is built.
pub fn beads_apart(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    sagitta: f64,
    pairs: &[Option<[FaceId; 2]>],
) -> Result<Vec<Brep>> {
    if sizes.len() != edges.len() {
        return Err(SolidError::invalid_input(OP, "one size per edge"));
    }
    if !pairs.is_empty() && pairs.len() != edges.len() {
        return Err(SolidError::invalid_input(
            OP,
            "one face pair per edge, or none",
        ));
    }
    refuse_repeats_and_corners(target, edges, pairs, true)?;
    // every frame first, so a refused edge leaves nothing built; a sagitta too large is
    // refused with the smallest fit over all edges, so a retry at it builds on every one
    let mut frames = Vec::new();
    let mut sagitta_refusal: Option<(f64, SolidError)> = None;
    for (i, (&e, &size)) in edges.iter().zip(sizes).enumerate() {
        let pair = pairs.get(i).copied().flatten();
        match frame(k, target, e, size, sagitta, pair, &[]) {
            Ok(f) => frames.push(f),
            Err(err) => match sagitta_fit_of(&err) {
                Some(fit) if sagitta_refusal.as_ref().is_none_or(|(kept, _)| fit < *kept) => {
                    sagitta_refusal = Some((fit, err));
                }
                Some(_) => {}
                None => return Err(err),
            },
        }
    }
    if let Some((_, err)) = sagitta_refusal {
        return Err(err);
    }
    frames.iter().map(|f| f.sweep(k, 0.0, f.length)).collect()
}

/// The sagitta that fits, where `refused` is a refusal with one.
fn sagitta_fit_of(refused: &SolidError) -> Option<f64> {
    refused
        .fit()
        .filter(|f| matches!(f.measure, FitMeasure::Sagitta))
        .map(|f| f.size)
}

/// The angle (radians, in `(0, pi)`) between the two faces a bead on `edge_id` of `target` lies
/// between (`pair` when given, else the edge's two faces), at the middle of the edge: the angle
/// between the directions from the edge into each face, square to the edge, on the side the
/// bead lies ([`bead_pair`]). An application sizing a bead by its throat reads it here. Only
/// reads `target`.
///
/// # Errors
///
/// Those of the pair: invalid input for faces that are not two different faces of the edge,
/// no pair on an edge with more than two faces, no inside corner between them, or another face
/// standing in their corner.
pub fn pair_angle(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
) -> Result<f64> {
    let middle = edge::interval(target, edge_id)?.evaluate(0.5);
    let [first, second] = bead_pair(k, target, edge_id, pair, middle)?;
    // from the sine and the cosine, so no rounding past 1 needs a clamp
    let (a, b) = (first.into, second.into);
    Ok(det::atan2(a.cross(b).length(), a.dot(b)))
}

/// The inside corners at `edge_id` of `target` a bead can lie in: every two different faces of
/// the edge that bound an inside corner with no other face of the edge standing in it
/// ([`bead_pair`] at the middle of the edge), each pair in the order of the faces in `target`'s
/// face list, the corners in the order of their first face, then their second. An edge between
/// two faces gives one corner (none on an outside or tangent edge); a T of sheets (three faces
/// at one edge) gives two, one each side of its stem. Only reads `target`.
///
/// # Errors
///
/// Those of the edge uses and the faces' reads.
pub fn inside_corners(k: &Kernel, target: &Brep, edge_id: EdgeId) -> Result<Vec<[FaceId; 2]>> {
    let faces = edge_faces(target, edge_id)?;
    let order = target.face_list();
    let rank = |f: &FaceId| order.iter().position(|g| g == f);
    let mut sorted = faces;
    sorted.sort_by_key(rank);
    let middle = edge::interval(target, edge_id)?.evaluate(0.5);
    let mut corners = Vec::new();
    for (i, &f) in sorted.iter().enumerate() {
        for &g in sorted.iter().skip(i + 1) {
            match bead_pair(k, target, edge_id, Some([f, g]), middle) {
                Ok(_) => corners.push([f, g]),
                Err(e) if e.kind() == crate::error::ErrorKind::InvalidInput => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(corners)
}

/// The weld bead along `edges` of `target` as one body of its own, built on the foot blend
/// (#15129, [`crate::blend::foot_blend`]): along each edge, at every station, each toe lies on
/// its face at its leg's distance from the root, measured straight in the plane square to the
/// edge (what a leg gauge measures), on flat and curved faces alike, with the bead's section
/// (the chord, or the arc at the sagitta) between the toes. Edges picked together make one
/// body (a lump per bead or span where they do not touch). The one entry point of the welds:
/// each section face the foot blend builds keeps its definition with the weld's spans and end
/// shapes ([`crate::blend::foot_blend::FootBlendDefinition`]).
///
/// `sizes` are one per edge, as the two legs ([`ChamferSize::Distances`]: support 1's,
/// support 2's), `sagitta` is the arc's height over the chord (`> 0` convex, `< 0` concave,
/// `0` flat), and edge i's bead lies between the faces `pairs[i]` (two faces of that edge,
/// support 1 first; `pairs` is one per edge, or empty), else between the edge's two faces
/// ([`FootBlend::of_edge`](crate::blend::foot_blend::FootBlend::of_edge)). A convex bead overhanging its toe
/// is built straight between two planes, as the planar bead is (nothing is trimmed, and
/// nothing beyond the toe is looked at); on any other joint a convex sagitta stays below the
/// overhang bound, so the arc does not lean back over a face past its toe, and no other face
/// of the part may stand over the bead beyond a toe. `spans` are where
/// the bead runs along each edge, fractions of the edge's length from the start of its curve's
/// interval ([`BeadSpan`]; none: the whole edge; on a closed joint a span that ends at 1 and
/// one that starts at 0 meet at the seam and are one piece, with no ends there), and `ends`
/// the shape at each span's start and end: square on any joint; tapered or rounded only
/// straight between two planes with a sagitta so far, where the bead is the planar sweep
/// ([`beads_apart`]'s) cut at its ends, its bead face keeping the chord's exact definition
/// with its sagitta.
///
/// A weld never changes the part it lies on: `target` is left as it was, its file included,
/// whether the bead is built or refused (it is mutable for the classification of the toes on
/// their faces, which leaves it as it came in).
///
/// # Errors
///
/// Native invalid input for no edge, sizes not one per edge, `pairs` neither empty nor one per
/// edge, an edge listed twice, a size that is not two legs, spans out of order, overlapping
/// or too short for their ends, and those of the pair
/// ([`FootBlend::of_edge`](crate::blend::foot_blend::FootBlend::of_edge));
/// [`BlendFailure::SizeBelowResolution`] naming the edge for a leg below the smallest size a
/// fillet builds on `target`, with square ends as with shaped ones;
/// [`crate::error::blend::BlendFailure::WeldNotBuilt`]
/// naming the vertex for two of `edges` that meet at one, for a shaped end the foot blend
/// does not build, and for a concave bead on a face where the arc's bound is not proved
/// ([`WeldGap::ConcaveNotProved`]: any face but a plane and the outside of a cylinder, a cone
/// or a sphere) and a convex bead on such a face of a joint that is not straight between two
/// planes ([`WeldGap::ConvexNotProved`]), or where another face of the part stands over the
/// bead beyond a toe ([`WeldGap::FaceBeyondToe`]); the foot blend's refusals, typed and with
/// the size that builds (a toe off its face: checked on every edge, with the legs' sizes and
/// what a shaped end refuses,
/// before anything that depends on the sagitta; no toe at the leg, found while a bead is
/// built, with a leg at which that side's feet are proved or with no size; an arc that would
/// cut into a face: the smallest sagitta that fits over all of
/// `edges`, naming that edge, so a retry at it is not refused for a leg or a toe off its
/// face on any edge. With shaped ends that sagitta is the float below the exact bead's bound
/// on every edge, so a retry at it is not refused for the sagitta either; with square ends it
/// is read at each joint's check stations, so a retry can be refused again with a smaller
/// one); those of the closing.
#[allow(clippy::too_many_arguments)]
pub fn bead_body(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    sagitta: f64,
    pairs: &[Option<[FaceId; 2]>],
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
) -> Result<Brep> {
    use crate::blend::foot_blend::{close_bead_body, BeadWeld, FootBlend, WELD_FIT_TOLERANCE};
    if edges.is_empty() || sizes.len() != edges.len() {
        return Err(SolidError::invalid_input(
            OP,
            "a weld bead takes edges and one size per edge",
        ));
    }
    if !pairs.is_empty() && pairs.len() != edges.len() {
        return Err(SolidError::invalid_input(
            OP,
            "one face pair per edge, or none",
        ));
    }
    refuse_repeats_and_corners(target, edges, pairs, false)?;
    let spans = if spans.is_empty() {
        vec![BeadSpan::new(0.0, 1.0)?]
    } else {
        BeadSpan::along(&spans.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>())?
    };
    let shaped = ends.iter().any(|e| *e != BeadEnd::Square);
    let tol = WELD_FIT_TOLERANCE;
    let mut body = Brep::new_with_infinite_region()?;
    body.set_editing_enabled(true);
    let mut defined = Vec::new();
    let mut apart: Vec<Brep> = Vec::new();
    // what does not depend on the sagitta first, on every joint: a leg below the body's
    // resolution (as the planar bead's frame refuses it: built, such a leg is a sliver, or
    // fails in the skin), a toe off its face and, with shaped ends, what the planar sweep
    // refuses (a joint it does not build, an obtuse toe). So a retry at the sagitta that fits
    // is not refused for one of them
    let mut joints = Vec::new();
    let mut frames = Vec::new();
    let mut refusal: Option<(f64, SolidError)> = None;
    for (i, (&e, size)) in edges.iter().zip(sizes).enumerate() {
        let ChamferSize::Distances(legs) = *size else {
            return Err(SolidError::invalid_input(
                OP,
                "a weld bead's size is its two legs",
            ));
        };
        let pair = pairs.get(i).copied().flatten();
        let blend = FootBlend::of_edge(k, target, e, pair)?;
        let at_edge = Site::edge(TargetEdge::of_target(e));
        setback_below_resolution(OP, e, legs, target.tolerance())
            .map_err(|refused| refused.or_at(at_edge))?;
        let params = span_parameters(k, &blend, &spans)?;
        blend.toes_on_faces(k, target, legs, &params)?;
        if !shaped {
            // an arc only on supports where its bound is proved: refused here, before any
            // joint's sagitta is read against its size (a convex arc straight between two
            // planes is the planar bead's, and is not gated)
            if sagitta < 0.0 {
                blend.concave_gate(k, legs, &params)?;
            } else if sagitta > 0.0 {
                blend.convex_gate(k, legs, &params)?;
                // and no other face of the part over the bead beyond a toe
                blend.toe_normals_clear(k, target, legs, &params)?;
            }
            joints.push((legs, blend, params));
            continue;
        }
        // the shaped ends: the planar sweep's, cut at its ends
        let gap = if !between_planes(target, e, pair)? {
            Some(WeldGap::EndShapeOnCurvedJoint)
        } else if sagitta == 0.0 {
            Some(WeldGap::EndShapeOfFlatBead)
        } else {
            None
        };
        if let Some(gap) = gap {
            return Err(not_built(gap, at_edge));
        }
        // a sagitta too large is kept until every joint's frame is made, and refused with the
        // smallest fit over all of them (each the exact bead's own bound), as `beads_apart`
        // refuses it
        match frame(k, target, e, *size, sagitta, pair, &spans) {
            Ok(f) => frames.push(f),
            Err(refused) => match sagitta_fit_of(&refused) {
                Some(fit) if refusal.as_ref().is_none_or(|(kept, _)| fit < *kept) => {
                    refusal = Some((fit, refused));
                }
                Some(_) => {}
                None => return Err(refused),
            },
        }
    }
    if let Some((_, refused)) = refusal {
        return Err(refused);
    }
    for f in &frames {
        for s in &spans {
            apart.push(f.span(k, s.from * f.length, s.to * f.length, ends)?);
        }
    }
    for (i, (legs, blend, params)) in joints.into_iter().enumerate() {
        let mut made = Vec::new();
        // on a closed joint a span that starts at the joint's start and one that ends at its
        // end meet at the seam: one piece, with no caps there
        let across = blend.meets_across_seam(&params);
        for (j, &p) in params.iter().enumerate() {
            let caps = [!(across && j == 0), !(across && j + 1 == params.len())];
            match blend.add_span_capped(k, &mut body, legs, sagitta, tol, p, caps) {
                Ok(faces) => made.extend(faces),
                // a refusal's size over all of the joint's spans, not the failed one's alone,
                // and a sagitta's over the joints still to come
                Err(refused) => {
                    let refused = blend.fit_over(k, legs, sagitta, &params, refused)?;
                    let refused = no_leg_below_resolution(target, refused);
                    return Err(smallest_sagitta_fit(
                        k, target, edges, sizes, pairs, i, &spans, sagitta, refused,
                    ));
                }
            }
        }
        let weld = BeadWeld {
            legs,
            sagitta,
            spans: params,
            ends,
            tol,
        };
        defined.push((blend, made, weld));
    }
    if !defined.is_empty() {
        close_bead_body(k, &mut body, tol)?;
        for (blend, made, weld) in &defined {
            blend.define_faces(&mut body, made, weld)?;
        }
    }
    for piece in apart {
        body = if body.face_list().is_empty() {
            piece
        } else {
            crate::boolean::api_brep::boolean_union(k, body, piece)?
        };
    }
    Ok(body)
}

/// Whether `edge_id` of `target` is straight and its bead's two faces (`pair` where named,
/// else the edge's faces) are planes; other faces of the edge outside their corner do not
/// count.
fn between_planes(target: &Brep, edge_id: EdgeId, pair: Option<[FaceId; 2]>) -> Result<bool> {
    let straight = target
        .edge(edge_id)?
        .curve
        .as_ref()
        .is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
    let faces = match pair {
        Some(pair) => pair.to_vec(),
        None => edge_faces(target, edge_id)?,
    };
    let mut planes = true;
    for f in faces {
        planes &= target
            .face(f)?
            .surface
            .as_ref()
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    }
    Ok(straight && planes)
}

/// `refused` without its size where that is a leg below the smallest `target` builds
/// ([`is_radius_supported`]: eight times its tolerance): a retry at such a leg is refused for
/// its size before anything else is read ([`bead_body`]'s first pass, as the planar bead's
/// frame), so it is not a size that builds, and none is named. 0 is not named either: that
/// no leg on that side builds would rest on the feet missed at the stations tried, which
/// are samples, not a proof.
fn no_leg_below_resolution(target: &Brep, refused: SolidError) -> SolidError {
    let mut failure = match refused {
        SolidError::Failed(failure) => failure,
        other => return other,
    };
    if let Some(fit) = failure.fit {
        if matches!(fit.measure, FitMeasure::Leg)
            && !is_radius_supported(fit.size, target.tolerance())
        {
            failure.fit = None;
        }
    }
    SolidError::Failed(failure)
}

/// `refused`, the refusal of joint `at` of `edges` for a sagitta too large, with the smallest
/// sagitta that fits over the joints after it too, naming the edge whose fit it is (the site is
/// then that edge alone: a joint not yet built has no station that failed). Those before `at`
/// were built at the sagitta asked, and every joint's legs and toes were checked before. Each
/// of those joints' fits is its foot blend's over its spans
/// ([`crate::blend::foot_blend::FootBlend::sagitta_that_fits`]): the least of its spans' own
/// sizes, each the one the build reads for that span, so a retry at the fit is not refused
/// for its sagitta. A joint refused for another reason is left to its own refusal at the
/// retry; one that fails otherwise (a defect) is returned in place of `refused`, whose fit
/// would not have looked at it. Any other `refused` is returned as it is.
#[allow(clippy::too_many_arguments)]
fn smallest_sagitta_fit(
    k: &Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    pairs: &[Option<[FaceId; 2]>],
    at: usize,
    spans: &[BeadSpan],
    sagitta: f64,
    refused: SolidError,
) -> SolidError {
    use crate::blend::foot_blend::FootBlend;
    let mut failure = match refused {
        SolidError::Failed(failure) => failure,
        other => return other,
    };
    let Some(mut fit) = failure
        .fit
        .filter(|f| matches!(f.measure, FitMeasure::Sagitta))
    else {
        return SolidError::Failed(failure);
    };
    for (j, (&e, size)) in edges.iter().zip(sizes).enumerate().skip(at + 1) {
        let ChamferSize::Distances(legs) = *size else {
            continue;
        };
        let pair = pairs.get(j).copied().flatten();
        let size = FootBlend::of_edge(k, target, e, pair).and_then(|blend| {
            let params = span_parameters(k, &blend, spans)?;
            blend.sagitta_that_fits(k, legs, sagitta, &params)
        });
        let size = match size {
            Ok(size) => size,
            Err(other) if other.is_refusal() => continue,
            Err(other) => return other,
        };
        if size < fit.size {
            let edge = Some(TargetEdge::of_target(e));
            fit = Fit::new(size, FitMeasure::Sagitta, edge);
            failure.site = Site {
                edge,
                ..Site::default()
            };
        }
    }
    failure.fit = Some(fit);
    SolidError::Failed(failure)
}

/// `spans` (fractions of the joint's length from the start of its interval) as the foot
/// blend's leader parameters, by arc length; the ends of the interval exactly.
///
/// # Errors
///
/// A failure where a parameter at a length is not found; those of the lengths.
fn span_parameters(
    k: &Kernel,
    blend: &crate::blend::foot_blend::FootBlend,
    spans: &[BeadSpan],
) -> Result<Vec<[f64; 2]>> {
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let curve = Curve::from(blend.leader().clone());
    let length = curve.length(k, blend.interval(), LENGTH_ACCURACY)?;
    let at = |share: f64| -> Result<f64> {
        if share <= 0.0 {
            return Ok(lo);
        }
        if share >= 1.0 {
            return Ok(hi);
        }
        let found = curve.find_parameter_at_arc_length(k, lo, share * length)?;
        if !found.converged || found.past_end {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the arc-length search along the edge's curve did not converge or ran past its end for a share of the edge's own length",
                },
            ));
        }
        Ok(found.end_param.max(lo).min(hi))
    };
    spans.iter().map(|s| Ok([at(s.from)?, at(s.to)?])).collect()
}

/// The two faces a bead on `edge_id` of `target` lies between: `pair` where named, else the
/// edge's own two faces; none on an edge between other than two faces with no pair named.
///
/// # Errors
///
/// Those of the edge uses.
fn bead_faces(
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
) -> Result<Option<[FaceId; 2]>> {
    if pair.is_some() {
        return Ok(pair);
    }
    Ok(<[FaceId; 2]>::try_from(edge_faces(target, edge_id)?).ok())
}

/// The faces on `edge_id` of `target`, through its edge uses.
///
/// # Errors
///
/// Those of the edge uses.
fn edge_faces(target: &Brep, edge_id: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for eu in edge::edgeuses(target, edge_id, None, None)? {
        if let Some(f) = crate::topology::edgeuse::p1::face(target, eu)? {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

/// Two unit vectors square to the unit `dir` and to each other, `u x v = dir`.
fn square_to(dir: Vec3) -> Result<[Vec3; 2]> {
    let pick = if dir.x.abs() <= dir.y.abs() && dir.x.abs() <= dir.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if dir.y.abs() <= dir.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let u = pick.cross(dir).unitize()?;
    let v = dir.cross(u);
    Ok([u, v])
}

/// The length of the bead along `edge_id` of `target` in each of `spans`, in their order:
/// the edge's arc length times the span's share (spans are fractions of that length). For a
/// weld table; a bead's volume is its body's ([`crate::mass::integrator::properties::brep_volume`] of a body from
/// [`beads_apart`] or [`bead_body`]).
///
/// # Errors
///
/// Native invalid input for spans out of order or overlapping ([`BeadSpan`]) or an edge with
/// no curve; those of the edge's arc length.
pub fn span_lengths(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    spans: &[BeadSpan],
) -> Result<Vec<f64>> {
    let spans = BeadSpan::along(&spans.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>())?;
    let curve = target
        .edge(edge_id)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
    let length = curve.length(k, &edge::interval(target, edge_id)?, LENGTH_ACCURACY)?;
    Ok(spans.iter().map(|s| length * s.share()).collect())
}

/// The relative accuracy [`span_lengths`] asks of an edge's arc length (a line's and a
/// circle's are exact whatever is asked).
const LENGTH_ACCURACY: f64 = 1e-12;
