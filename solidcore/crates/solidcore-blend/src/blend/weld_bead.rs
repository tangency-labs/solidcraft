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
//! A span ends square to the edge, or tapers, or is rounded ([`BeadEnd`]), on any joint: a
//! leg law over the end's zone inside the span ([`crate::blend::foot_blend::FootRamp`]).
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
//! that is not a straight edge between two planes for the exact bead ([`beads_apart`],
//! [`WeldGap::CurvedJoint`]), a corner of beads at a vertex not built yet
//! ([`WeldGap::BeadsMeetAtVertex`]) and a bead with an obtuse toe ([`WeldGap::ObtuseToe`]).
//! As too large (class `FilletTooLarge`), naming the size that builds: a toe past its face's
//! trims ([`NoRoomReason::LegPastFace`], the leg) and a sagitta past its bound
//! ([`NoRoomReason::BeadCutsFace`], the sagitta). As invalid input: a pair that is not an
//! inside corner (an outside or a tangent edge), a pair that is not two different faces of
//! the edge, no pair on an edge with more than two faces, another face of the edge standing in
//! the pair's corner, an edge listed twice, sizes not one per edge, and a leg below the body's
//! resolution
//! ([`BlendFailure::SizeBelowResolution`] naming the edge and the leg, as a chamfer's).
//!
//! The bead face keeps the generic blend's definition, as the blend's own bead face does: the
//! chord (order 0) of the bead's sizes on the edge's two planes, with its sagitta
//! ([`crate::surface::procedural_blend::exact::ExactRound::with_sagitta`]), re-certified on
//! the cylinder through the feet's lines. So a bead apart is exact and saved as one.
//!
//! A toe past its flat face where the face runs on over a round (an edge break, a sheet's bend:
//! tangent to it, circular in the section and the same all along a straight joint) is not
//! refused: the leg goes on over the round, its toe on it at the leg's straight distance from
//! the root, on a flat bead with no corner and square ends ([`carried_beads`]).
//!
//! The bead never trims or changes the body (#15132).
//!
//! Not upstream (solidcore's). No recursion.

use crate::blend::blend_refusal::setback_below_resolution;
use crate::blend::fillet_exact::ClassInputs;
use crate::blend::fillet_executive::p1::is_radius_supported;
use crate::blend::fillet_executive::NoRoomReason;
pub use crate::blend::foot_blend::bead_end::BeadEnd;
use crate::blend::foot_blend::bead_end::{bead_pair, dropped, face_holds, read_edge_use, OP};
use crate::blend::foot_blend::bead_end::{continuing_faces, held_on_any, reach_box, with_holes};
use crate::boolean::api_brep::boolean_difference;
use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, WeldGap};
use crate::error::{
    Bound, ErrorKind, Failure, Fit, FitMeasure, Result, Site, SolidError, TargetEdge, TargetFace,
    TargetVertex,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Vec2;
use crate::math::EFF_ZERO_RAD;
use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::primitive::api_curves::create_line_segment;
use crate::surface::plane::Plane;
pub use crate::surface::procedural_blend::bead::BeadSpan;
use crate::surface::procedural_blend::bead::{BeadArc, BeadDefinition, BeadFace, BeadFaceExt};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::surface::procedural_blend::exact::ExactRound;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::sweep::api_brep::create_linear_sweep;
use crate::sweep::blended_revolve::blended_revolve;
use crate::topology::edge;
use crate::topology::{Brep, EdgeId, FaceId, LoopId, VertexId};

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
/// ends of [`TOE_PIECES`] equal pieces of the edge from `start` over `run`. A toe past its face
/// but on a face that continues its plane across a split (an imprint, a seam, a plate of two
/// faces: [`continuing_faces`]) holds there. `target` is only read.
///
/// A toe off its face at a station is off it for good only where `opened` (side, leg) says no: an
/// opening of the face under a toe is built over, and told once the bead is built
/// ([`BeadNotice::ToeNotProved`]), as one between two stations is.
///
/// # Errors
///
/// The refusal [`NoRoomReason::LegPastFace`] naming the edge and the face, with the largest
/// leg on that side whose toes stay on the face at the stations, but for openings (halved down
/// from the leg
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
    opened: &mut dyn FnMut(&mut Brep, usize, f64) -> Result<bool>,
) -> Result<()> {
    crate::profile::profile_scope!(k, "weld::bead::toes_on_faces");
    for (i, (face, surface, u, d)) in sides.into_iter().enumerate() {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        // how many of the stations' toes are on the face
        let stations = TOE_PIECES + 1;
        let holds =
            |target: &mut Brep, onward: &[(FaceId, Vec<LoopId>)], leg: f64| -> Result<u32> {
                let mut on = 0;
                for j in 0..stations {
                    let p = start + run * (f64::from(j) / f64::from(TOE_PIECES)) + u * leg;
                    if toe_on_face(k, target, face, surface, &domain, p)?
                        || held_on_any(k, target, onward, p)?
                    {
                        on += 1;
                    }
                }
                Ok(on)
            };
        if holds(target, &[], d)? == stations {
            continue;
        }
        // a toe off its face: the faces it may run on onto past a split of the face (an
        // imprint, a seam, a plate of two faces), compared over the reach of this side's toes
        let tol = resolution(k, target).max(target.face(face)?.tolerance);
        let reach = reach_box(
            &[start, start + run, start + u * d, start + run + u * d],
            tol,
        );
        let onward = continuing_faces(target, face, tol, &reach)?;
        // their holes read once, for every toe point of the halving
        let onward = with_holes(k, target, &onward)?;
        let holds = |target: &mut Brep, leg: f64| holds(target, &onward, leg);
        if !onward.is_empty() && holds(target, d)? == stations {
            continue;
        }
        if opened(target, i, d)? {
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
            // (on the face at some stations: off it over an opening, or not)
            let on = holds(target, mid)?;
            if on == stations || (on > 0 && opened(target, i, mid)?) {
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
        // `Site` is the kernel's and not exhaustive: filled field by field from outside it
        let mut site = Site::default();
        site.edge = edge;
        site.face = Some(TargetFace::of_target(face));
        site.at = Some(start + u * fit);
        return Err(
            Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::LegPastFace))
                .or_at(site)
                .with_fit(Fit::closed(fit, FitMeasure::Leg, Bound::AtMost, edge))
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
            BlendFailure::Defect { why: "dropping a toe onto its face's plane found no parameter, though the toe was built in that plane" },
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
    // sagitta, so a retry at the sagitta that fits is not refused for a leg. The
    // planar weld reads the cylinder's side from a centre strictly inside the wedge.
    let offsets = match chamfer.offsets() {
        Ok(offsets) if offsets.iter().all(|&offset| offset > 0.0) => offsets,
        _ => return Err(not_built(WeldGap::ObtuseToe, at_edge)),
    };
    // over what the bead covers: all of the edge, or its spans (a toe off its face where
    // no span runs is no toe of the bead's)
    let whole = [BeadSpan::WHOLE];
    let covered: &[BeadSpan] = if within.is_empty() { &whole } else { within };
    // the foot blend of the same pair tells an opening under a toe from a toe off its face
    let mut opened = |target: &mut Brep, i: usize, leg: f64| -> Result<bool> {
        let blend = crate::blend::foot_blend::FootBlend::of_edge(k, target, edge_id, pair)?;
        let along = span_parameters(k, &blend, within)?;
        let mut legs = [d1, d2];
        if let Some(own) = legs.get_mut(i) {
            *own = leg;
        }
        blend.toe_over_openings(k, target, i, legs, &along)
    };
    for span in covered {
        toes_on_faces(
            k,
            target,
            edge_id,
            [(face1, &f1, u1, d1), (face2, &f2, u2, d2)],
            start + run * span.from,
            run * (span.to - span.from),
            &mut opened,
        )?;
    }
    // a sagitta past its bound: refused with the bound, the size that builds
    if let Err(refused) = (BeadDefinition { chamfer, sagitta }).check() {
        return Err(sagitta_refusal(edge_id, refused.bound));
    }
    let bead = BeadDefinition::new(chamfer, sagitta)?;
    let feet = [u1 * d1, u2 * d2];
    let up_raw = (feet[0] + feet[1]) * 0.5;
    let arc = (sagitta != 0.0)
        .then(|| BeadArc::new(start + feet[0], start + feet[1], dir, up_raw, sagitta))
        .transpose()?;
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
        bead,
        supports: [s1, s2],
        inputs,
    })
}

/// The refusal of a bead whose sagitta is past `bound` along `edge`: the bound is open, so the
/// fit is the float below it, and a retry at the fit builds.
fn sagitta_refusal(edge: EdgeId, bound: f64) -> SolidError {
    let edge = TargetEdge::of_target(edge);
    // bits, not next_down, for the 1.85 MSRV
    let fit = if bound > 0.0 {
        f64::from_bits(bound.to_bits() - 1)
    } else {
        0.0
    };
    Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::BeadCutsFace))
        .or_at(Site::edge(edge))
        .with_fit(Fit::closed(
            fit,
            FitMeasure::Sagitta,
            Bound::AtMost,
            Some(edge),
        ))
        .into_error()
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
    if matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(true);
    }
    if (end - start).length() <= tol {
        return Ok(false);
    }
    crate::blend::straight_wedge::straight_along(curve, start, (end - start).unitize()?, tol)
}

impl Frame {
    /// The bead swept from `t0` to `t1` along the edge (distances from its start; either may
    /// lie past the edge's ends).
    fn sweep(&self, k: &mut Kernel, t0: f64, t1: f64) -> Result<Brep> {
        crate::profile::profile_scope!(k, "weld::bead::sweep");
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
}

/// Refuses, before anything is built, an edge listed twice in `edges` (native invalid input)
/// and two of `edges` of `target` that meet at a vertex (a bead not built yet, naming the
/// vertex: their corner). With `run_on`, two edges whose beads lie between the same two faces
/// may meet at a vertex: two planes meet in one line, so the edges run on along it (the
/// planar bead's frames refuse faces that are not planes) and their beads end square there,
/// flush when their sections match. An edge's two faces are `pairs[i]` where named, else its
/// own two faces; on an edge between more than two faces with no pair named they are none,
/// and its corners are refused. [`bead_body`] does not come here: it builds the corners of
/// beads that meet at a vertex itself.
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
    crate::profile::profile_scope!(k, "weld::bead::beads_apart");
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

/// `face` checked where it is two halves (each finite); an arc as it is, read as it always was.
///
/// # Errors
///
/// Native invalid input for a half that is not finite.
fn halves_checked(face: BeadFace) -> Result<BeadFace> {
    if let BeadFace::Halves(_) = face {
        face.check()?;
    }
    Ok(face)
}

/// How far `face` rises past the chord at most: the arc's sagitta, or the larger half's, as a
/// magnitude.
fn rise(face: BeadFace) -> f64 {
    match face {
        BeadFace::Arc(sagitta) => sagitta.abs(),
        BeadFace::Halves([a, b]) => a.abs().max(b.abs()),
    }
}

/// Whether `m` measures a sagitta: the arc's, or one half's.
fn is_sagitta(m: FitMeasure) -> bool {
    matches!(
        m,
        FitMeasure::Sagitta | FitMeasure::SagittaFirstHalf | FitMeasure::SagittaSecondHalf
    )
}

/// `face` at the sagitta that fits where `refused` names one (0 where no sagitta builds): the
/// arc at it, or the half it names at it, the other half as asked, each keeping its side.
/// `None` for any other refusal, or a fit of a part `face` does not have.
fn face_at_fit(face: BeadFace, refused: &SolidError) -> Option<BeadFace> {
    let (size, measure) = if let Some(m) = refused.none_builds().filter(|&m| is_sagitta(m)) {
        (0.0, m)
    } else {
        let fit = refused.fit().filter(|f| is_sagitta(f.measure))?;
        (fit.size, fit.measure)
    };
    match (face, measure) {
        (BeadFace::Arc(s), FitMeasure::Sagitta) => Some(BeadFace::Arc(size.copysign(s))),
        (BeadFace::Halves([a, b]), FitMeasure::SagittaFirstHalf) => {
            Some(BeadFace::Halves([size.copysign(a), b]))
        }
        (BeadFace::Halves([a, b]), FitMeasure::SagittaSecondHalf) => {
            Some(BeadFace::Halves([a, size.copysign(b)]))
        }
        _ => None,
    }
}

/// The sagitta that fits, where `refused` is a refusal with one, and 0 where it found that no
/// sagitta builds ([`crate::error::Failure::none_builds`]): none fits below it.
fn sagitta_fit_of(refused: &SolidError) -> Option<f64> {
    if refused.none_builds() == Some(FitMeasure::Sagitta) {
        return Some(0.0);
    }
    refused
        .fit()
        .filter(|f| matches!(f.measure, FitMeasure::Sagitta))
        .map(|f| f.size)
}

/// The weld bead along `edges` of `target` as one body of its own, built on the foot blend
/// (#15129, [`crate::blend::foot_blend`]): along each edge, at every station, each toe lies on
/// its face at its leg's distance from the root, measured straight in the plane square to the
/// edge (what a leg gauge measures), on flat and curved faces alike, with the bead's section
/// (the chord, or the arc at the sagitta) between the toes. Edges picked together make one
/// body (a lump per bead or span where they do not touch). The one entry point of the welds:
/// each section face the foot blend builds keeps its definition with the weld's spans and end
/// shapes ([`crate::blend::foot_blend::FootBlendDefinition`]). Which build a bead takes is
/// decided here from the geometry, never by the caller: beads that meet no other, square at
/// both ends along their whole edges (no span named), each straight between two planes, are
/// the planar bead's ([`beads_apart`]: exact, no net, so nothing to certify); every other bead,
/// and legs whose toe is obtuse (which the planar bead does not build), the foot blend's.
///
/// `sizes` are one per edge, as the two legs ([`ChamferSize::Distances`]: support 1's,
/// support 2's), `face` is the bead's face ([`BeadFace`]: one arc, its sagitta its height over
/// the chord, `> 0` convex, `< 0` concave, `0` flat, an `f64` for it; or two halves meeting at
/// the chord's middle, each its own sagitta, the first at support 1's toe, always the foot
/// blend's), and edge i's bead lies between the faces `pairs[i]` (two faces of that edge,
/// support 1 first; `pairs` is one per edge, or empty), else between the edge's two faces
/// ([`FootBlend::of_edge`](crate::blend::foot_blend::FootBlend::of_edge)). A convex bead overhanging its toe
/// is built straight between two planes, as the planar bead is (nothing is trimmed, and
/// nothing beyond the toe is looked at); on any other joint a convex sagitta stays below the
/// overhang bound, so the arc does not lean back over a face past its toe, and no other face
/// of the part may stand over the bead beyond a toe. `spans` are where
/// the bead runs along each edge, fractions of the edge's length from the start of its curve's
/// interval ([`BeadSpan`]; none: the whole edge; on a closed joint a span that ends at 1 and
/// one that starts at 0 meet at the seam and are one piece, with no ends there), and `ends`
/// the shape at each span's start and end, on any joint: square (a planar cap), or tapered or
/// rounded, a leg law over the end's zone inside the span (the section scaled down to the
/// root at the tip: [`crate::blend::foot_blend::FootRamp`]; a taper's zone as long as the
/// bead is high, a rounded end's one bead reach). Nothing is cut.
///
/// Beads whose edges meet at a vertex are joined there (#17916): at an inside corner as they
/// are, below 90 degrees each cut at the other's wall first; round an outside corner by a
/// wrap-around whose section changes from the first bead's end section to the second's (any
/// legs and faces, walls leaning out over the beads with a [`BeadNotice`]; a sharp mitre with
/// [`bead_body_with`]); where two edges run on smoothly (a tangent line and arc) as they are,
/// with no piece; where two beads share no face (they cross there, as lapped bars' beads above
/// and below the joint) each runs through whole and they are joined as they are, with no
/// piece. Beads that meet no other are built together in one body, as without corners. With
/// spans, a corner joins only the beads whose span reaches the vertex (the first span starting
/// there, or the last ending there); the ends there are square whatever `ends` says, and the
/// shaped ends go on the chain's free ends (Q286). Beads whose ends meet with fewer than two
/// spans reaching the vertex have no corner: each end is free, its own shape, and the beads
/// are united as they are. See `generic-blend.md` §2.5, Corners.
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
/// naming the vertex where `edges` meet in a corner not built yet: an edge with both ends
/// there that its spans both reach, an outside
/// corner whose floor (the face both beads lie on) is not a plane or one of whose walls leans
/// out over its bead while either wall is not flat, or leans away from it past the weld's fit
/// tolerance, an outside pair to mitre whose legs differ or whose walls are not
/// square to the floor within that tolerance, an inside corner below 90 degrees with a wall
/// that is neither a plane nor the outside of a cylinder (T29), two beads that share both
/// faces without running on, and a bead no longer than the bound on its part behind the
/// other's wall (with the beads it runs on into smoothly along material that runs on) that reaches
/// a gap, or runs on into no other bead and keeps nothing the parts build out of the cut at its
/// other end; [`WeldGap::HalvesDifferAtCorner`] at the corner for an outside pair to mitre of
/// two halves with different halves on the floor (their faces named in other orders); the same
/// naming the edge for a concave bead on a
/// face where the arc's bound is not proved ([`WeldGap::ConcaveNotProved`]: one that curves
/// towards the bead too tightly for its leg, or folds back over it) and a convex bead on such a face
/// of a joint that is not straight between two planes ([`WeldGap::ConvexNotProved`]), or
/// where another face of the part stands over the bead beyond a toe
/// ([`WeldGap::FaceBeyondToe`]); the foot blend's refusals, typed and with the size that
/// builds (a toe off its face: checked on every edge built together, with the legs' sizes,
/// before anything that depends on the sagitta; no toe at the leg, found while a bead is
/// built, with a leg at which that side's feet are proved or with no size; an arc that would
/// cut into a face: the smallest sagitta that fits over the edges built together, naming
/// that edge, so a retry at it is not refused for a leg or a toe off its face on any of
/// them. It is read at each joint's check stations, so a retry can be refused again with a
/// smaller one); those of the closing.
#[allow(clippy::too_many_arguments)]
pub fn bead_body(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    pairs: &[Option<[FaceId; 2]>],
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
) -> Result<Brep> {
    bead_body_with(
        k,
        target,
        edges,
        sizes,
        face,
        pairs,
        spans,
        ends,
        OutsideCorner::default(),
    )
}

/// How two beads round an outside corner meet (Q03, decided 17 Nov): wrapped round it by
/// default, or mitred to a sharp point as the user's choice. Three or more beads at an outside
/// corner (an L of sheets welded on both sides) always meet the outside pair in a sharp point
/// (Q04, Q70), whichever is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutsideCorner {
    /// A wrap-around about the floor's normal whose section changes from the first bead's end
    /// section to the second's.
    #[default]
    Wrap,
    /// Each bead carried past the vertex and cut on the plane halfway between the two: the
    /// beads meet in a sharp edge. Straight joints between two planes only, as T26's mitre.
    Mitre,
}

/// How each outside corner of two beads meets: as asked for it in `at`, else as `all` asks
/// (pg2 W2: the user picks single corners). Any [`OutsideCorner`] is one for every corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutsideCorners {
    /// The corners not in `at`.
    pub all: OutsideCorner,
    /// Single corners: a point at the corner's vertex (within the weld's fit tolerance) and how
    /// that corner meets.
    pub at: Vec<([f64; 3], OutsideCorner)>,
    /// Read every outside corner of two beads back ([`BeadNotice::OutsideCorner`]).
    pub read: bool,
}

impl From<OutsideCorner> for OutsideCorners {
    fn from(all: OutsideCorner) -> Self {
        Self {
            all,
            ..Self::default()
        }
    }
}

impl OutsideCorners {
    /// How the corner at `vertex` meets.
    fn of(&self, vertex: Point3) -> OutsideCorner {
        use crate::blend::foot_blend::WELD_FIT_TOLERANCE;
        self.at
            .iter()
            .find(|(p, _)| Point3::new(p[0], p[1], p[2]).distance(vertex) <= WELD_FIT_TOLERANCE)
            .map_or(self.all, |c| c.1)
    }
}

/// [`bead_body`] with two beads round an outside corner meeting as `corner` asks
/// ([`OutsideCorner`]); a mitre is refused where an outside pair at a corner of more beads is
/// (legs that differ, walls not square to the floor, a joint not straight between two planes).
///
/// # Errors
///
/// Those of [`bead_body`].
#[allow(clippy::too_many_arguments)]
pub fn bead_body_with(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    pairs: &[Option<[FaceId; 2]>],
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<Brep> {
    Ok(bead_body_with_notices(k, target, edges, sizes, face, pairs, spans, ends, corner)?.0)
}

/// What a bead built tells the user (Q135: a weld that builds in a shape of its own says so).
#[derive(Debug, Clone, PartialEq)]
pub enum BeadNotice {
    /// Round the outside corner at `at` a wall stands `lean` degrees off square to the floor
    /// where its bead meets it (the larger of the two; positive leaning out over its bead,
    /// negative away from it), past the weld's fit tolerance at the toe, and the wrap-around
    /// follows the walls (Q287): over a wall leaning out it is cut where it would run into the
    /// part.
    WrapOnLeaningWalls {
        /// The corner's point.
        at: Point3,
        /// The wall's lean off square to the floor, in degrees.
        lean: f64,
    },
    /// An outside corner of two beads, read back only when asked ([`OutsideCorners::read`]),
    /// not shown: how it meets, and whether a mitre builds there (a wrap builds wherever a
    /// mitre does).
    OutsideCorner {
        /// The corner's point.
        at: Point3,
        /// Mitred; else wrapped.
        mitred: bool,
        /// A mitre builds here.
        mitre_builds: bool,
    },
    /// A toe of a bead is on its face at every station looked at, so the bead is built, but the
    /// strip from the joint to it is not proved on the face all along
    /// ([`crate::blend::foot_blend::FootBlend::strip_unproved_on`]): the bead may run over an edge
    /// of the face there, a notch. Or a toe runs off its face there, over an opening the bead is
    /// built over at the legs asked
    /// ([`crate::blend::foot_blend::FootBlend::toes_on_faces_except`]). One for each such place,
    /// between two parts and along an edge of one; none where a bead cut at a wall is cut away, and of
    /// a bead carried on to a mitre those along its own joint. In a tapered or rounded end the toe is
    /// the one the end's legs give.
    ToeNotProved {
        /// The bead's joint, its place among those given.
        joint: usize,
        /// A point of the face's boundary there; `None` where the proof did not get so far (its
        /// limit, or an error in it): the place is not known.
        at: Option<Point3>,
    },
}

/// The notices of beads built from some of a call's joints, each toe's joint named by its place
/// in the call: `at` has it for each joint built.
fn named_by(mut notices: Vec<BeadNotice>, at: &[usize]) -> Vec<BeadNotice> {
    for notice in &mut notices {
        if let BeadNotice::ToeNotProved { joint, .. } = notice {
            *joint = at.get(*joint).copied().unwrap_or(*joint);
        }
    }
    notices
}

/// [`bead_body_with`] and what it tells the user ([`BeadNotice`]).
///
/// # Errors
///
/// Those of [`bead_body`].
#[allow(clippy::too_many_arguments)]
pub fn bead_body_with_notices(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    pairs: &[Option<[FaceId; 2]>],
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<(Brep, Vec<BeadNotice>)> {
    bead_body_within(
        k,
        target,
        edges,
        sizes,
        face,
        pairs,
        spans,
        &[],
        ends,
        corner,
    )
}

/// [`bead_body_with_notices`] with each edge's bead lying only within stretches of its edge
/// (#24180 W20: a fillet weld round a tube on a tube stops where the angle between the faces
/// passes its limit, or where its leg runs off its face before that, [`bead_stretches`]):
/// `within` is one entry per edge, or empty,
/// each the edge's stretches in order and not overlapping, each `[from, to]` fractions of the
/// edge's length from the start of its interval, as a [`BeadSpan`]'s (`None`: the whole edge;
/// a closed edge whose angle passes the limit twice has two). An edge's spans are the weld's
/// (none named: the whole edge) cut to each of its stretches in turn: a span wholly outside
/// them is dropped, and a span a stretch cuts ends there in `ends`, as any span's end does.
/// An edge whose stretches hold none of the weld builds nothing. Corners are joined only by
/// the beads whose own spans reach the vertex, so a bead stopped short of a vertex takes no
/// part in a corner there. The planar bead is taken, as [`bead_body`] says, only where no
/// edge's spans are cut (an edge dropped whole leaves the others on it).
///
/// # Errors
///
/// Those of [`bead_body`]; native invalid input for `within` neither empty nor one per edge,
/// a stretch whose ends are not finite, outside `[0, 1]` or in the wrong order, an edge's
/// stretches out of order or overlapping, and stretches that leave no edge any of the weld.
#[allow(clippy::too_many_arguments)]
pub fn bead_body_within(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    pairs: &[Option<[FaceId; 2]>],
    spans: &[BeadSpan],
    within: &[Option<Vec<[f64; 2]>>],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<(Brep, Vec<BeadNotice>)> {
    crate::profile::profile_scope!(k, "weld::bead::bead_body_with_notices");
    let face = halves_checked(face.into())?;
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
    // An edge listed twice would be two beads in one place. Check this before collecting
    // corners: a closed edge has the same vertex at both ends, but is still one bead.
    for (i, e) in edges.iter().enumerate() {
        if edges.get(..i).is_some_and(|before| before.contains(e)) {
            return Err(SolidError::invalid_input(OP, "each edge is listed once"));
        }
    }
    if !within.is_empty() && within.len() != edges.len() {
        return Err(SolidError::invalid_input(
            OP,
            "one stretch per edge, or none",
        ));
    }
    // each edge's spans within its stretch; an edge left none builds nothing
    let along = spans_along(spans)?;
    let mut kept_at = Vec::new();
    let (mut kept, mut kept_sizes, mut kept_pairs, mut kept_spans) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, (&e, &size)) in edges.iter().zip(sizes).enumerate() {
        let mine = within_stretch(&along, within.get(i).and_then(Option::as_deref))?;
        if !mine.is_empty() {
            kept_at.push(i);
            kept.push(e);
            kept_sizes.push(size);
            kept_pairs.push(pairs.get(i).copied().flatten());
            kept_spans.push(mine);
        }
    }
    if kept.is_empty() {
        return Err(SolidError::invalid_input(
            OP,
            "no edge's stretch holds any of the weld",
        ));
    }
    // only a bead cut short leaves the planar bead; an edge dropped whole changes no other
    let clipped = kept_spans.iter().any(|s| *s != along);
    let (edges, sizes, pairs, spans_each) =
        (&kept[..], &kept_sizes[..], &kept_pairs[..], &kept_spans[..]);
    // beads meeting at a vertex: built one by one and joined at their corners
    let mut seen: std::collections::BTreeMap<VertexId, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        let (start, end) = edge::start_end_vertices(target, e)?;
        let mut ends_of = vec![start, end];
        ends_of.dedup();
        for v in ends_of.into_iter().flatten() {
            seen.entry(v).or_default().push(i);
        }
    }
    seen.retain(|_, at| at.len() > 1);
    // one entry point: beads that meet no other, square at both ends along their whole
    // edges (no span named: the planar bead has none), each straight between two planes,
    // are the planar bead's, exact ([`beads_apart`], no net, no ε); every other bead is the
    // foot blend's
    if seen.is_empty() && spans.is_empty() && !clipped && ends == [BeadEnd::Square; 2] {
        let mut notices = Vec::new();
        let body = planar_and_foot(k, target, edges, sizes, face, pairs, &mut notices)?;
        return Ok((body, named_by(notices, &kept_at)));
    }
    let joints: Vec<BeadJoint> = edges
        .iter()
        .enumerate()
        .map(|(i, &edge)| BeadJoint::Edge {
            body: 0,
            edge,
            pair: pairs.get(i).copied().flatten(),
        })
        .collect();
    let mut corners = Vec::new();
    for (&v, at) in &seen {
        let site = Site::vertex(TargetVertex::of_target(v));
        // each bead's end at this topological vertex, from the edge's own vertices: two edges
        // can share both vertices (a D-shaped loop), where distances between bead ends cannot
        // tell the corners apart
        let mut ends_at = Vec::new();
        for &i in at {
            let e = edges
                .get(i)
                .copied()
                .ok_or_else(|| defect("a corner listed an edge index with no edge, though its indices come from the edges given"))?;
            let (start, end) = edge::start_end_vertices(target, e)?;
            let at_start = match (start == Some(v), end == Some(v)) {
                (true, false) => true,
                (false, true) => false,
                // a closed edge has both ends at this vertex: the ends its spans reach are in
                // the corner (the others are free ends); both, two bead ends of one joint,
                // which the corner construction does not represent yet
                _ => match ends_reached(spans_of(spans_each, i)) {
                    [true, true] => return Err(not_built_at(site)),
                    [true, false] => true,
                    [false, true] => false,
                    [false, false] => continue,
                },
            };
            ends_at.push((i, at_start));
        }
        corners.push(Corner {
            at: target.vertex(v)?.point,
            ends: ends_at,
            site,
        });
    }
    let mut parts = [target];
    let mut notices = Vec::new();
    if !corners.is_empty() {
        let body = corner_beads(
            k,
            &mut parts,
            &joints,
            sizes,
            face,
            spans_each,
            ends,
            &corners,
            &corner.into(),
            &mut notices,
        )?;
        return Ok((body, named_by(notices, &kept_at)));
    }
    let body = beads_together(
        k,
        &mut parts,
        &joints,
        sizes,
        face,
        spans_each,
        ends,
        &[],
        &[],
        &[],
        &mut notices,
    )?;
    Ok((body, named_by(notices, &kept_at)))
}

/// Which toes of the beads `joints` among `parts` lie over a hole of their face (#24180 W19 item
/// 2), each bead at its sizes `sizes` (`ChamferSize::Distances`, as [`beads_among`] takes them)
/// over the spans `spans`, merged as the build merges them ([`BeadSpan::along`];
/// [`FootBlend::strips_over_holes`]): `(joint, part)`, the bead's index
/// in `joints` and the part whose hole lies under its toe. A bead of another size tells nothing.
/// The parts are only read.
///
/// # Errors
///
/// Those of each bead's foot blend and of [`FootBlend::strips_over_holes`].
///
/// [`FootBlend::strips_over_holes`]: crate::blend::foot_blend::FootBlend::strips_over_holes
pub fn holes_under(
    k: &Kernel,
    parts: &[&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    spans: &[BeadSpan],
) -> Result<Vec<(usize, usize)>> {
    // the spans merged as the build merges them: two that meet are one, with no end between them
    let spans = if spans.is_empty() {
        Vec::new()
    } else {
        BeadSpan::along(&spans.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>())?
    };
    let mut found = Vec::new();
    for (i, joint) in joints.iter().enumerate() {
        let Some(ChamferSize::Distances(legs)) = sizes.get(i) else {
            continue;
        };
        let blend = joint.blend(k, parts)?;
        let within = span_parameters(k, &blend, &spans)?;
        let over = match joint {
            BeadJoint::Edge { body, .. } => {
                blend.strips_over_holes_on(k, part(parts, *body)?, *legs, &within)?
            }
            BeadJoint::Faces { bodies: [a, b], .. } => {
                blend.strips_over_holes(k, [part(parts, *a)?, part(parts, *b)?], *legs, &within)?
            }
        };
        for (side, body) in joint.bodies().into_iter().enumerate() {
            if over.get(side).copied().unwrap_or(false) && !found.contains(&(i, body)) {
                found.push((i, body));
            }
        }
    }
    Ok(found)
}

/// Where one bead of [`beads_among`] lies.
#[derive(Debug, Clone)]
pub enum BeadJoint {
    /// An edge of `parts[body]`, between its two faces or the faces `pair` (the first is the
    /// one its first leg runs along), as [`bead_body`]'s edges.
    Edge {
        /// The part the edge is of.
        body: usize,
        /// The edge.
        edge: EdgeId,
        /// The two faces the bead lies between, where named.
        pair: Option<[FaceId; 2]>,
    },
    /// Face `faces[0]` of `parts[bodies[0]]` and face `faces[1]` of `parts[bodies[1]]` along
    /// `joint`, a piece of the line where the two faces meet
    /// ([`crate::blend::foot_blend::FootBlend::of_faces`]): a bead between two parts.
    Faces {
        /// The parts the two faces are of, in order.
        bodies: [usize; 2],
        /// The two faces, the first the one the first leg runs along.
        faces: [FaceId; 2],
        /// Where the two faces meet, over its own interval.
        joint: Box<Curve>,
    },
}

impl BeadJoint {
    /// The parts its two supports are on, in order.
    fn bodies(&self) -> [usize; 2] {
        match self {
            Self::Edge { body, .. } => [*body; 2],
            Self::Faces { bodies, .. } => *bodies,
        }
    }

    /// Its foot blend.
    ///
    /// # Errors
    ///
    /// Those of [`crate::blend::foot_blend::FootBlend::of_edge`] and
    /// [`crate::blend::foot_blend::FootBlend::of_faces`]; native invalid input for a part not
    /// given.
    fn blend(
        &self,
        k: &Kernel,
        parts: &[&mut Brep],
    ) -> Result<crate::blend::foot_blend::FootBlend> {
        match self {
            Self::Edge { body, edge, pair } => {
                crate::blend::foot_blend::FootBlend::of_edge(k, part(parts, *body)?, *edge, *pair)
            }
            Self::Faces {
                bodies: [a, b],
                faces: [fa, fb],
                joint,
            } => crate::blend::foot_blend::FootBlend::of_faces(
                k,
                part(parts, *a)?,
                *fa,
                part(parts, *b)?,
                *fb,
                joint,
            ),
        }
    }

    /// Its curve over its interval: the edge's, or the curve given.
    ///
    /// # Errors
    ///
    /// Native invalid input for an edge with no curve or a part not given; those of the
    /// edge's interval.
    fn curve(&self, parts: &[&mut Brep]) -> Result<(Curve, Extent1d)> {
        match self {
            Self::Edge { body, edge, .. } => {
                let target = part(parts, *body)?;
                let curve = target
                    .edge(*edge)?
                    .curve
                    .clone()
                    .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
                Ok((curve, edge::interval(target, *edge)?))
            }
            Self::Faces { joint, .. } => Ok(((**joint).clone(), joint.natural_interval())),
        }
    }

    /// The tolerance its legs are read against ([`is_radius_supported`]): the smaller of its
    /// parts'.
    ///
    /// # Errors
    ///
    /// Native invalid input for a part not given.
    fn resolution(&self, parts: &[&mut Brep]) -> Result<f64> {
        let [a, b] = self.bodies();
        Ok(part(parts, a)?.tolerance().min(part(parts, b)?.tolerance()))
    }
}

/// Part `i` of `parts`, read.
///
/// # Errors
///
/// Native invalid input for a part not given.
fn part<'a>(parts: &'a [&mut Brep], i: usize) -> Result<&'a Brep> {
    parts
        .get(i)
        .map(|p| &**p)
        .ok_or_else(|| SolidError::invalid_input(OP, "a joint names a part that is not given"))
}

/// Part `i` of `parts`, for a classification that leaves it as it came in.
///
/// # Errors
///
/// Native invalid input for a part not given.
fn part_mut<'a>(parts: &'a mut [&mut Brep], i: usize) -> Result<&'a mut Brep> {
    parts
        .get_mut(i)
        .map(|p| &mut **p)
        .ok_or_else(|| SolidError::invalid_input(OP, "a joint names a part that is not given"))
}

/// Bead ends that meet ([`corner_beads`]): the point, each end as its joint's index and
/// whether it is the joint's start, and the site a refusal there names.
struct Corner {
    at: Point3,
    ends: Vec<(usize, bool)>,
    site: Site,
}

/// A bead's end: its joint's index and whether it is the joint's start.
type EndOf = (usize, bool);

/// Two beads that run on smoothly into each other at a corner: each one's end there, and its
/// length at that end (its span there).
type SmoothJoin = ([EndOf; 2], [f64; 2]);

/// A cut at an inside corner below 90 degrees still to place ([`corner_beads`]): the cut
/// bead's end at the corner, its length there, the bound on its part behind the wall, the cut,
/// and the corner's site.
type WallRun = (EndOf, f64, f64, WallCut, Site);

/// The refusal of a corner not built yet, at `site` ([`WeldGap::BeadsMeetAtVertex`]).
fn not_built_at(site: Site) -> SolidError {
    not_built(WeldGap::BeadsMeetAtVertex, site)
}

/// Which of a joint's ends its spans `along` (in order, [`spans_along`]) reach (its first span
/// starting at the start, its last ending at the end): only those can be in a corner.
fn ends_reached(along: &[BeadSpan]) -> [bool; 2] {
    [
        along.first().is_some_and(|s| s.from <= 0.0),
        along.last().is_some_and(|s| s.to >= 1.0),
    ]
}

/// `spans` checked and in order along a joint ([`BeadSpan::along`]); none named: the whole
/// joint.
///
/// # Errors
///
/// Those of [`BeadSpan::along`].
fn spans_along(spans: &[BeadSpan]) -> Result<Vec<BeadSpan>> {
    if spans.is_empty() {
        return Ok(vec![BeadSpan::WHOLE]);
    }
    BeadSpan::along(&spans.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>())
}

/// Joint `i`'s spans in `spans`, one list per joint, each in order along it ([`spans_along`]);
/// a joint with no list: the whole joint.
fn spans_of(spans: &[Vec<BeadSpan>], i: usize) -> &[BeadSpan] {
    spans.get(i).map_or(&[BeadSpan::WHOLE][..], Vec::as_slice)
}

/// The spans `along` (in order) cut to each of `stretches` in turn (fractions of the joint's
/// length, in order and not overlapping; `None`: the whole joint): a span wholly outside them
/// dropped, one a stretch cuts ending where it does. The pieces stay in order.
///
/// # Errors
///
/// Native invalid input for a stretch whose ends are not finite, outside `[0, 1]` or in the
/// wrong order, and stretches out of order or overlapping.
fn within_stretch(along: &[BeadSpan], stretches: Option<&[[f64; 2]]>) -> Result<Vec<BeadSpan>> {
    let Some(stretches) = stretches else {
        return Ok(along.to_vec());
    };
    let mut cut = Vec::new();
    let mut last = 0.0;
    for &[from, to] in stretches {
        if !(from.is_finite() && to.is_finite() && last <= from && from <= to && to <= 1.0) {
            return Err(SolidError::invalid_input(
                OP,
                "an edge's stretches run from 0 to 1 along it, in order, each starting where the one before ends or later",
            ));
        }
        last = to;
        cut.extend(
            along
                .iter()
                .filter_map(|s| BeadSpan::new(s.from.max(from), s.to.min(to)).ok()),
        );
    }
    Ok(cut)
}

/// The beads along `joints` on the parts `parts`, in one body: [`bead_body`]'s beads, each
/// joint an edge of one part or two faces of two parts along the line where they meet
/// ([`BeadJoint`]), so one weld can join several parts (a gusset on a plate against a tube:
/// gusset and plate, gusset and tube, tube and plate). `sizes` are one per joint, as the two
/// legs; `face`, `spans` and `ends` as [`bead_body`]'s.
///
/// Beads meet at a corner where their joints' ends lie within the weld's fit tolerance
/// ([`crate::blend::foot_blend::WELD_FIT_TOLERANCE`]) of each other, not only at a vertex
/// two edges share: a face is named by its part and its id, so two beads on different
/// parts' faces share a floor where they lie on the same face of the same part. The corners
/// are built and refused as [`bead_body`]'s (`generic-blend.md` §2.5, Corners). Every part is
/// only read: `parts` is mutable for the classification of the toes on their faces, which
/// leaves each as it came in.
///
/// # Errors
///
/// Native invalid input for no joint, sizes not one per joint, a joint naming a part not
/// given and an edge listed twice; [`crate::error::blend::BlendFailure::WeldNotBuilt`]
/// ([`WeldGap::BeadsMeetAtVertex`]) at the corner's point for a corner not built yet, as
/// [`bead_body`]'s, for a joint whose two ends both meet others there, and for ends linked
/// through others within the tolerance that are not all within it of each other; a leg below the
/// parts' resolution ([`BlendFailure::SizeBelowResolution`], naming the edge where the joint
/// is one); those of [`bead_body`], of the joints' foot blends and of the booleans.
pub fn beads_among(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
) -> Result<Brep> {
    beads_among_with(
        k,
        parts,
        joints,
        sizes,
        face,
        spans,
        ends,
        OutsideCorner::default(),
    )
}

/// [`beads_among`] with two beads round an outside corner meeting as `corner` asks
/// ([`OutsideCorner`], as [`bead_body_with`]'s).
///
/// # Errors
///
/// Those of [`beads_among`].
#[allow(clippy::too_many_arguments)]
pub fn beads_among_with(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<Brep> {
    Ok(beads_among_with_notices(k, parts, joints, sizes, face, spans, ends, corner)?.0)
}

/// [`beads_among_with`] and what it tells the user ([`BeadNotice`]).
///
/// # Errors
///
/// Those of [`beads_among`].
#[allow(clippy::too_many_arguments)]
pub fn beads_among_with_notices(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    spans: &[BeadSpan],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<(Brep, Vec<BeadNotice>)> {
    beads_among_within(k, parts, joints, sizes, face, spans, &[], ends, corner)
}

fn least_corner_point(points: impl IntoIterator<Item = Point3>) -> Option<Point3> {
    let norm = |x: f64| if x == 0.0 { 0.0 } else { x };
    points.into_iter().min_by(|p, q| {
        norm(p.x)
            .total_cmp(&norm(q.x))
            .then_with(|| norm(p.y).total_cmp(&norm(q.y)))
            .then_with(|| norm(p.z).total_cmp(&norm(q.z)))
    })
}

/// [`beads_among_with_notices`] with each joint's bead only within stretches of it (#24180
/// W20: a fillet weld round a branch tube on a main tube, two parts, stops where the angle
/// between the faces passes its limit or a leg runs off its face, [`joint_stretches`]):
/// `within` is one per joint, or empty; each the joint's stretches, fractions of its length as
/// `spans` are (`None`: the whole joint), in order and not overlapping. The weld's spans are cut
/// to them, as [`bead_body_within`] cuts them, a span cut ending in `ends` as any span's end
/// does. A joint whose stretches hold none of the weld builds nothing. A joint's end is in a
/// corner only where its own spans reach it, so only a joint cut short of a corner leaves it;
/// a joint dropped whole leaves the others' corners to the joints still meeting there.
///
/// # Errors
///
/// Those of [`beads_among`]; native invalid input for `within` neither empty nor one per
/// joint, a stretch whose ends are not finite, outside `[0, 1]` or in the wrong order, a joint's
/// stretches out of order or overlapping, and stretches that leave no joint any of the weld.
#[allow(clippy::too_many_arguments)]
pub fn beads_among_within(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: impl Into<BeadFace>,
    spans: &[BeadSpan],
    within: &[Option<Vec<[f64; 2]>>],
    ends: [BeadEnd; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<(Brep, Vec<BeadNotice>)> {
    crate::profile::profile_scope!(k, "weld::bead::beads_among_with_notices");
    use crate::blend::foot_blend::WELD_FIT_TOLERANCE;
    let face = halves_checked(face.into())?;
    if joints.is_empty() || sizes.len() != joints.len() {
        return Err(SolidError::invalid_input(
            OP,
            "beads take joints and one size per joint",
        ));
    }
    if !within.is_empty() && within.len() != joints.len() {
        return Err(SolidError::invalid_input(
            OP,
            "one stretch list per joint, or none",
        ));
    }
    for (i, joint) in joints.iter().enumerate() {
        for b in joint.bodies() {
            part(parts, b)?;
        }
        if let BeadJoint::Edge { body, edge, .. } = joint {
            let twice = joints
                .get(..i)
                .is_some_and(|before| before.iter().any(|other| matches!(other, BeadJoint::Edge { body: b, edge: e, .. } if b == body && e == edge)));
            if twice {
                return Err(SolidError::invalid_input(OP, "each edge is listed once"));
            }
        }
    }
    // each joint's spans within its stretches; a joint left none builds nothing
    let along = spans_along(spans)?;
    let mut kept_at = Vec::new();
    let (mut kept, mut kept_sizes, mut spans) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (joint, &size)) in joints.iter().zip(sizes).enumerate() {
        let mine = within_stretch(&along, within.get(i).and_then(Option::as_deref))?;
        if !mine.is_empty() {
            kept_at.push(i);
            kept.push(joint.clone());
            kept_sizes.push(size);
            spans.push(mine);
        }
    }
    if kept.is_empty() {
        return Err(SolidError::invalid_input(
            OP,
            "no joint's stretch holds any of the weld",
        ));
    }
    let (joints, sizes) = (&kept[..], &kept_sizes[..]);
    // the joints' ends, gathered where they lie within the fit tolerance of each other
    let mut found_ends: Vec<(usize, bool, Point3)> = Vec::new();
    for (i, joint) in joints.iter().enumerate() {
        let (curve, interval) = joint.curve(parts)?;
        for (at_start, t) in [(true, interval.min()), (false, interval.max())] {
            found_ends.push((i, at_start, curve.evaluate_point(k, t)?));
        }
    }
    // a group holds every end linked to it through ends within the tolerance, so the groups do
    // not depend on the joints' order: each end takes the smallest group number it is linked to
    let mut group: Vec<usize> = (0..found_ends.len()).collect();
    loop {
        let mut changed = false;
        for (a, &(_, _, p)) in found_ends.iter().enumerate() {
            for (b, &(_, _, q)) in found_ends.iter().enumerate() {
                let (Some(&ga), Some(&gb)) = (group.get(a), group.get(b)) else {
                    continue;
                };
                if ga != gb && p.distance(q) <= WELD_FIT_TOLERANCE {
                    let low = ga.min(gb);
                    for g in &mut group {
                        if *g == ga || *g == gb {
                            *g = low;
                        }
                    }
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut numbers = group.clone();
    numbers.sort_unstable();
    numbers.dedup();
    let mut found: Vec<Corner> = Vec::new();
    for n in numbers {
        let members: Vec<(usize, bool, Point3)> = found_ends
            .iter()
            .zip(&group)
            .filter(|&(_, &g)| g == n)
            .map(|(&e, _)| e)
            .collect();
        // the corner's point: the least of its ends by x, then y, then z, whatever their order
        let Some(at) = least_corner_point(members.iter().map(|e| e.2)) else {
            continue;
        };
        let site = Site::point(at);
        // ends linked through others but not all within the tolerance of each other: refused,
        // not joined as one corner or split by the joints' order
        if members.iter().any(|a| {
            members
                .iter()
                .any(|b| a.2.distance(b.2) > WELD_FIT_TOLERANCE)
        }) {
            return Err(not_built_at(site));
        }
        found.push(Corner {
            at,
            ends: members.iter().map(|e| (e.0, e.1)).collect(),
            site,
        });
    }
    let mut corners = Vec::new();
    for c in found {
        let mut meeting: Vec<usize> = c.ends.iter().map(|e| e.0).collect();
        meeting.sort_unstable();
        meeting.dedup();
        // a free end, or a closed joint's two ends meeting only each other: no corner
        if meeting.len() < 2 {
            continue;
        }
        // a closed joint whose ends both meet others there, as at a vertex: refused where its
        // spans reach both (an end no span reaches is a free end, not in the corner)
        let active: Vec<usize> = c
            .ends
            .iter()
            .filter(|&&(i, at_start)| {
                let [first, last] = ends_reached(spans_of(&spans, i));
                if at_start {
                    first
                } else {
                    last
                }
            })
            .map(|e| e.0)
            .collect();
        let mut distinct = active.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() != active.len() {
            return Err(not_built_at(c.site));
        }
        corners.push(c);
    }
    let mut notices = Vec::new();
    let at_sides = side_cuts(k, parts, joints, sizes, face, &spans, ends, &[])?;
    if corners.is_empty() && at_sides.iter().flatten().all(Option::is_none) {
        let body = beads_together(
            k,
            parts,
            joints,
            sizes,
            face,
            &spans,
            ends,
            &[],
            &[],
            &[],
            &mut notices,
        )?;
        return Ok((body, named_by(notices, &kept_at)));
    }
    let body = corner_beads(
        k,
        parts,
        joints,
        sizes,
        face,
        &spans,
        ends,
        &corners,
        &corner.into(),
        &mut notices,
    )?;
    Ok((body, named_by(notices, &kept_at)))
}

/// [`setback_below_resolution`]'s refusal for a joint that is no edge: a leg below the
/// smallest the parts build (`resolution`), naming no edge.
///
/// # Errors
///
/// [`BlendFailure::SizeBelowResolution`] for the first such leg.
fn below_resolution(legs: [f64; 2], resolution: f64) -> Result<()> {
    match legs
        .into_iter()
        .find(|&s| !is_radius_supported(s, resolution))
    {
        None => Ok(()),
        Some(size) => Err(SolidError::blend(
            OP,
            BlendFailure::SizeBelowResolution {
                size,
                tolerance: resolution,
            },
        )),
    }
}

/// The beads along `edges` (none meeting another, square at both ends along their whole
/// edges) in one body, each built as its own joint requires ([`bead_body`]'s choice, made per
/// bead): the planar bead's ([`beads_apart`]) for an edge straight between two planes
/// ([`crate::blend::foot_blend::FootBlend::is_planar`]) sized by two legs, the foot blend's
/// for every other; the two groups joined by a union, a lump each. Where the planar bead
/// refuses legs with an obtuse toe ([`WeldGap::ObtuseToe`]), which the foot blend builds, its
/// whole group is the foot blend's. A sagitta the planar group refuses names the smallest fit
/// over the foot blend's joints too, so a retry at it is not refused for its sagitta by them.
/// `notices` takes each bead's toes not proved on their faces ([`BeadNotice::ToeNotProved`]).
///
/// # Errors
///
/// Those of [`beads_apart`] but the obtuse toe, of the foot blend's beads, of the edges'
/// readings ([`crate::blend::foot_blend::FootBlend::of_edge`]) and of the union.
fn planar_and_foot(
    k: &mut Kernel,
    target: &mut Brep,
    edges: &[EdgeId],
    sizes: &[ChamferSize],
    face: BeadFace,
    pairs: &[Option<[FaceId; 2]>],
    notices: &mut Vec<BeadNotice>,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::planar_and_foot");
    use crate::blend::foot_blend::FootBlend;
    use crate::error::Reason;
    let pair_of = |i: usize| pairs.get(i).copied().flatten();
    // the planar bead is one arc's: two halves are always the foot blend's
    let arc = match face {
        BeadFace::Arc(sagitta) => Some(sagitta),
        BeadFace::Halves(_) => None,
    };
    let (mut planar, mut foot) = (Vec::new(), Vec::new());
    for (i, (&e, size)) in edges.iter().zip(sizes).enumerate() {
        let exact = arc.is_some()
            && matches!(size, ChamferSize::Distances(_))
            && FootBlend::of_edge(k, target, e, pair_of(i))?.is_planar();
        if exact {
            planar.push(i);
        } else {
            foot.push(i);
        }
    }
    // the edges, sizes and face pairs of the joints `at`, in that order, and those joints
    let pick = |at: &[usize]| {
        let mut picked = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &i in at {
            if let (Some(&e), Some(&size)) = (edges.get(i), sizes.get(i)) {
                picked.0.push(e);
                picked.1.push(size);
                picked.2.push(pair_of(i));
                picked.3.push(BeadJoint::Edge {
                    body: 0,
                    edge: e,
                    pair: pair_of(i),
                });
            }
        }
        picked
    };
    let mut bodies = Vec::new();
    if let (false, Some(sagitta)) = (planar.is_empty(), arc) {
        let (pe, ps, pp, _) = pick(&planar);
        match beads_apart(k, target, &pe, &ps, sagitta, &pp) {
            Ok(beads) => {
                bodies.extend(beads);
                // their toes were read at stations only ([`toes_on_faces`])
                for &i in &planar {
                    let (Some(&edge), Some(ChamferSize::Distances(legs))) =
                        (edges.get(i), sizes.get(i))
                    else {
                        continue;
                    };
                    let blend = FootBlend::of_edge(k, target, edge, pair_of(i))?;
                    let square = [BeadEnd::Square; 2];
                    let kept = |_: Point3| false;
                    for at in blend.strip_unproved_on(k, target, *legs, &[], square, &kept)? {
                        notices.push(BeadNotice::ToeNotProved { joint: i, at });
                    }
                }
            }
            Err(refused)
                if matches!(
                    refused.failure().map(|f| &f.reason),
                    Some(Reason::Blend(BlendFailure::WeldNotBuilt(
                        WeldGap::ObtuseToe
                    )))
                ) =>
            {
                foot.append(&mut planar);
                foot.sort_unstable();
            }
            // a toe off its face: built by [`beads_together`], which carries a toe over a round
            // (T201). Where it does not build: its own error where that is the kernel's
            // (cancelled, a defect) or a toe of another joint than the planar bead named (that
            // joint carried, this one blocks); else the planar bead's refusal stands
            Err(refused) if toe_off_face(&refused) => {
                let (_, ps, _, pj) = pick(&planar);
                let square = [BeadEnd::Square; 2];
                let mut told = Vec::new();
                match beads_together(
                    k,
                    &mut [&mut *target],
                    &pj,
                    &ps,
                    face,
                    &[],
                    square,
                    &[],
                    &[],
                    &[],
                    &mut told,
                ) {
                    Ok(bead) => {
                        bodies.push(bead);
                        notices.extend(named_by(told, &planar));
                    }
                    Err(stop) if stop.is_cancelled() || is_defect(&stop) => return Err(stop),
                    Err(other)
                        if toe_off_face(&other)
                            && other.failure().map(|f| f.site.edge)
                                != refused.failure().map(|f| f.site.edge) =>
                    {
                        return Err(other)
                    }
                    Err(_) => return Err(refused),
                }
            }
            Err(refused) => {
                // the planar joints first, then the foot blend's: the fit over those after
                // the last planar one
                let last = planar.len().saturating_sub(1);
                let mut all = planar.clone();
                all.extend_from_slice(&foot);
                let (_, asz, _, aj) = pick(&all);
                return Err(smallest_sagitta_fit(
                    k,
                    &[&mut *target],
                    &aj,
                    &asz,
                    last,
                    &[],
                    face,
                    refused,
                ));
            }
        }
    }
    if !foot.is_empty() {
        let (_, fs, _, fj) = pick(&foot);
        let square = [BeadEnd::Square; 2];
        let mut told = Vec::new();
        bodies.push(beads_together(
            k,
            &mut [&mut *target],
            &fj,
            &fs,
            face,
            &[],
            square,
            &[],
            &[],
            &[],
            &mut told,
        )?);
        notices.extend(named_by(told, &foot));
    }
    let mut body: Option<Brep> = None;
    for bead in bodies {
        body = Some(match body {
            None => bead,
            Some(joined) => crate::boolean::api_brep::boolean_union(k, joined, bead)?,
        });
    }
    body.ok_or_else(|| {
        SolidError::invalid_input(OP, "a weld bead takes edges and one size per edge")
    })
}

/// The beads along `joints` in one body, none of them meeting at a corner ([`bead_body`],
/// [`beads_among`]);
/// `behind` per edge the blocks a neighbour's wall cuts from it afterwards ([`WallCut`]):
/// a toe inside one of them may leave its face, as the cut removes it. `past` per joint the
/// lengths its bead is carried past its start and its end
/// ([`crate::blend::foot_blend::FootBlend::carried_past`]), to be cut at a mitre
/// afterwards: built past the joint, checked on it (toes and gates are the joint's own, as a
/// wrap-around's piece is not checked either); the spans keep their places on the joint, a
/// span reaching a carried end running on to it. `square` per joint whether its start, its
/// end, is a corner (none: neither): a span reaching it ends square there whatever `ends`
/// says (#17916, the corner joined square;
/// [`crate::blend::foot_blend::FootBlend::span_shapes`]). `spans` are one list per joint, each
/// in order along it ([`spans_along`]; a joint with none: the whole joint). `notices` takes, once
/// the beads are built, each edge's toes not proved on their faces ([`BeadNotice::ToeNotProved`]).
///
/// # Errors
///
/// Those of [`bead_body`].
#[allow(clippy::too_many_arguments)]
fn beads_together(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: BeadFace,
    spans: &[Vec<BeadSpan>],
    ends: [BeadEnd; 2],
    behind: &[Vec<WallCut>],
    past: &[[f64; 2]],
    square: &[[bool; 2]],
    notices: &mut Vec<BeadNotice>,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::beads_together");
    use crate::blend::foot_blend::{close_bead_body, BeadWeld, WELD_FIT_TOLERANCE};
    let tol = WELD_FIT_TOLERANCE;
    // each joint's own, closed alone
    let mut alone: Vec<Brep> = Vec::new();
    // what does not depend on the sagitta first, on every joint: a leg below the body's
    // resolution (as the planar bead's frame refuses it: built, such a leg is a sliver, or
    // fails in the skin) and a toe off its face. So a retry at the sagitta that fits is not
    // refused for one of them
    let mut built: Vec<JointBlend> = Vec::new();
    let mut resolutions = Vec::new();
    // how each built joint's toes lie on their faces, and its blend and spans on the joint itself,
    // not carried past it
    let mut toes_read = Vec::new();
    // each built joint's index in `joints`, and the beads carried over a round ([`carried_beads`])
    let mut which = Vec::new();
    let mut carried: Vec<Brep> = Vec::new();
    for (i, (joint, size)) in joints.iter().zip(sizes).enumerate() {
        let ChamferSize::Distances(legs) = *size else {
            return Err(SolidError::invalid_input(
                OP,
                "a weld bead's size is its two legs",
            ));
        };
        let blend = {
            crate::profile::profile_scope!(k, "weld::bead::together_blend");
            joint
                .blend(k, parts)?
                .with_square_ends(square.get(i).copied().unwrap_or_default())
        };
        let resolution = joint.resolution(parts)?;
        match joint {
            BeadJoint::Edge { edge: e, .. } => {
                setback_below_resolution(OP, *e, legs, resolution)
                    .map_err(|refused| refused.or_at(Site::edge(TargetEdge::of_target(*e))))?;
            }
            BeadJoint::Faces { .. } => below_resolution(legs, resolution)?,
        }
        let cuts = behind.get(i).map_or(&[][..], Vec::as_slice);
        // a toe at the wall's own foot lies on the wall's plane to rounding only
        let slack = 1e-9 * (1.0 + legs[0].max(legs[1]));
        let mine = spans_of(spans, i);
        let params = span_parameters(k, &blend, mine)?;
        let excused = |p: Point3| cuts.iter().any(|c| c.holds(p, slack));
        crate::profile::profile_scope!(k, "weld::bead::together_checks");
        let toes = match joint {
            BeadJoint::Edge { body, .. } => blend.toes_on_faces_except(
                k,
                part_mut(parts, *body)?,
                legs,
                &params,
                ends,
                &excused,
            ),
            BeadJoint::Faces { bodies: [a, b], .. } => blend.toes_on_bodies_except(
                k,
                [part(parts, *a)?, part(parts, *b)?],
                legs,
                &params,
                ends,
                &excused,
            ),
        };
        let toes = match toes {
            Ok(toes) => toes,
            // a toe off its flat face over a round (an edge break, a bend): carried over it
            // where nothing else shapes this joint's bead (no wall cut, not carried past, no
            // corner at either end, square ends); where the carry declines, the refusal. An
            // error of the carry itself is this call's
            Err(refused) => {
                let plain = behind.get(i).is_none_or(Vec::is_empty)
                    && past.get(i).is_none_or(|by| by.iter().all(|&b| b <= 0.0))
                    && square.get(i).is_none_or(|&[a, b]| !a && !b)
                    && ends == [BeadEnd::Square; 2];
                if plain && toe_off_face(&refused) {
                    if let Some(beads) = carried_beads(k, parts, joint, &blend, legs, face, mine)? {
                        // (one body per span: the joint's own bead)
                        let mut own = None;
                        for bead in beads {
                            own = Some(united(k, own, bead)?);
                        }
                        carried.extend(own);
                        continue;
                    }
                }
                return Err(refused);
            }
        };
        // a toe past its face over an opening: a point of its plane, whose domain may end there
        let blend = if toes.past {
            blend.on_whole_planes(legs)?
        } else {
            blend
        };
        // an arc only on supports where its bound is proved: refused here, before any
        // joint's sagitta is read against its size (a convex arc straight between two
        // planes is the planar bead's, and is not gated); a concave half beside a convex one
        // passes both gates
        if face.any_concave() {
            blend.concave_gate(k, legs, &params)?;
        }
        if face.any_convex() {
            blend.convex_gate(k, legs, &params)?;
            // and no other face of the part over the bead beyond a toe.
            // shortcut: one part's faces only; a bead between two parts is not checked for
            // faces beyond its toes (as FootBlend::body's beads between two bodies are not),
            // until toe_normals_clear reads the faces of two bodies
            if let BeadJoint::Edge { body, .. } = joint {
                blend.toe_normals_clear_except(
                    k,
                    part_mut(parts, *body)?,
                    legs,
                    &params,
                    &excused,
                )?;
            }
        }
        let on_joint = (blend.clone(), params.clone());
        let (blend, params) = match past.get(i) {
            Some(&by) if by.iter().any(|&b| b > 0.0) => {
                // the farthest a foot stands from the root: a leg, and the arc's rise past it
                let carried = blend.carried_past(k, by, legs[0].max(legs[1]) + rise(face))?;
                // each span where it was on the joint, by its share of the carried length; a
                // span reaching an end runs on to the carried end (a corner's end, Q286)
                let [before, after] = by;
                let length = Curve::from(blend.leader().clone()).length(
                    k,
                    blend.interval(),
                    LENGTH_ACCURACY,
                )?;
                let whole = length + before + after;
                let share = |s: f64| {
                    if s <= 0.0 || s >= 1.0 {
                        s
                    } else {
                        (before + s * length) / whole
                    }
                };
                let on = mine
                    .iter()
                    .map(|s| BeadSpan::new(share(s.from), share(s.to)))
                    .collect::<Result<Vec<_>>>()?;
                let params = span_parameters(k, &carried, &on)?;
                (carried, params)
            }
            _ => (blend, params),
        };
        built.push((legs, blend, params));
        toes_read.push((toes, on_joint));
        resolutions.push(resolution);
        which.push(i);
    }
    let mut defined = Vec::new();
    for (b, ((legs, blend, params), &resolution)) in built.iter().zip(&resolutions).enumerate() {
        crate::profile::profile_scope!(k, "weld::bead::together_spans");
        let i = which.get(b).copied().unwrap_or(b);
        let legs = *legs;
        let mut made = Vec::new();
        let mut body = Brep::new_with_infinite_region()?;
        body.set_editing_enabled(true);
        // on a closed joint a span that starts at the joint's start and one that ends at its
        // end meet at the seam: one piece, with no caps and no shaped ends there; at a corner
        // a span's end is square, capped
        let across = blend.meets_across_seam(params);
        for (j, &p) in params.iter().enumerate() {
            let caps = [!(across && j == 0), !(across && j + 1 == params.len())];
            let shapes = blend.span_shapes(params, j, ends);
            match blend.add_span_capped(k, &mut body, legs, face, tol, p, shapes, caps) {
                Ok(faces) => made.extend(faces),
                // a refusal's size over all of the joint's spans, not the failed one's alone,
                // and a sagitta's over the joints still to come
                Err(refused) => {
                    let refused = blend.fit_over(k, legs, face, params, refused)?;
                    let refused = no_leg_below_resolution(resolution, refused);
                    let refused =
                        smallest_sagitta_fit(k, parts, joints, sizes, i, spans, face, refused);
                    return Err(ends_at_sagitta_fit(k, &built, face, ends, refused));
                }
            }
        }
        let weld = BeadWeld {
            legs,
            face,
            spans: params.clone(),
            ends,
            tol,
        };
        alone.push(body);
        defined.push((made, weld));
    }
    // Each joint's faces are closed alone and its beads then put beside the others'. Beads that
    // run into each other (two ribs crossing) lie partly inside one another and may share an
    // edge: stitched together, which faces belong to which bead is found again by rays, and a
    // bead taken for another's hollow gave the wrong volume.
    {
        crate::profile::profile_scope!(k, "weld::bead::together_close");
        for ((body, (_, blend, _)), (made, weld)) in alone.iter_mut().zip(&built).zip(&defined) {
            k.check_cancelled(OP)?;
            close_bead_body(k, body, tol)?;
            blend.define_faces(body, made, weld)?;
        }
    }
    let first = alone.len();
    alone.extend(carried);
    let joined = beside_each_other(k, alone, first)?;
    for (((legs, ..), &i), (toes, (blend, params))) in built.iter().zip(&which).zip(toes_read) {
        // (none where the bead is cut away)
        let cuts = behind.get(i).map_or(&[][..], Vec::as_slice);
        let cut = |p: Point3| cuts.iter().any(|c| c.holds(p, tol));
        let places = match (joints.get(i), toes.places) {
            // one part's toes were read at stations only. Asked last, so a build refused pays
            // nothing for it
            (Some(BeadJoint::Edge { body, .. }), _) => {
                let part = part_mut(parts, *body)?;
                blend.strip_unproved_on(k, part, *legs, &params, ends, &cut)?
            }
            // two parts' strips are proved before anything is built
            (_, Some(places)) => places.into_iter().map(Some).collect(),
            _ => Vec::new(),
        };
        for at in places {
            if at.is_some_and(cut) {
                continue;
            }
            notices.push(BeadNotice::ToeNotProved { joint: i, at });
        }
    }
    joined.ok_or_else(|| defect("no bead was made, though every joint is built or refused"))
}

/// `bead` united with `body`, the beads joined with it so far (none yet: itself).
///
/// # Errors
///
/// The union's.
fn united(k: &mut Kernel, body: Option<Brep>, bead: Brep) -> Result<Brep> {
    match body {
        None => Ok(bead),
        Some(body) => crate::boolean::api_brep::boolean_union(k, body, bead),
    }
}

/// `beads` in one body, each as it is: copied in beside the others, nothing glued, cut or sorted
/// into solids and hollows again, so beads may run into each other. The body's tolerance is the
/// widest of theirs, as if they had been closed together. `None` for no beads.
///
/// The faces of the beads from the one at `planes` on are copied as the planes they lie in where they
/// are flat, as a union copies those of the body it adds: a carried bead. The first bead stays as it is.
///
/// # Errors
///
/// Those of the copies and of the tolerance; [`SolidError::Cancelled`].
fn beside_each_other(k: &mut Kernel, beads: Vec<Brep>, planes: usize) -> Result<Option<Brep>> {
    let widest = beads.iter().map(Brep::tolerance).fold(0.0, f64::max);
    let mut beads = beads.into_iter();
    let Some(mut all) = beads.next() else {
        return Ok(None);
    };
    if beads.as_slice().is_empty() {
        return Ok(Some(all));
    }
    for (i, bead) in (1..).zip(beads) {
        k.check_cancelled(OP)?;
        let flat = i >= planes;
        crate::boolean::merge::p3::combine_brep(k, &mut all, &bead, None, None, flat)?;
    }
    crate::topology::brep::p2::set_tolerance(k, &mut all, widest, true, true)?;
    all.refresh_cached_topology();
    all.use_arena_naming()?;
    Ok(Some(all))
}

/// Whether `refused` is a toe off its face ([`NoRoomReason::LegPastFace`]) or a station with
/// no toe at the leg ([`NoRoomReason::NoToeAtLeg`]): what a toe over a round is refused as
/// before it is carried ([`carried_beads`]).
fn toe_off_face(refused: &SolidError) -> bool {
    matches!(
        refused.failure().map(|f| &f.reason),
        Some(crate::error::Reason::Blend(BlendFailure::NoRoom(
            NoRoomReason::LegPastFace | NoRoomReason::NoToeAtLeg
        )))
    )
}

/// Whether `error` is the kernel's own fault ([`BlendFailure::Defect`]), not a refusal of
/// the request.
fn is_defect(error: &SolidError) -> bool {
    matches!(
        error.failure().map(|f| &f.reason),
        Some(crate::error::Reason::Blend(BlendFailure::Defect { .. }))
    )
}

/// How many steps of its angle the round under a carried toe is checked at, at each station:
/// each point found on the round's face shows the round circular there. A check's density,
/// not derived from the faces.
const ROUND_STEPS: u32 = 8;

/// The round a carried toe lies on, in the section's plane, as offsets from the root.
#[derive(Debug, Clone, Copy)]
struct Round {
    /// Where the round leaves the flat face.
    from: Vec3,
    /// The round's centre.
    centre: Vec3,
    /// Its radius.
    radius: f64,
}

/// One toe of a carried bead: its offset from the root in the section's plane, and the round
/// it lies on where it runs over one.
#[derive(Debug, Clone, Copy)]
struct CarriedToe {
    at: Vec3,
    round: Option<Round>,
}

/// Whether the point `p` lies on `face` of `target` (its `surface` over `domain`), its
/// boundary included: [`toe_on_face`] on any surface, within the face's tolerance or the
/// body's, the coarser; a point that does not drop onto the surface lies on none. `target` is
/// left as it came in.
///
/// # Errors
///
/// Those of the evaluation and of [`face_holds`].
fn lies_on(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    surface: &Surface,
    domain: &Extent2d,
    p: Point3,
) -> Result<bool> {
    let Some(uv) = dropped(k, surface, domain, p, None)? else {
        return Ok(false);
    };
    let tol = target.face(face)?.tolerance.max(target.tolerance());
    if surface.evaluate_point(k, uv)?.distance(p) > tol {
        return Ok(false);
    }
    face_holds(k, target, face, uv)
}

/// Whether `offset` from each of `roots` lies on `face` of `target` ([`lies_on`]).
///
/// # Errors
///
/// Those of [`lies_on`] and of the face's surface.
fn on_face_at(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    roots: &[Point3],
    offset: Vec3,
) -> Result<bool> {
    let surface = target
        .face(face)?
        .surface
        .clone()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for &root in roots {
        if !lies_on(k, target, face, &surface, &domain, root + offset)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The toe of the leg `leg` along the flat `face` of `target` from each of `roots`, the face
/// leaving the root along the unit `u` with the bead on the side of the unit `m` (in the
/// section's plane, square to `u`): on the face at the leg, or carried over the round the
/// face runs on into where it ends (an edge break, a bend: another face of `target`, none of
/// `others`, tangent to it there and circular in the section, the same at every root), the
/// toe on that round at the leg's straight distance from the root (what a leg gauge
/// measures). `None` where the toe is neither: the face ends at a sharp edge, the round is not
/// circular or not the same all along, or the leg reaches past it.
///
/// # Errors
///
/// Those of the classifications and the evaluations.
fn carried_toe(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    others: &[FaceId],
    [u, m]: [Vec3; 2],
    leg: f64,
    roots: &[Point3],
) -> Result<Option<CarriedToe>> {
    if on_face_at(k, target, face, roots, u * leg)? {
        return Ok(Some(CarriedToe {
            at: u * leg,
            round: None,
        }));
    }
    // where the face ends along u: halved down to a ten-billionth of the leg found
    let (mut lo, mut hi) = (0.0_f64, leg);
    for _ in 0..80 {
        if hi - lo <= 1e-10 * (1.0 + hi) {
            break;
        }
        let mid = 0.5 * (lo + hi);
        if on_face_at(k, target, face, roots, u * mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if !is_radius_supported(lo, resolution(k, target)) {
        return Ok(None);
    }
    let Some(&middle) = roots.get(roots.len() / 2) else {
        return Ok(None);
    };
    let faces = target.face_list().to_vec();
    for g in faces {
        if g == face || others.contains(&g) {
            continue;
        }
        let Some(surface) = target.face(g)?.surface.clone() else {
            continue;
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        if !lies_on(k, target, g, &surface, &domain, middle + u * lo)? {
            continue;
        }
        if let Some(toe) = round_toe(k, target, g, (&surface, &domain), [u, m], lo, leg, roots)? {
            return Ok(Some(toe));
        }
    }
    Ok(None)
}

/// The toe at the leg `leg` on the round `g` of `target` (its surface over its domain) that a
/// flat face leaves `a` from each of `roots` along `u` ([`carried_toe`]): the circle tangent to
/// `u` there, turning away from the bead's side `m`, through the round's point nearest the
/// face's plane at the leg, proved on `g` at [`ROUND_STEPS`] steps from the face to the toe at
/// every root. `None` where the round does not turn away from the bead, the leg is past the
/// circle's reach or any point checked is off `g`.
///
/// # Errors
///
/// Those of the classifications and the evaluations.
#[allow(clippy::too_many_arguments)]
fn round_toe(
    k: &Kernel,
    target: &mut Brep,
    g: FaceId,
    (surface, domain): (&Surface, &Extent2d),
    [u, m]: [Vec3; 2],
    a: f64,
    leg: f64,
    roots: &[Point3],
) -> Result<Option<CarriedToe>> {
    let Some(&middle) = roots.get(roots.len() / 2) else {
        return Ok(None);
    };
    let from = middle + u * a;
    let Some(uv) = dropped(k, surface, domain, from + u * (leg - a), None)? else {
        return Ok(None);
    };
    let x = surface.evaluate_point(k, uv)? - from;
    let (along, down) = (x.dot(u), x.dot(m));
    // a round turns away from the bead (into the part): a face running on flat or rising
    // toward the bead is no round (a face split, a step)
    let tol = target.face(g)?.tolerance.max(target.tolerance());
    if down >= -tol {
        return Ok(None);
    }
    // the circle tangent to u at the face's end through that point
    let radius = -(along * along + down * down) / (2.0 * down);
    if !radius.is_finite() {
        return Ok(None);
    }
    // the point `phi` round the circle from the face's end, from the root
    let round = |phi: f64| {
        let (s, c) = det::sin_cos(phi);
        u * a + (m * (c - 1.0) + u * s) * radius
    };
    // its distance from the root grows with phi up to the circle's far side from the root
    let far = std::f64::consts::PI - det::atan2(a, radius);
    if round(far).length() < leg {
        return Ok(None);
    }
    let (mut lo, mut hi) = (0.0_f64, far);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if round(mid).length() < leg {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let turn = 0.5 * (lo + hi);
    for step in 1..=ROUND_STEPS {
        let phi = turn * f64::from(step) / f64::from(ROUND_STEPS);
        if !on_face_at(k, target, g, roots, round(phi))? {
            return Ok(None);
        }
    }
    Ok(Some(CarriedToe {
        at: round(turn),
        round: Some(Round {
            from: u * a,
            centre: u * a - m * radius,
            radius,
        }),
    }))
}

/// The circular arc about `centre` of `radius` from `from` to `to`, the short way.
///
/// # Errors
///
/// Native invalid input for points at the centre or opposite each other; those of the
/// circle's construction.
fn arc_between(centre: Point3, radius: f64, from: Point3, to: Point3) -> Result<Curve> {
    let x = (from - centre).unitize()?;
    let w = to - centre;
    let y = (w - x * w.dot(x)).unitize()?;
    let turn = det::atan2(w.dot(y), w.dot(x));
    let mut placement = Axis2Placement::default();
    placement.set_canonical(centre, x, y)?;
    Ok(Curve::from(BSplineCurve::create_circle_segment(
        3,
        &placement,
        radius,
        0.0,
        turn.to_degrees(),
        NurbCircleParam::Quadratic,
    )?))
}

/// Whether the chord `[p0, p1]` (offsets from the root in the section's plane) stays clear of
/// the part under `toe`, its face leaving the root along `u` with the bead on the side of `m`:
/// on the bead's side of the flat strip (within `tol`) wherever it is over the strip, and
/// outside the round's circle (by `tol`) wherever it is past where the round leaves the face.
/// Exact over the whole chord: the strip's side is linear along it, the circle's inside
/// quadratic.
fn chord_clear([p0, p1]: [Vec3; 2], toe: &CarriedToe, [u, m]: [Vec3; 2], tol: f64) -> bool {
    let chord = p1 - p0;
    // how far past where the round leaves the face a point of the chord is, along u: linear,
    // `past_start + past_rate * t` at `t` (0 at p0, 1 at p1); over the strip where it is <= 0
    let (past_start, past_rate) = match toe.round {
        Some(round) => (p0.dot(u) - round.from.dot(u), chord.dot(u)),
        None => (-1.0, 0.0),
    };
    // where it crosses from strip to round, inside the chord (a rate of 0 crosses nowhere: the
    // quotient is infinite or not a number, and filtered out)
    let cross = Some(-past_start / past_rate).filter(|&t| t > 0.0 && t < 1.0);
    // the strip's side is linear along the chord: its least over the strip is at an end
    for t in [0.0, 1.0].into_iter().chain(cross) {
        if past_start + past_rate * t <= 0.0 && (p0 + chord * t).dot(m) < -tol {
            return false;
        }
    }
    let Some(round) = toe.round else {
        return true;
    };
    // inside the circle shrunk by tol where |p0 - centre + t chord|^2 < (radius - tol)^2: a
    // quadratic in t, below 0 between its two roots
    let inner = round.radius - tol;
    let offset = p0 - round.centre;
    let square = chord.dot(chord);
    if inner <= 0.0 || square <= 0.0 {
        return true;
    }
    let linear = 2.0 * offset.dot(chord);
    let constant = offset.dot(offset) - inner * inner;
    let discriminant = linear * linear - 4.0 * square * constant;
    if discriminant <= 0.0 {
        return true;
    }
    let spread = discriminant.sqrt();
    let mut lo = ((-linear - spread) / (2.0 * square)).max(0.0);
    let mut hi = ((-linear + spread) / (2.0 * square)).min(1.0);
    // and past where the round leaves the face
    if past_rate > 0.0 {
        lo = lo.max(-past_start / past_rate);
    } else if past_rate < 0.0 {
        hi = hi.min(-past_start / past_rate);
    } else if past_start <= 0.0 {
        return true;
    }
    lo >= hi
}

/// The bead of `joint` ([`beads_together`]'s, its foot blend `blend`) at `legs`, flat
/// (`sagitta` 0), along `spans`, square at each span's ends, where a toe runs off its flat
/// face over a round (T201: an edge break, a sheet's bend): the leg goes on over the round,
/// its toe on it at the leg's straight distance from the root ([`carried_toe`]), and the bead
/// lies on the face and the round up to it. Built as its section swept along the joint, one
/// body per span: the root, each leg's strip and round, and the bead's face, the chord between
/// the toes. `None` where it does not apply: a curved bead face (a nonzero `sagitta`: its swept
/// wall would have no blend definition), a joint not straight between two planes, a toe
/// neither on its face nor on a round ([`carried_toe`]), no toe carried, or a chord that would
/// cut into a round or a face ([`chord_clear`]). Every part is left as it came in.
///
/// # Errors
///
/// Those of the classifications, the evaluations and the sweeps; native invalid input for a
/// part not given.
fn carried_beads(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joint: &BeadJoint,
    blend: &crate::blend::foot_blend::FootBlend,
    legs: [f64; 2],
    face: BeadFace,
    spans: &[BeadSpan],
) -> Result<Option<Vec<Brep>>> {
    // a curved bead face over a round would be a swept wall with no blend definition of its
    // own: not carried, refused as before; nor two halves (flat ones too), two faces, not the
    // chord this sweeps
    if face != BeadFace::Arc(0.0) {
        return Ok(None);
    }
    let (curve, interval) = joint.curve(parts)?;
    let start = curve.evaluate_point(k, interval.min())?;
    let end = curve.evaluate_point(k, interval.max())?;
    let bodies = joint.bodies();
    let [b0, b1] = bodies;
    let tol = part(parts, b0)?
        .tolerance()
        .max(part(parts, b1)?.tolerance());
    if !straight(&curve, start, end, tol)? {
        return Ok(None);
    }
    let run = end - start;
    let length = run.length();
    let dir = run.unitize()?;
    // each support's face and its way into the face from the root, square to the joint
    let mut sides = Vec::with_capacity(2);
    for side in blend.sides() {
        let Some(face) = side.face else {
            return Ok(None);
        };
        if !matches!(side.surface.kind(), SurfaceKind::Plane(_)) {
            return Ok(None);
        }
        let domain = side.surface.natural_uv_domain_with_nurb(k)?;
        let Some(uv) = dropped(k, &side.surface, &domain, start, None)? else {
            return Ok(None);
        };
        let Some(n) = crate::blend::foot_blend::normal_at(k, &side.surface, uv)? else {
            return Ok(None);
        };
        sides.push((face, (n.cross(dir) * side.side).unitize()?));
    }
    let [(f0, u0), (f1, u1)] = <[_; 2]>::try_from(sides)
        .map_err(|_| defect("a foot blend gave other than its two supports"))?;
    // each face's way toward the bead, square to its own way in
    let m0 = (u1 - u0 * u0.dot(u1)).unitize()?;
    let m1 = (u0 - u1 * u1.dot(u0)).unitize()?;
    let mut roots = Vec::new();
    for s in spans {
        for j in 0..=TOE_PIECES {
            let share = s.from + (s.to - s.from) * f64::from(j) / f64::from(TOE_PIECES);
            roots.push(start + run * share);
        }
    }
    let one_part = b0 == b1;
    let mut toes = Vec::with_capacity(2);
    for (i, (face, other, frame)) in [(f0, f1, [u0, m0]), (f1, f0, [u1, m1])]
        .into_iter()
        .enumerate()
    {
        let alone = [other];
        let others: &[FaceId] = if one_part { &alone } else { &[] };
        let (Some(&b), Some(&leg)) = (bodies.get(i), legs.get(i)) else {
            return Ok(None);
        };
        let target = part_mut(parts, b)?;
        match carried_toe(k, target, face, others, frame, leg, &roots)? {
            Some(toe) => toes.push((toe, frame)),
            None => return Ok(None),
        }
    }
    let [(t0, frame0), (t1, frame1)] =
        <[_; 2]>::try_from(toes).map_err(|_| defect("a bead gave other than its two toes"))?;
    if t0.round.is_none() && t1.round.is_none() {
        return Ok(None);
    }
    // the bead's face, the chord between the toes, clear of each face and round over its
    // whole length (exactly: the chord is a line, the round a circle)
    if !chord_clear([t0.at, t1.at], &t0, frame0, tol)
        || !chord_clear([t0.at, t1.at], &t1, frame1, tol)
    {
        return Ok(None);
    }
    // swept counter-clockwise about the sweep, as the planar bead's ([`Frame::sweep`])
    let ccw = t0.at.cross(t1.at).dot(dir) > 0.0;
    let mut beads = Vec::new();
    for s in spans {
        let (from, to) = (s.from * length, s.to * length);
        let (base, way) = if ccw { (from, dir) } else { (to, -dir) };
        let root = start + dir * base;
        let mut curves = Vec::new();
        // out along the first leg to its toe
        match t0.round {
            Some(r) => {
                curves.push(Curve::from(create_line_segment(root, root + r.from)?));
                curves.push(arc_between(
                    root + r.centre,
                    r.radius,
                    root + r.from,
                    root + t0.at,
                )?);
            }
            None => curves.push(Curve::from(create_line_segment(root, root + t0.at)?)),
        }
        // the bead's face to the second toe
        curves.push(Curve::from(create_line_segment(
            root + t0.at,
            root + t1.at,
        )?));
        // and back along the second leg to the root
        match t1.round {
            Some(r) => {
                curves.push(arc_between(
                    root + r.centre,
                    r.radius,
                    root + t1.at,
                    root + r.from,
                )?);
                curves.push(Curve::from(create_line_segment(root + r.from, root)?));
            }
            None => curves.push(Curve::from(create_line_segment(root + t1.at, root)?)),
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        beads.push(create_linear_sweep(k, &refs, way, to - from, true)?);
    }
    Ok(Some(beads))
}

/// A joint as [`beads_together`] builds it: its legs, its foot blend and its spans as leader
/// parameters.
type JointBlend = ([f64; 2], crate::blend::foot_blend::FootBlend, Vec<[f64; 2]>);

/// `refused` as it is, unless it names a sagitta that fits (0 where no sagitta builds,
/// [`sagitta_fit_of`]) and, at that sagitta, a span of
/// one of `joints` (each its legs, foot blend and spans as leader parameters) is too short
/// for its shaped `ends`: then that span's refusal, the one a retry at the fit would meet, in
/// its place (#23931). An end's zone is the bead's height (a taper) or reach (a rounded end),
/// which the sagitta changes, so a fit that builds no span is not named. Every joint is
/// checked: a retry builds them all at the fit.
fn ends_at_sagitta_fit(
    k: &Kernel,
    joints: &[JointBlend],
    face: BeadFace,
    ends: [BeadEnd; 2],
    refused: SolidError,
) -> SolidError {
    crate::profile::profile_scope!(k, "weld::bead::ends_at_sagitta_fit");
    if ends == [BeadEnd::Square; 2] {
        return refused;
    }
    let Some(at) = face_at_fit(face, &refused) else {
        return refused;
    };
    for (legs, blend, params) in joints {
        if let Err(short) = blend.ends_fit(k, *legs, at, params, ends) {
            return short;
        }
    }
    refused
}

/// `refused` without its size where that is a leg below the smallest a body of `tolerance` builds
/// ([`is_radius_supported`]: eight times its tolerance): a retry at such a leg is refused for
/// its size before anything else is read ([`bead_body`]'s first pass, as the planar bead's
/// frame), so it is not a size that builds, and none is named. Nor does it say that no leg
/// builds ([`crate::error::Failure::none_builds`]): that no leg on that side builds would rest
/// on the feet missed at the stations tried, which are samples, not a proof.
fn no_leg_below_resolution(tolerance: f64, refused: SolidError) -> SolidError {
    let mut failure = match refused {
        SolidError::Failed(failure) => failure,
        other => return other,
    };
    if let Some(fit) = failure.fit {
        if matches!(fit.measure, FitMeasure::Leg) && !is_radius_supported(fit.size, tolerance) {
            failure.fit = None;
        }
    }
    if failure.none_builds == Some(FitMeasure::Leg) {
        failure.none_builds = None;
    }
    SolidError::Failed(failure)
}

/// `refused`, the refusal of joint `at` of `joints` for a sagitta too large, with the smallest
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
    parts: &[&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    at: usize,
    spans: &[Vec<BeadSpan>],
    face: BeadFace,
    refused: SolidError,
) -> SolidError {
    crate::profile::profile_scope!(k, "weld::bead::smallest_sagitta_fit");
    let mut failure = match refused {
        SolidError::Failed(failure) => failure,
        other => return other,
    };
    // where no sagitta builds, the joints after `at` are looked at as for a sagitta of 0:
    // none fits below it, and one that fails otherwise is returned as for any sagitta. A
    // half's fit is that half's over them, the other half as asked
    let none = failure
        .none_builds
        .filter(|&m| is_sagitta(m))
        .map(|m| Fit::closed(0.0, m, Bound::AtMost, None));
    let Some(mut fit) = failure.fit.filter(|f| is_sagitta(f.measure)).or(none) else {
        return SolidError::Failed(failure);
    };
    for (j, (joint, size)) in joints.iter().zip(sizes).enumerate().skip(at + 1) {
        let ChamferSize::Distances(legs) = *size else {
            continue;
        };
        let size = joint.blend(k, parts).and_then(|blend| {
            let params = span_parameters(k, &blend, spans_of(spans, j))?;
            blend.sagitta_that_fits(k, legs, face, fit.measure, &params)
        });
        let size = match size {
            Ok(size) => size,
            Err(other) if other.is_refusal() => continue,
            Err(other) => return other,
        };
        if size < fit.size {
            let edge = match joint {
                BeadJoint::Edge { edge, .. } => Some(TargetEdge::of_target(*edge)),
                BeadJoint::Faces { .. } => None,
            };
            fit = Fit::closed(size, fit.measure, Bound::AtMost, edge);
            failure.site = Site::default();
            failure.site.edge = edge;
        }
    }
    failure.set_fit(fit);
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

/// The angle (radians, in `(0, pi)`) between the two faces a bead on `edge_id` of `target` lies between (`pair` when given, else the
/// edge's two faces), at the middle of the edge: the angle between the directions from the edge into each face, square to the edge, on
/// the side the bead lies ([`bead_pair`]). An application sizing a bead by its throat reads it here. Only reads `target`.
///
/// # Errors
///
/// Those of the pair: invalid input for faces that are not two different faces of the edge, no pair on an edge with more than two
/// faces, no inside corner between them, or another face standing in their corner.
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

/// Stations an edge is read at for the stretches a bead on it may run
/// ([`bead_stretches`]).
const ANGLE_STATIONS: u32 = 64;

/// Halvings that place a stretch's stop between two stations ([`bead_stretches`]): to
/// `2^-26` of a station's step, under `1e-9` of the interval.
const ANGLE_HALVINGS: u32 = 26;

/// Why a bead stops short, where, and a stretch it runs on (#24180 W20): `solidcore-weld-values`'
/// plain values, so an application's kernel interface names them without naming solidcore.
pub use solidcore_weld_values::{BeadStop, BeadStretch, StopCause};

/// The stretches of `edge_id` of `target` a fillet weld's bead may run on, in order: where the
/// angle between the two faces a bead on it lies between (`pair` when given, else the edge's
/// two faces) is at most `max_angle` (radians) and, with `legs` given, both toes at those legs
/// (square ends) lie on their faces
/// ([`crate::blend::foot_blend::FootBlend::toes_on_faces_at`]). The angle is read at each
/// place as [`pair_angle`] reads it at the middle; a place where the two faces bound no inside
/// corner (an outside or a tangent stretch) is past any limit. Round a tube on a tube the angle
/// changes all the way round the joint, and reaches 180 degrees where two tubes of one diameter
/// touch; and a toe can run off a short tube's face before that (#24180 W20). Each stretch's
/// ends are within; each end between two stations is a [`BeadStop`], [`StopCause::LegOffFace`]
/// where the angle just past it is still within the limit, else [`StopCause::Angle`]. Only
/// reads `target` (the toes are classified on a copy of it).
///
/// shortcut: read at [`ANGLE_STATIONS`]` + 1` evenly spaced stations, ends included, each stop
/// between two placed by [`ANGLE_HALVINGS`] halvings, so an excursion past the limit or off a
/// face (or back) between two stations is missed; enclose the angle and the toes between
/// stations if a joint whose angle or faces turn that fast is ever met.
///
/// # Errors
///
/// Native invalid input for a limit that is not finite, an edge with no curve or of no length,
/// a leg that is not finite and positive; where no station bounds an inside corner, the pair's
/// refusal at the first (faces that are not two of the edge, an outside edge); any other error
/// of the pair's reading ([`bead_pair`]); with `legs`, those of the foot blend
/// ([`crate::blend::foot_blend::FootBlend::of_edge`]), of the copy and of the toes' check;
/// those of the arc lengths.
pub fn bead_stretches(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
    max_angle: f64,
    legs: Option<[f64; 2]>,
) -> Result<Vec<BeadStretch>> {
    let interval = edge::interval(target, edge_id)?;
    // the evaluation copy: a curve borrowed from the edge record measures no length
    let curve = edge::evaluation_curve(target, edge_id)?
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge with no curve"))?;
    // the toes' check: the foot blend, and a copy of the part the toes are classified on
    let mut toes = match legs {
        Some(legs) => Some((
            crate::blend::foot_blend::FootBlend::of_edge(k, target, edge_id, pair)?,
            target.clone_standing_for_self()?,
            legs,
        )),
        None => None,
    };
    stretches_along(
        k,
        &curve,
        &interval,
        max_angle,
        &mut |t| {
            let [a, b] = bead_pair(k, target, edge_id, pair, t)?;
            let (a, b) = (a.into, b.into);
            Ok(det::atan2(a.cross(b).length(), a.dot(b)))
        },
        &mut |t| match toes.as_mut() {
            Some((blend, copy, legs)) => blend.toes_on_faces_at(k, copy, *legs, t),
            None => Ok(true),
        },
    )
}

/// [`bead_stretches`] for any joint of [`beads_among`] (#24180 W20: a fillet weld round a
/// branch tube on a main tube, the two tubes two parts): on an edge of one part
/// ([`BeadJoint::Edge`]) [`bead_stretches`]' own; between two faces of two parts
/// ([`BeadJoint::Faces`]) the angle between the supports read along the joint as
/// [`crate::blend::foot_blend::FootBlend::angle_at`] reads it, and with `legs` the toes
/// classified each on its own part's face
/// ([`crate::blend::foot_blend::FootBlend::toes_on_bodies_at`]). Each stretch is fractions of
/// the joint's length along its foot blend's leader over its interval (the joint's curve, in
/// its own parameter), as [`beads_among`] places a span on it. Every part is only read: the toes
/// are classified on a standing copy of each.
///
/// shortcut: sampled as [`bead_stretches`] is (see there).
///
/// # Errors
///
/// Those of [`bead_stretches`]; native invalid input for a joint naming a part not given;
/// those of the joint's foot blend ([`crate::blend::foot_blend::FootBlend::of_faces`]).
pub fn joint_stretches(
    k: &Kernel,
    parts: &[&mut Brep],
    joint: &BeadJoint,
    max_angle: f64,
    legs: Option<[f64; 2]>,
) -> Result<Vec<BeadStretch>> {
    let [a, b] = match joint {
        BeadJoint::Edge { body, edge, pair } => {
            return bead_stretches(k, part(parts, *body)?, *edge, *pair, max_angle, legs)
        }
        BeadJoint::Faces { bodies, .. } => *bodies,
    };
    let blend = joint.blend(k, parts)?;
    let mut copies = [
        part(parts, a)?.clone_standing_for_self()?,
        part(parts, b)?.clone_standing_for_self()?,
    ];
    let curve = Curve::from(blend.leader().clone());
    stretches_along(
        k,
        &curve,
        blend.interval(),
        max_angle,
        &mut |t| blend.angle_at(k, t),
        &mut |t| match legs {
            Some(legs) => {
                let [first, second] = &mut copies;
                blend.toes_on_bodies_at(k, [first, second], legs, t)
            }
            None => Ok(true),
        },
    )
}

/// The angle (radians) between the faces of `joints` among `parts` at the middle of the
/// longest of their stretches within `max_angle`, the angle alone deciding them
/// ([`joint_stretches`]): where a bead whose legs are read at one angle is built round a tube on
/// a tube, so a throat's legs are read where the bead is and not where none is (#24180 W20).
/// `None` where no joint has a stretch within the angle. The parts are only read.
///
/// # Errors
///
/// Those of [`joint_stretches`], of the joints' foot blends and their lengths, and of the angle
/// at the middle ([`crate::blend::foot_blend::FootBlend::angle_at`]).
pub fn built_middle_angle(
    k: &Kernel,
    parts: &[&mut Brep],
    joints: &[BeadJoint],
    max_angle: f64,
) -> Result<Option<f64>> {
    // the longest stretch: its length, its joint's blend and its middle's share of the joint
    let mut best: Option<(f64, crate::blend::foot_blend::FootBlend, f64)> = None;
    for joint in joints {
        let blend = joint.blend(k, parts)?;
        let length =
            Curve::from(blend.leader().clone()).length(k, blend.interval(), LENGTH_ACCURACY)?;
        for s in joint_stretches(k, parts, joint, max_angle, None)? {
            let long = (s.span[1] - s.span[0]) * length;
            if best.as_ref().is_none_or(|(b, ..)| long > *b) {
                best = Some((long, blend.clone(), 0.5 * (s.span[0] + s.span[1])));
            }
        }
    }
    match best {
        Some((_, blend, share)) => angle_at_share(k, &blend, share).map(Some),
        None => Ok(None),
    }
}

/// The middle, as a share of the joint, of the longest of `stretches` (shares of its length, as
/// a [`BeadStretch`]'s span is): where a throat's legs are read round a tube on a tube.
#[must_use]
pub fn longest_middle(stretches: &[[f64; 2]]) -> Option<f64> {
    stretches
        .iter()
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map(|&[from, to]| 0.5 * (from + to))
}

/// The angle (radians) between the faces of `blend`'s joint at `share` of its length along its
/// leader over its interval (as a span's fractions are), as
/// [`crate::blend::foot_blend::FootBlend::angle_at`] reads it.
///
/// # Errors
///
/// Those of the length and of the angle; a failure where the arc-length search does not
/// converge.
pub fn angle_at_share(
    k: &Kernel,
    blend: &crate::blend::foot_blend::FootBlend,
    share: f64,
) -> Result<f64> {
    let curve = Curve::from(blend.leader().clone());
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let length = curve.length(k, blend.interval(), LENGTH_ACCURACY)?;
    let found = curve.find_parameter_at_arc_length(k, lo, share.clamp(0.0, 1.0) * length)?;
    if !found.converged || found.past_end {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "the arc-length search to a share of a joint's length did not converge or ran past its end",
            },
        ));
    }
    blend.angle_at(k, found.end_param.max(lo).min(hi))
}

/// The stretches of a joint (`curve` over `interval`) a bead may run on, in order: where
/// `angle_at` (radians) is at most `max_angle` and `toes_at` holds ([`bead_stretches`], whose
/// sampling and stops these are). A place whose angle is refused as invalid input (no inside
/// corner there) is past any limit; where every station's is, the first refusal.
///
/// shortcut: sampled stations ([`bead_stretches`]), so an excursion between two is missed;
/// enclose the angle and the toes between stations if a joint that turns that fast is ever met.
///
/// # Errors
///
/// Native invalid input for a limit that is not finite or a joint of no length; where no
/// station's angle is read, the first refusal; any other error of `angle_at` and `toes_at`;
/// those of the arc lengths.
fn stretches_along(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    max_angle: f64,
    angle_at: &mut dyn FnMut(f64) -> Result<f64>,
    toes_at: &mut dyn FnMut(f64) -> Result<bool>,
) -> Result<Vec<BeadStretch>> {
    if !max_angle.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "an angle that is not a number",
        ));
    }
    let (lo, hi) = (interval.min(), interval.max());
    let length = curve.length(k, interval, LENGTH_ACCURACY)?;
    if length.is_nan() || length <= 0.0 {
        return Err(SolidError::invalid_input(OP, "an edge of no length"));
    }
    // the first refusal read, and whether any station bounds an inside corner
    let (mut refused, mut read) = (None, false);
    // the angle at `t` (none past any limit) and whether the bead may run there
    let mut look = |t: f64| -> Result<(Option<f64>, bool)> {
        let angle = match angle_at(t) {
            Ok(angle) => {
                read = true;
                angle
            }
            Err(e) if e.kind() == ErrorKind::InvalidInput => {
                refused.get_or_insert(e);
                return Ok((None, false));
            }
            Err(e) => return Err(e),
        };
        let inside = angle <= max_angle && toes_at(t)?;
        Ok((Some(angle), inside))
    };
    // shortcut: sampled stations (see above), so an excursion between two is missed; enclose
    // the angle and the toes between stations if a joint that turns that fast is ever met
    let mut stations = Vec::new();
    for i in 0..=ANGLE_STATIONS {
        k.check_cancelled(OP)?;
        let t = interval.evaluate(f64::from(i) / f64::from(ANGLE_STATIONS));
        stations.push((t, look(t)?.1));
    }
    // the stop between `out` (where the bead may not run) and `inside`, on the inside
    let mut crossing = |mut out: f64, mut inside: f64| -> Result<(f64, BeadStop)> {
        let (mut angle, mut past) = (look(inside)?.0, look(out)?.0);
        for _ in 0..ANGLE_HALVINGS {
            let mid = 0.5 * (out + inside);
            match look(mid)? {
                (a, true) => (inside, angle) = (mid, a),
                (a, false) => (out, past) = (mid, a),
            }
        }
        let cause = if past.is_some_and(|a| a <= max_angle) {
            StopCause::LegOffFace
        } else {
            StopCause::Angle
        };
        // the inside always has an angle: a place with none is out
        let angle = angle.unwrap_or(f64::NAN);
        Ok((inside, BeadStop { angle, cause }))
    };
    let mut found = Vec::new();
    let mut start: Option<(f64, Option<BeadStop>)> = None;
    let mut before: Option<(f64, bool)> = None;
    for &(t, inside) in &stations {
        match (before, inside) {
            (None, true) => start = Some((t, None)),
            (Some((p, false)), true) => {
                let (s, stop) = crossing(p, t)?;
                start = Some((s, Some(stop)));
            }
            (Some((p, true)), false) => {
                if let Some((s, first)) = start.take() {
                    let (e, stop) = crossing(t, p)?;
                    found.push(([s, e], [first, Some(stop)]));
                }
            }
            _ => {}
        }
        before = Some((t, inside));
    }
    if let Some((s, first)) = start {
        found.push(([s, hi], [first, None]));
    }
    if !read {
        if let Some(e) = refused {
            return Err(e);
        }
    }
    // each parameter as its share of the edge's length, the interval's ends exactly
    let share = |t: f64| -> Result<f64> {
        if t <= lo {
            return Ok(0.0);
        }
        if t >= hi {
            return Ok(1.0);
        }
        let to = curve.length(k, &Extent1d::from_min_max(lo, t), LENGTH_ACCURACY)?;
        Ok((to / length).clamp(0.0, 1.0))
    };
    found
        .into_iter()
        .map(|([s, e], stops)| {
            Ok(BeadStretch {
                span: [share(s)?, share(e)?],
                stops,
            })
        })
        .collect()
}

/// The spans of [`bead_stretches`] with no legs: the stretches of `edge_id` of `target` where
/// the angle between the two faces a bead on it lies between is at most `max_angle` (radians),
/// each `[from, to]` fractions of the edge's length (#24180 W20). Only reads `target`.
///
/// # Errors
///
/// Those of [`bead_stretches`].
pub fn stretches_within_angle(
    k: &Kernel,
    target: &Brep,
    edge_id: EdgeId,
    pair: Option<[FaceId; 2]>,
    max_angle: f64,
) -> Result<Vec<[f64; 2]>> {
    Ok(bead_stretches(k, target, edge_id, pair, max_angle, None)?
        .into_iter()
        .map(|s| s.span)
        .collect())
}

/// The joints between face `f` of `a` and face `g` of `b`, two parts it only reads: each edge of
/// either face that lies on the other face in an inside corner, as the edge's curve over the
/// edge's own interval ([`crate::blend::foot_blend::FootBlend::of_faces`] takes it as a joint). The
/// first face's edges come first, then the second's that are not one of them again (the same
/// ends and middle within the parts' tolerance), so the joints do not depend on which face is
/// named first beyond their order. A rod or a tube standing on a plate meets it along its foot's
/// circle; a web on a base along its foot's line; a web stepped down past a plate's end along its
/// foot on the plate and the plate's edge against it. (not upstream, #15130: a joint between two
/// parts, curved or straight, found from the parts rather than passed in.)
///
/// An edge of one face that overlaps an edge of the other only in part (an end of one on the other
/// off its ends) is refused rather than welded twice over the shared stretch. An edge that lies on
/// the other face over part of its length only (the other part ends before it does) gives a joint
/// over each stretch it lies on the face ([`joints_found_between`], which says which were cut
/// short).
///
/// # Errors
///
/// Those of [`joints_found_between`]'s stretches; those of reading the faces' edges, their intervals and their points; any error trimming an
/// edge's curve to the edge's interval (as the kernel's own trimmed edge curves take it: a curve
/// that does not trim to its edge's interval is a fault of the part, not a missing joint), but for
/// a straight edge told from its ends to lie off a flat face, which is skipped untrimmed; any
/// error of [`FootBlend::of_faces`] but its native invalid input (the statement that the edge is
/// not a joint); native invalid input for joints that overlap only in part; those of the closest
/// points read for that. An edge with no curve and one that is not a joint are skipped.
///
/// [`FootBlend::of_faces`]: crate::blend::foot_blend::FootBlend::of_faces
pub fn joints_between(k: &Kernel, a: &Brep, f: FaceId, b: &Brep, g: FaceId) -> Result<Vec<Curve>> {
    Ok(joints_found_between(k, a, f, b, g)?
        .into_iter()
        .map(|found| found.curve)
        .collect())
}

/// A joint [`joints_found_between`] found: its curve, and where the other face's part ends
/// before the edge it lies along does, how much shorter it is than that edge.
#[derive(Clone, Debug)]
pub struct FoundJoint {
    /// The joint, over its own natural interval.
    pub curve: Curve,
    /// `None` for a joint along a whole edge; else the joint's length and its edge's.
    pub cut_short: Option<CutShort>,
}

/// A joint cut short where a part ends ([`FoundJoint::cut_short`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutShort {
    /// The joint's length: the stretches of the edge on both faces.
    pub length: f64,
    /// The length of the whole edge the joint lies along.
    pub edge_length: f64,
    /// Whether the joint's start and its end are where the other face's part ends (an end that
    /// is the edge's own end is not).
    pub ends: [bool; 2],
    /// Whether the joint's start and its end face another stretch of the same edge on the other
    /// face: a gap in the joint (a hole, slot or notch in that part), not the part's end.
    pub gaps: [bool; 2],
}

/// [`joints_between`], each joint with whether it was cut short. An edge of one face that lies on
/// the other face only over part of its length (a web longer than the plate it stands on: its
/// foot runs past the plate's end) gives a joint over each stretch it lies on the other face
/// (read at 65 stations and between each two crossings of the edge with the face's boundary, so a
/// slot across the joint is found however narrow; each stretch's ends placed between a station on
/// the face and the next off it), each a joint only where [`FootBlend::of_faces`] takes it, and
/// says so ([`FoundJoint::cut_short`]). Such stretches are sought only for an edge that is not a
/// joint over its whole length or between two of those crossings. A closed edge (a foot's circle)
/// is cut the same way, from its seam round to it: the stretches on both sides of the seam are two
/// joints that meet there.
///
/// The joints along whole edges of both faces come first; a cut stretch that lies along
/// one of them (to twice its margin, [`stretches_on`]) is that joint, found once: a web standing on
/// a plate's whole edge and running past both its ends gives the plate's edge, not cut short. So
/// is a whole edge along a longer joint (the side of a slot under the standing part, level with its
/// face).
///
/// # Errors
///
/// Those of [`joints_between`]; those of the crossings ([`crossings_with_boundary`]); those of the
/// stretches' points and classifications, of trimming
/// an edge's curve to a stretch and of the lengths. A straight edge whose ends tell that it lies
/// off a flat face is skipped before any of them.
///
/// [`FootBlend::of_faces`]: crate::blend::foot_blend::FootBlend::of_faces
pub fn joints_found_between(
    k: &Kernel,
    a: &Brep,
    f: FaceId,
    b: &Brep,
    g: FaceId,
) -> Result<Vec<FoundJoint>> {
    crate::profile::profile_scope!(k, "weld::bead::joints_between");
    use crate::blend::foot_blend::FootBlend;
    use crate::nurbs::b_spline_curve_n_lib::TrimMode;
    let tol = a.tolerance().max(b.tolerance()).max(1e-9);
    // whether `curve` is a joint: the blend's invalid input is its statement that it is not
    let joint = |curve: &Curve| match FootBlend::of_faces(k, a, f, b, g, curve) {
        Ok(_) => Ok(true),
        Err(SolidError::InvalidInput { .. }) => Ok(false),
        Err(err) => Err(err),
    };
    // the joints along whole edges of both faces first, then the stretches cut short: a cut
    // stretch along a joint found whole (a web past both ends of a plate's edge) is that joint
    let mut wholes = Vec::new();
    let mut cuts = Vec::new();
    // a straight edge against a flat face that is no joint, whole or in part, told from its two
    // ends without a copy of either part: both off the face's plane on one side, or one off it
    // and the edge climbing by a quarter of its length or more, so that it lies within the
    // face's tolerance `t` of the plane for `2 t / (1 / 4)`, the four margins of `2 t` a stretch
    // has to be longer than ([`stretches_on`])
    let faces_tol = crate::topology::face::p2::tolerance(a, f)?
        .max(crate::topology::face::p2::tolerance(b, g)?);
    let off = tol.max(faces_tol) + crate::blend::foot_blend::WELD_FIT_TOLERANCE;
    let clear = |curve: &Curve, interval: Extent1d, other: &Brep, face: FaceId| -> Result<bool> {
        let Some(surface) = other.face(face)?.surface.as_ref() else {
            return Ok(false);
        };
        let (SurfaceKind::Plane(plane), CurveKind::Line(_)) = (surface.kind(), curve.kind()) else {
            return Ok(false);
        };
        let start = curve.evaluate_point(k, interval.min())?;
        let end = curve.evaluate_point(k, interval.max())?;
        let (at, normal, _) = plane.is_planar();
        let (from, to) = ((start - at).dot(normal), (end - at).dot(normal));
        let one_side = from * to > 0.0 && from.abs().min(to.abs()) > off;
        let climbs =
            from.abs().max(to.abs()) > off && (from - to).abs() >= 0.25 * start.distance(end);
        Ok(one_side || climbs)
    };
    for (on, face, (other, other_face)) in [(a, f, (b, g)), (b, g, (a, f))] {
        for e in crate::topology::face::p4::edges(on, face, None, false, None)? {
            k.check_cancelled(OP)?;
            let Some(mut curve) = on.edge(e)?.curve.clone() else {
                continue;
            };
            let mut interval = edge::interval(on, e)?;
            if clear(&curve, interval, other, other_face)? {
                continue;
            }
            if curve.natural_interval() != interval {
                curve.trim(k, &mut interval, TrimMode::Silent)?;
            }
            let start = curve.evaluate_point(k, interval.min())?;
            let end = curve.evaluate_point(k, interval.max())?;
            let closed = start.distance(end) <= tol;
            let crossed = crossings_with_boundary(k, other, other_face, &curve, interval, tol)?;
            // a joint over the whole edge is read at a few stations: between two crossings with
            // the face's boundary it can still be off the face (a slot between two stations), or
            // run along the side of an opening, on the face's boundary with no face beside it
            let whole_joint = joint(&curve)?;
            let mut slot = false;
            let mut gone = Vec::new();
            for (from, to) in crossed.iter().zip(crossed.iter().skip(1)) {
                let mut between = Extent1d::from_min_max(*from, *to);
                let mut piece = curve.clone();
                piece.trim(k, &mut between, TrimMode::Silent)?;
                if !joint(&piece)? {
                    slot = true;
                    // (a piece shorter than a joint can be is a corner that touches the line)
                    let from_at = curve.evaluate_point(k, *from)?;
                    if from_at.distance(curve.evaluate_point(k, *to)?) > 4.0 * off {
                        gone.push([*from, *to]);
                    }
                }
            }
            if whole_joint && !slot {
                wholes.push((curve, interval, None, 0.0));
                continue;
            }
            if closed && !slot {
                continue;
            }
            let (stretches, margin) =
                stretches_on(k, other, other_face, &curve, interval, &crossed, &gone)?;
            // a slot that only touches the line, beside it, leaves the whole edge on the face
            if whole_joint && stretches.iter().any(|(stretch, _)| *stretch == interval) {
                wholes.push((curve, interval, None, 0.0));
                continue;
            }
            // a stretch's end may lie up to a margin inside the joint it repeats, and that
            // joint's own end up to a margin inside its edge
            let slack = tol + 2.0 * margin;
            let whole = || curve.length(k, &interval, LENGTH_ACCURACY);
            let mut pieces = Vec::new();
            for (mut stretch, ends) in stretches {
                if stretch == interval {
                    continue;
                }
                let mut piece = curve.clone();
                piece.trim(k, &mut stretch, TrimMode::Silent)?;
                pieces.push((piece, stretch, ends));
            }
            for ((piece, stretch, ends), gaps) in
                kept_with_gaps(pieces, |(piece, ..)| joint(piece))?
            {
                let cut = CutShort {
                    length: piece.length(k, &stretch, LENGTH_ACCURACY)?,
                    edge_length: whole()?,
                    ends,
                    gaps,
                };
                cuts.push((piece, stretch, Some(cut), slack));
            }
        }
    }
    // a whole edge that lies along a longer joint is that joint: the side of a slot under the
    // standing part, level with its face, where the bead's own side has all its metal
    let mut lines = Vec::new();
    for (curve, over, ..) in &wholes {
        let mut at = [curve.evaluate_point(k, over.min())?; 3];
        at[1] = curve.evaluate_point(k, over.evaluate(0.5))?;
        at[2] = curve.evaluate_point(k, over.max())?;
        lines.push((curve.clone(), at, curve.length(k, over, LENGTH_ACCURACY)?));
    }
    let mut within = Vec::new();
    for (_, at, length) in &lines {
        let mut inside = false;
        for (longer, _, _) in lines.iter().filter(|(_, _, other)| *other > *length + tol) {
            let mut on = true;
            for &point in at {
                on &= crate::query::api_queries::curve_closest_point(k, longer, point)?
                    .closest
                    .distance
                    <= tol;
            }
            inside |= on;
        }
        within.push(inside);
    }
    let mut within = within.into_iter();
    wholes.retain(|_| !within.next().unwrap_or(false));
    let mut found: Vec<(FoundJoint, [Point3; 3])> = Vec::new();
    for (curve, interval, cut_short, slack) in wholes.into_iter().chain(cuts) {
        let ends = [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.evaluate(0.5))?,
            curve.evaluate_point(k, interval.max())?,
        ];
        let [p, m, q] = ends;
        let again = found.iter().any(|(_, [p2, m2, q2])| {
            m.distance(*m2) <= tol
                && ((p.distance(*p2) <= tol && q.distance(*q2) <= tol)
                    || (p.distance(*q2) <= tol && q.distance(*p2) <= tol))
        });
        if again {
            continue;
        }
        if cut_short.is_some() {
            let mut along = false;
            for (seen, _) in &found {
                let mut on_seen = true;
                for point in ends {
                    let off =
                        crate::query::api_queries::curve_closest_point(k, &seen.curve, point)?
                            .closest
                            .distance;
                    on_seen &= off <= slack;
                }
                along |= on_seen;
            }
            if along {
                continue;
            }
        }
        for (seen, at) in &found {
            if overlap_in_part(k, (&curve, ends), (&seen.curve, *at), tol)? {
                return Err(SolidError::invalid_input(
                    OP,
                    "joints of the two faces that overlap only in part",
                ));
            }
        }
        found.push((FoundJoint { curve, cut_short }, ends));
    }
    Ok(found.into_iter().map(|(joint, _)| joint).collect())
}

/// Stations an edge is read at for the stretches where it lies on another face
/// ([`stretches_on`]).
const STRETCH_STATIONS: u32 = 64;

/// Halvings that place a stretch's end between a station on the face and one off it
/// ([`stretches_on`]): the end to `2^-48` of a station's step.
const STRETCH_HALVINGS: u32 = 48;

/// A stretch of an edge on another face ([`stretches_on`]): its parameter interval, and whether
/// its start and its end are where that face ends.
type Stretch = (Extent1d, [bool; 2]);

/// Where `curve` over `interval` meets the boundary of face `face` of `body` (its outer loop and
/// its holes) within `tol`: the parameters, in order, from the interval's start to its end, both
/// included; a place met twice (at a corner of the boundary) once. Between two neighbours the curve
/// is all on the face or all off it. Empty where it meets the boundary nowhere but at its own ends.
///
/// # Errors
///
/// Those of the face's edges, their intervals, the boxes, the intersections and the points.
fn crossings_with_boundary(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    curve: &Curve,
    interval: Extent1d,
    tol: f64,
) -> Result<Vec<f64>> {
    let mut at = Vec::new();
    for t in [interval.min(), interval.max()] {
        at.push((t, curve.evaluate_point(k, t)?));
    }
    let hull = curve.certified_bounding_box(k, &interval)?;
    for e in crate::topology::face::p4::edges(body, face, None, false, None)? {
        k.check_cancelled(OP)?;
        let Some(bound) = body.edge(e)?.curve.as_ref() else {
            continue;
        };
        let over = edge::interval(body, e)?;
        if let (Some(a), Some(b)) = (&hull, bound.certified_bounding_box(k, &over)?) {
            if a.are_disjoint(&b, tol) {
                continue;
            }
        }
        let met = crate::intersect::api_intersectors::curve_contacts(
            k, curve, &interval, bound, &over, tol,
        )?;
        for &(t, _) in met.points.iter().chain(met.stretches.iter().flatten()) {
            let p = curve.evaluate_point(k, t)?;
            if at.iter().all(|&(_, q)| p.distance(q) > tol) {
                at.push((t, p));
            }
        }
    }
    if at.len() == 2 {
        return Ok(Vec::new());
    }
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(at.into_iter().map(|(t, _)| t).collect())
}

/// The stretches of `curve` over `interval` (an edge's) that lie on face `face` of `body`, in
/// order, as parameter intervals of the curve, each with whether its start and its end are where
/// the face ends (not the interval's): the runs of [`STRETCH_STATIONS`]` + 1` evenly spaced
/// stations, and one half way between each two neighbours of `crossed` ([`crossings_with_boundary`]),
/// that lie in none of the intervals `gone` (no joint there, though on the face's boundary) and
/// whose points lie on the face's surface (to the face's tolerance) and on the face
/// ([`face_holds`], its boundary included), a run of one station among them (a part that ends
/// within a station's step of the edge's end), each end placed between its run's last station and
/// the next one off the face by [`STRETCH_HALVINGS`] halvings, then pulled back towards the run by
/// the margin (twice the face's tolerance, the zone tolerance where that is larger), so it lies on
/// the face's surface and not on its boundary's tolerance past a surface that ends there (at the
/// interval's end where the run reaches it). A stretch no longer than four margins (an edge that
/// only touches the face, or crosses it) is none. Also gives the margin. `body` is only read
/// (classified on a standing copy).
///
/// # Errors
///
/// Native invalid input for a face with no surface; those of the copy, the points, their drops
/// and their classifications.
fn stretches_on(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    curve: &Curve,
    interval: Extent1d,
    crossed: &[f64],
    gone: &[[f64; 2]],
) -> Result<(Vec<Stretch>, f64)> {
    let mut copy = body.clone_standing_for_self()?;
    let surface = copy
        .face(face)?
        .surface
        .clone()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face with no surface"))?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let tol = copy.face(face)?.tolerance.max(copy.tolerance());
    let mut on = |t: f64| -> Result<bool> {
        if gone.iter().any(|&[from, to]| from < t && t < to) {
            return Ok(false);
        }
        let p = curve.evaluate_point(k, t)?;
        let Some(uv) = dropped(k, &surface, &domain, p, None)? else {
            return Ok(false);
        };
        if surface.evaluate_point(k, uv)?.distance(p) > tol {
            return Ok(false);
        }
        face_holds(k, &mut copy, face, uv)
    };
    // each station's parameter, and whether its point lies on the face
    let mut at: Vec<f64> = (0..=STRETCH_STATIONS)
        .map(|i| interval.evaluate(f64::from(i) / f64::from(STRETCH_STATIONS)))
        .collect();
    let between = crossed.iter().zip(crossed.iter().skip(1));
    at.extend(between.map(|(from, to)| 0.5 * (from + to)));
    at.sort_by(f64::total_cmp);
    let mut stations = Vec::new();
    for t in at {
        k.check_cancelled(OP)?;
        stations.push((t, on(t)?));
    }
    // the end between `off` (a parameter off the face) and `inside` (one on it), on the face
    let mut end = |mut off: f64, mut inside: f64| -> Result<f64> {
        for _ in 0..STRETCH_HALVINGS {
            let mid = 0.5 * (off + inside);
            if on(mid)? {
                inside = mid;
            } else {
                off = mid;
            }
        }
        Ok(inside)
    };
    // a point within the face's tolerance past its boundary counts as on it, and a face's surface
    // may end at the face (a plane's domain): an end found by the halvings is pulled back by twice
    // that tolerance towards its run, so the joint's end and its feet lie on the face's surface
    let margin = 2.0
        * tol.max(crate::geom::tol::zone_tol3d(
            k,
            crate::geom::tol::USE_DEFAULT,
        ));
    let inward = |at: f64, toward: f64| -> Result<f64> {
        let gap = curve
            .evaluate_point(k, at)?
            .distance(curve.evaluate_point(k, toward)?);
        Ok(if gap > 2.0 * margin {
            at + (toward - at) * (margin / gap)
        } else {
            at
        })
    };
    let mut stretches = Vec::new();
    // the runs of stations on the face: (the station before, the first, the last)
    let mut run: Option<(Option<f64>, f64, f64)> = None;
    let mut before = None;
    for &(t, inside) in stations.iter().chain([&(f64::NAN, false)]) {
        match (inside, run) {
            (true, None) => run = Some((before, t, t)),
            (true, Some((b, first, _))) => run = Some((b, first, t)),
            (false, Some((b, first, last))) => {
                run = None;
                let lo = match b {
                    Some(off) => inward(end(off, first)?, last)?,
                    None => interval.min(),
                };
                let hi = if t.is_nan() {
                    interval.max()
                } else {
                    inward(end(t, last)?, first)?
                };
                let long = curve
                    .evaluate_point(k, lo)?
                    .distance(curve.evaluate_point(k, hi)?)
                    > 4.0 * margin;
                if hi > lo && long {
                    stretches.push((Extent1d::from_min_max(lo, hi), [b.is_some(), !t.is_nan()]));
                }
            }
            (false, None) => {}
        }
        before = Some(t);
    }
    Ok((stretches, margin))
}

/// Whether two joints, each its curve over its natural interval with its start, middle and end,
/// share a stretch without being the same joint: an end of either lies on the other (within
/// `tol`) away from both of the other's ends. Joints that only touch at an end, or lie apart,
/// do not. Symmetric in the two joints.
///
/// # Errors
///
/// Those of the closest points.
fn overlap_in_part(
    k: &Kernel,
    (c, [p, _, q]): (&Curve, [Point3; 3]),
    (d, [p2, _, q2]): (&Curve, [Point3; 3]),
    tol: f64,
) -> Result<bool> {
    for (end, on, [s, e]) in [
        (p, d, [p2, q2]),
        (q, d, [p2, q2]),
        (p2, c, [p, q]),
        (q2, c, [p, q]),
    ] {
        if end.distance(s) > tol
            && end.distance(e) > tol
            && crate::query::api_queries::curve_closest_point(k, on, end)?
                .closest
                .distance
                <= tol
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The inside corners at `edge_id` of `target` a bead can lie in: every two different faces of the edge that bound an inside corner
/// with no other face of the edge standing in it ([`bead_pair`] at the middle of the edge), each pair in the order of the faces in
/// `target`'s face list, the corners in the order of their first face, then their second. An edge between two faces gives one corner
/// (none on an outside or tangent edge); a T of sheets (three faces at one edge) gives two, one each side of its stem. Only reads
/// `target`.
///
/// Every edge use of the edge on a face is read first ([`read_edge_use`]) and a read that fails is this call's error: after that a
/// pair's invalid input is [`bead_pair`]'s statement that the pair bounds no corner (an outside or a tangent edge, another face in the
/// corner, a face with no use on the void's side), and only that is "no corner here".
///
/// # Errors
///
/// Those of the edge uses and of the faces' reads ([`read_edge_use`]: an edge with no curve, a face with no surface, a point that does
/// not drop onto its face, a zero tangent or normal), and any error of a pair that is not invalid input.
pub fn inside_corners(k: &Kernel, target: &Brep, edge_id: EdgeId) -> Result<Vec<[FaceId; 2]>> {
    let middle = edge::interval(target, edge_id)?.evaluate(0.5);
    for eu in edge::edgeuses(target, edge_id, None, None)? {
        if crate::topology::edgeuse::p1::face(target, eu)?.is_some() {
            read_edge_use(k, target, eu, middle)?;
        }
    }
    let order = target.face_list();
    let mut sorted = edge_faces(target, edge_id)?;
    sorted.sort_by_key(|f| order.iter().position(|g| g == f));
    let mut corners = Vec::new();
    for (i, &f) in sorted.iter().enumerate() {
        for &g in sorted.iter().skip(i + 1) {
            match bead_pair(k, target, edge_id, Some([f, g]), middle) {
                Ok(_) => corners.push([f, g]),
                Err(e) if e.kind() == ErrorKind::InvalidInput => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(corners)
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

/// A bead's end at a corner: its foot blend, the leader's parameter there, the station there,
/// and the leader's unit direction away from the vertex.
struct CornerEnd {
    blend: crate::blend::foot_blend::FootBlend,
    bodies: [usize; 2],
    t: f64,
    station: crate::blend::foot_blend::FootStation,
    away: Vec3,
}

impl CornerEnd {
    /// The end of the bead of legs `legs` along `joint`: at the joint's start, or its end.
    ///
    /// # Errors
    ///
    /// Those of the joint's foot blend and of its station there.
    fn at(
        k: &Kernel,
        parts: &[&mut Brep],
        joint: &BeadJoint,
        legs: [f64; 2],
        at_start: bool,
    ) -> Result<Self> {
        let blend = joint.blend(k, parts)?;
        let t = if at_start {
            blend.interval().min()
        } else {
            blend.interval().max()
        };
        let station = blend.station(k, t, legs, None)?;
        let away = if at_start {
            station.tangent
        } else {
            -station.tangent
        };
        Ok(Self {
            blend,
            bodies: joint.bodies(),
            t,
            station,
            away,
        })
    }

    /// Its supports' faces, each with the part it is on.
    fn faces(&self) -> Vec<(usize, FaceId)> {
        self.blend
            .sides()
            .iter()
            .zip(self.bodies)
            .filter_map(|(s, b)| s.face.map(|f| (b, f)))
            .collect()
    }

    /// Which support of this bead is on `face` (a part and its face).
    fn side_on(&self, face: (usize, FaceId)) -> Option<usize> {
        self.blend
            .sides()
            .iter()
            .zip(self.bodies)
            .position(|(s, b)| b == face.0 && s.face == Some(face.1))
    }

    /// The unit direction from the root to the foot on support `i`.
    fn toward(&self, i: usize) -> Result<Vec3> {
        let foot = self
            .station
            .feet
            .get(i)
            .copied()
            .ok_or_else(|| defect("a corner end's station had no foot on one of its two supports, though every station is built with both"))?;
        (foot - self.station.root).unitize()
    }

    /// Whether support `i` is a plane.
    fn planar(&self, i: usize) -> bool {
        self.blend
            .sides()
            .get(i)
            .is_some_and(|s| matches!(s.surface.kind(), SurfaceKind::Plane(_)))
    }

    /// Whether support `i` is flat within `tolerance`, whatever its surface's kind (a wall
    /// swept along a line out of square is a plane built as a spline).
    ///
    /// # Errors
    ///
    /// Those of the surface's planarity test.
    fn flat(&self, k: &Kernel, i: usize, tolerance: f64) -> Result<bool> {
        match self.blend.sides().get(i) {
            Some(s) => Ok(s.surface.is_planar(k, tolerance)?.is_planar),
            None => Ok(false),
        }
    }
}

/// Whether bead `b` at a corner lies against the back of bead `a`'s wall (support `wa`, a
/// plane; `ja` its floor): one of `b`'s feet runs along `a` away from the vertex, so along
/// `a`'s wall, and `b` leaves the vertex on the wall's far side from `a`'s floor, no foot in
/// front of it. The wall parts the two: a sheet welded on both sides, a bead on each side
/// (T26). Read at the vertex, to the angle zero.
///
/// # Errors
///
/// Those of the feet's directions, and the defect of a wall's foot along its bead.
fn against_back_of(a: &CornerEnd, ja: usize, wa: usize, b: &CornerEnd) -> Result<bool> {
    if !a.planar(wa) {
        return Ok(false);
    }
    let (floor, wall) = (a.toward(ja)?, a.toward(wa)?);
    // the wall's normal, toward `a`'s floor (its front)
    let mut n = a.away.cross(wall).unitize()?;
    if n.dot(floor) < 0.0 {
        n = -n;
    }
    let feet = [b.toward(0)?, b.toward(1)?];
    let along = feet
        .iter()
        .any(|f| f.cross(a.away).length() <= EFF_ZERO_RAD && f.dot(a.away) > 0.0);
    Ok(along && b.away.dot(n) < -EFF_ZERO_RAD && feet.iter().all(|f| f.dot(n) <= EFF_ZERO_RAD))
}

/// A failure of the bead corners that is the kernel's fault: `why` names the step and why
/// (the docs' failure-codes §6).
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// A cut at an inside corner below 90 degrees: the block behind a neighbour's wall that is
/// taken from a bead ([`wall_block`]), the square of side `4 reach` in the wall's plane
/// through `o` (unit normal `n` into the wall), centred on `o` along `x` and `y`, swept
/// `reach` along `n`. Its toes inside the block are excused from the toe check
/// ([`WallCut::holds`]): just what the cut removes, no more. Behind a wall that is the outside
/// of a cylinder (a tube or a rod, T29) the cut is that cylinder itself, `rod`, over `reach`
/// either way along its axis from `o` (the corner): the wall's own surface, exact.
#[derive(Debug, Clone, Copy)]
struct WallCut {
    o: Point3,
    n: Vec3,
    x: Vec3,
    y: Vec3,
    reach: f64,
    rod: Option<Rod>,
    /// Kept to the side of `o` along `x` (none: centred on `o`).
    ahead: bool,
}

/// A cylinder: a point of its axis, its unit axis, the unit direction from the axis to its
/// surface's seam (its frame's x, square to the axis) and its radius.
#[derive(Debug, Clone, Copy)]
struct Rod {
    origin: Point3,
    axis: Vec3,
    x: Vec3,
    radius: f64,
}

impl Rod {
    /// The cylinder `surface` is (a cone of no semi-angle), unbounded along its axis; `None`
    /// for any other surface or an axis or radius that is not finite and nonzero.
    fn of(surface: &Surface) -> Option<Self> {
        let SurfaceKind::Cone(cone) = surface.kind() else {
            return None;
        };
        if !cone.is_cylinder() {
            return None;
        }
        let place = cone.rev().position();
        let axis = place.z_axis().unitize().ok()?;
        // the frame's x, kept square to the axis (unchanged where it already is)
        let x = place.x_axis();
        let x = (x - axis * x.dot(axis)).unitize().ok()?;
        let radius = cone.radius(0.0);
        (radius.is_finite() && radius > 0.0).then(|| Self {
            origin: place.origin(),
            axis,
            x,
            radius,
        })
    }

    /// `p` less its part along the axis from the axis's point: its offset from the axis.
    fn off_axis(&self, p: Point3) -> Vec3 {
        let d = p - self.origin;
        d - self.axis * d.dot(self.axis)
    }
}

impl WallCut {
    /// The block behind the plane through `o` with unit normal `n`, of size `reach`.
    ///
    /// # Errors
    ///
    /// Those of the frame.
    fn new(o: Point3, n: Vec3, reach: f64) -> Result<Self> {
        let [x, y] = square_to(n)?;
        Ok(Self {
            o,
            n,
            x,
            y,
            reach,
            rod: None,
            ahead: false,
        })
    }

    /// The block kept ahead of `o` along `along` (a unit vector in the wall's plane): from
    /// `o` out along it, not back.
    ///
    /// # Errors
    ///
    /// A defect for `along` not in the plane.
    fn ahead(self, along: Vec3) -> Result<Self> {
        if along.dot(self.n).abs() > 1e-9 {
            return Err(defect(
                "a wall block was kept ahead along a direction off the wall's plane",
            ));
        }
        Ok(Self {
            x: along,
            y: self.n.cross(along),
            ahead: true,
            ..self
        })
    }

    /// The cylinder `rod` over `reach` either way along its axis from `o`.
    ///
    /// # Errors
    ///
    /// Those of the frame.
    fn inside(o: Point3, rod: Rod, reach: f64) -> Result<Self> {
        // on the rod's own frame: the block's cylinder is the wall's surface with its seam and
        // its parametrization, so the points they share come out as the same numbers
        let (x, y) = (rod.x, rod.axis.cross(rod.x).unitize()?);
        Ok(Self {
            o,
            n: rod.axis,
            x,
            y,
            reach,
            rod: Some(rod),
            ahead: false,
        })
    }

    /// Whether `p` lies in the block, to `slack`; in the cylinder, a toe also within
    /// `2 reach` of the corner (no more than the plane's block excuses).
    fn holds(&self, p: Point3, slack: f64) -> bool {
        let d = p - self.o;
        if let Some(rod) = self.rod {
            return rod.off_axis(p).length() <= rod.radius + slack
                && d.dot(rod.axis).abs() <= self.reach + slack
                && d.length() <= 2.0 * self.reach + slack;
        }
        let (depth, side) = (d.dot(self.n), 2.0 * self.reach + slack);
        depth > -slack
            && depth <= self.reach + slack
            && d.dot(self.x).abs() <= side
            && (!self.ahead || d.dot(self.x) >= -slack)
            && d.dot(self.y).abs() <= side
    }

    /// How far `p` lies out of the cut, at least: in front of the wall's plane (along `-n`),
    /// or outside the wall's cylinder (its distance from the axis less the radius); zero or
    /// less for a point the cut may take. The block lies within that half-space or cylinder,
    /// so a point this far out of them is at least this far from the block.
    fn clear_of(&self, p: Point3) -> f64 {
        match self.rod {
            Some(rod) => rod.off_axis(p).length() - rod.radius,
            None => (self.o - p).dot(self.n),
        }
    }
}

/// Whether a bead keeps material out of a cut at an inside corner below 90 degrees: one of
/// `points`, points of the bead itself, lies out of the cut ([`WallCut::clear_of`]) by a size
/// the parts build, [`is_radius_supported`] at `resolution` (eight times the tolerance, the
/// least leg a bead takes). The bead's root leaves the corner in front of the other's wall, so
/// a sliver along it always remains; one no wider than that is no material the kernel builds
/// (a bead of such a leg is refused as below the resolution), and counts as nothing.
fn keeps_material(cut: &WallCut, points: &[Point3], resolution: f64) -> bool {
    points
        .iter()
        .any(|&p| is_radius_supported(cut.clear_of(p), resolution))
}

/// Whether the bead of joint `out.0` keeps material out of `cut` at its end `out` (its start
/// for `out.1`), where a run of cut beads stops with no bead to run on into ([`corner_beads`]):
/// read only at a free end (no other joint's end meets it there: what joins on past a corner is
/// another bead, and stays refused), from the end's station, its root and its two feet, against
/// the parts' resolution or the kernel's zone tolerance, the larger (the bead is swept at the
/// zone tolerance) ([`keeps_material`]).
///
/// # Errors
///
/// Native invalid input for a size that is not two legs; the defect of a joint index with no
/// joint or no size; those of the joint's foot blend and station.
fn keeps_material_at(
    k: &Kernel,
    parts: &[&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    corners: &[Corner],
    out: EndOf,
    cut: &WallCut,
) -> Result<bool> {
    let met = corners
        .iter()
        .any(|c| c.ends.contains(&out) && c.ends.iter().any(|e| e.0 != out.0));
    if met {
        return Ok(false);
    }
    let (Some(joint), Some(size)) = (joints.get(out.0), sizes.get(out.0)) else {
        return Err(defect("a run of cut beads named a joint with no joint or no size, though its indices come from the joints given"));
    };
    let ChamferSize::Distances(legs) = *size else {
        return Err(SolidError::invalid_input(
            OP,
            "a weld bead's size is its two legs",
        ));
    };
    let blend = joint.blend(k, parts)?;
    let t = if out.1 {
        blend.interval().min()
    } else {
        blend.interval().max()
    };
    let station = blend.station(k, t, legs, None)?;
    let resolution = joint.resolution(parts)?.max(k.context.this_zone_tol_3d());
    let [one, two] = station.feet;
    Ok(keeps_material(cut, &[station.root, one, two], resolution))
}

/// A bead's end profile at a corner: the root, and the section's control points from the
/// floor's foot to the wall's with their weights (none: a chord). The rungs are the lines from
/// the root to the first and the last point.
struct Profile {
    root: Point3,
    points: Vec<Point3>,
    weights: Vec<f64>,
}

impl Profile {
    /// The profile turned by `angle` (radians, positive about `axis`, a unit vector) about the
    /// line through `at` along `axis`: the end of the solid that sweeps it.
    fn turned(&self, at: Point3, axis: Vec3, angle: f64) -> Self {
        let (sin, cos) = det::sin_cos(angle);
        let turn = |p: Point3| {
            let v = p - at;
            at + v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos))
        };
        Self {
            root: turn(self.root),
            points: self.points.iter().map(|&p| turn(p)).collect(),
            weights: self.weights.clone(),
        }
    }

    /// Point `i`'s weight: 1 for a chord (no weights) and for a weight not stored.
    fn weight(&self, i: usize) -> f64 {
        self.weights
            .get(i)
            .copied()
            .filter(|w| *w > 0.0)
            .unwrap_or(1.0)
    }
}

/// A bound on the distance between the profiles `a` and `b` (`a` turned onto `b`), over the
/// whole of each: the roots apart, the rungs (lines from the root to the end points, apart by
/// no more than their ends), and the sections. Two rational curves on the same basis,
/// `P = sum l_i C_i` with `l_i` each one's basis times its weights over their sum, differ by
/// at most `max |C_i - C'_i| + sum |l_i - l'_i| max |C'_i - O|` for any point `O` (the `l`
/// each sum to 1), and `sum |l_i - l'_i| <= (M - m) / m` where the ratios of the weights,
/// `w'_i / w_i`, lie in `[m, M]`; `O` is `b`'s root. Rounding is added (`1e-12` of the
/// profile's size). `None` where the two are not on the same basis (another number of
/// points).
fn turned_gap(a: &Profile, b: &Profile) -> Option<f64> {
    if a.points.len() != b.points.len() || a.points.is_empty() {
        return None;
    }
    let (mut low, mut high) = (f64::INFINITY, 0.0_f64);
    let (mut apart, mut reach) = (0.0_f64, 0.0_f64);
    for (i, (&p, &q)) in a.points.iter().zip(&b.points).enumerate() {
        let ratio = b.weight(i) / a.weight(i);
        low = low.min(ratio);
        high = high.max(ratio);
        apart = apart.max(p.distance(q));
        reach = reach.max(q.distance(b.root));
    }
    let section = apart + (high - low) / low * reach;
    let rounding = 1e-12 * (1.0 + b.root.max_dimension() + reach);
    Some(a.root.distance(b.root).max(section) + rounding)
}

/// The cuts at the start and the end of one joint's bead, and how far it is carried on for each.
type WallCuts = [Option<(WallCut, f64)>; 2];

/// Per joint, for its start and its end, the cut that ends its bead along the side of the part it
/// crosses there ([`side_cut`]) and how far the bead is carried on past the joint for it. None for
/// an end no span of `spans` reaches, one with a shape of its own (`ends`), and one joined at a corner
/// (`square`).
///
/// # Errors
///
/// Those of [`side_cut`].
#[allow(clippy::too_many_arguments)]
fn side_cuts(
    k: &Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: BeadFace,
    spans: &[Vec<BeadSpan>],
    ends: [BeadEnd; 2],
    square: &[[bool; 2]],
) -> Result<Vec<WallCuts>> {
    let mut found = Vec::with_capacity(joints.len());
    for (i, (joint, size)) in joints.iter().zip(sizes).enumerate() {
        let along = spans_of(spans, i);
        let reached = [
            along.first().filter(|s| s.from <= 0.0),
            along.last().filter(|s| s.to >= 1.0),
        ];
        let corner = square.get(i).copied().unwrap_or_default();
        let mut cuts = [None; 2];
        let each = cuts.iter_mut().zip(reached).zip(ends).zip(corner);
        for (at, (((slot, span), end), joined)) in each.enumerate() {
            if let (Some(span), BeadEnd::Square, false, ChamferSize::Distances(legs)) =
                (span, end, joined, *size)
            {
                *slot = side_cut(k, parts, joint, legs, face, at == 0, span.share())?;
            }
        }
        found.push(cuts);
    }
    Ok(found)
}

/// Where the bead along `joint` between two parts ends at a flat side of one of them that the other
/// crosses at an angle: the block past that side's plane, to be cut from the bead, and how far the
/// bead is carried on past the joint first, so that it reaches the plane all across. Cut square to
/// the joint, a bead there hangs over the side on the one hand and stops short of it on the other.
///
/// The side: a flat face of a part meeting the joint's face in an edge that runs through the
/// joint's end (not from it: a part's own end, whose shape the bead does not follow). Carried on
/// only where the other part runs on past the end too. `None` for no such side, one the square end
/// already lies on within the fit tolerance, a joint not straight between two planes, and a cut or
/// a carry as long as the bead (`share` of the joint): built square there, as before.
///
/// # Errors
///
/// Those of the topology, the blend and the classification.
fn side_cut(
    k: &Kernel,
    parts: &mut [&mut Brep],
    joint: &BeadJoint,
    legs: [f64; 2],
    face: BeadFace,
    at_start: bool,
    share: f64,
) -> Result<Option<(WallCut, f64)>> {
    use crate::blend::foot_blend::{normal_at, WELD_FIT_TOLERANCE};
    let BeadJoint::Faces { bodies, faces, .. } = joint else {
        return Ok(None);
    };
    let tol = WELD_FIT_TOLERANCE;
    let (curve, interval) = joint.curve(parts)?;
    let t = if at_start {
        interval.min()
    } else {
        interval.max()
    };
    let end = curve.evaluate_point(k, t)?;
    let along = curve.evaluate_point(k, interval.evaluate(0.5))? - end;
    // the side: the support it bounds, a point of it and its plane's unit normal
    let mut side: Option<(usize, Point3, Vec3)> = None;
    for (i, (&b, &f)) in bodies.iter().zip(faces).enumerate() {
        let body = part(parts, b)?;
        for l in crate::topology::face::p2::loops(body, f, false, None)? {
            for eu in crate::topology::loopuse::loop_edgeuses(body, l)? {
                let Some(e) = crate::topology::edgeuse::p1::edge(body, eu)? else {
                    continue;
                };
                let Some(line) = edge::curve(body, e)? else {
                    continue;
                };
                let range = edge::interval(body, e)?;
                let from = line.evaluate_point(k, range.min())?;
                let run = line.evaluate_point(k, range.max())? - from;
                let long = run.length();
                if long <= 2.0 * tol {
                    continue;
                }
                let s = (end - from).dot(run) / long;
                let on = from + run * (s / long);
                if on.distance(end) > tol || s <= tol || long - s <= tol {
                    continue;
                }
                // (the edge the joint itself runs along, a foot's, is no side)
                if run.cross(along).length() <= EFF_ZERO_RAD * long * along.length() {
                    continue;
                }
                let others = edge::faces(body, e, None)?;
                let mut others = others.iter().filter(|&&g| g != f);
                let (Some(&other), None) = (others.next(), others.next()) else {
                    continue;
                };
                let Some(surface) = body.face(other)?.surface.clone() else {
                    continue;
                };
                if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
                    continue;
                }
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                let Some(uv) = dropped(k, &surface, &domain, on, None)? else {
                    continue;
                };
                let at = surface.evaluate_point(k, uv)?;
                if let (true, Some(n)) = (at.distance(on) <= tol, normal_at(k, &surface, uv)?) {
                    side = side.or(Some((i, at, n.unitize()?)));
                }
            }
        }
    }
    let Some((i, at, n)) = side else {
        return Ok(None);
    };
    let blend = joint.blend(k, parts)?;
    if blend.closed || !blend.straight_between_planes()? {
        return Ok(None);
    }
    // (its toe may lie past the side already, off the plane's own domain)
    let blend = blend.on_whole_planes(legs)?;
    let station = blend.station(k, t, legs, None)?;
    let out = if at_start {
        station.tangent * -1.0
    } else {
        station.tangent
    };
    // out of the part, as the joint leaves it there
    let n = if n.dot(out) < 0.0 { n * -1.0 } else { n };
    let slope = n.dot(out);
    if slope <= EFF_ZERO_RAD {
        return Ok(None);
    }
    // how far the end section stands past the plane, and short of it, along the plane's normal
    let past = station.feet.map(|p| n.dot(p - station.root));
    let (over, short) = (past[0].max(past[1]), -past[0].min(past[1]));
    let run = |by: f64| {
        // (less stays as it was: the toes' proof does not see the side then)
        if by <= 2.0 * tol {
            0.0
        } else {
            (by + rise(face)) / slope
        }
    };
    let lead = legs[0].max(legs[1]) + rise(face);
    let mut carry = run(short);
    if carry > 0.0 {
        // (the other part, a step out past the end and up from the root)
        let w = 1 - i;
        let (Some(&foot), Some(&b), Some(&f)) = (station.feet.get(w), bodies.get(w), faces.get(w))
        else {
            return Ok(None);
        };
        let step = (out + (foot - station.root).unitize()?) * (2.0 * tol);
        let runs_on = on_face_at(k, part_mut(parts, b)?, f, &[end], step)?;
        // a little more than it takes, which the cut removes
        carry = if runs_on { carry + 0.25 * lead } else { 0.0 };
    }
    let length = share * curve.length(k, &interval, LENGTH_ACCURACY)?;
    let over = run(over);
    if over.max(carry) <= 0.0 || over.max(carry) >= length {
        return Ok(None);
    }
    let o = end - n * n.dot(end - at);
    let cut = WallCut::new(o, n, 2.0 * (lead + over + carry))?;
    Ok(Some((cut, carry)))
}

/// The beads along `joints` where some meet at `corners` (each with two or more of the
/// joints' ends): the beads that meet no other in one body
/// ([`beads_together`]), and each bead at a corner alone, an inside corner's beads joined as
/// they are (below 90° each cut at the other's wall first, its toes in the cut excused), an
/// outside corner closed by a wrap-around about the floor's normal whose section changes from
/// the first bead's end section to the second's ([`wrap_piece`], Q06), and two edges running
/// on smoothly, or two beads that share no face (they cross there: each runs through whole),
/// joined as they are. Asked for (`outside`, [`OutsideCorner::Mitre`]), or with more beads at
/// the corner (an L of sheets welded on both sides, T26), an outside pair is mitred to a sharp
/// point instead (each bead carried past the vertex and cut to its cell), and two beads on the
/// two sides of one wall (back to back, or one against the back of the other's wall) are
/// joined as they are. With `spans`, a corner joins only the ends whose span reaches it (the
/// first span starting there, the last ending there), each square there whatever `ends` says,
/// the corner's lengths those spans' (Q286: the shaped ends go on the chain's free ends); with
/// fewer than two such beads there is no corner, each end there is free, its own shape, and
/// the beads are united as they are. What a corner needs:
/// - every corner: each edge with one end at the vertex, and two beads that share a face
///   share one (the floor), each with its other face (its wall);
/// - an outside corner: the floor a plane (its normal the turning axis); wrapped, any legs
///   and face profiles, and a wall leaning out over its bead a plane (the part's corner is
///   cut from the wrap); mitred, two beads of the same legs on each face, each wall's foot
///   over the root along that normal (a wall square to the floor where the bead meets it;
///   the two feet's offsets together within the weld's fit tolerance), the first bead's end
///   profile turned onto the second's within that tolerance, the gap bounded over the whole
///   profile ([`turned_gap`]), and each joint straight between two planes; of two halves
///   ([`BeadFace::Halves`]), the same half on the floor for both beads (each half is its own
///   face's: [`WeldGap::HalvesDifferAtCorner`] where the faces are named in other orders and
///   the halves differ);
/// - an inside corner below 90°: each wall a plane (the bead is cut in it; a curved bead's
///   block kept ahead of the vertex along the wall) or the outside of a cylinder, a tube's
///   (the bead is cut at that cylinder itself, T29), each square to the floor in the same
///   way (the cut's block is sized for a square wall), and each bead, with the beads it runs
///   on into smoothly (a tube's foot split by its seam), longer than its part behind the
///   other's wall, the cut placed on each of them; or, with no bead to run on into, keeping
///   material out of the cut at its free other end, more than the parts build
///   ([`keeps_material_at`]).
///
/// Everything else at a corner is refused ([`WeldGap::BeadsMeetAtVertex`] at the corner's
/// site). A face is a part's face: beads on different parts share a floor only on the same
/// face of the same part.
///
/// # Errors
///
/// That refusal for a corner not built yet; those of [`bead_body`] and of the booleans.
#[allow(clippy::too_many_arguments)]
fn corner_beads(
    k: &mut Kernel,
    parts: &mut [&mut Brep],
    joints: &[BeadJoint],
    sizes: &[ChamferSize],
    face: BeadFace,
    spans: &[Vec<BeadSpan>],
    ends: [BeadEnd; 2],
    corners: &[Corner],
    outside: &OutsideCorners,
    notices: &mut Vec<BeadNotice>,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::corner_beads");
    use crate::blend::foot_blend::{normal_at, WELD_FIT_TOLERANCE};
    let mut cuts: Vec<Vec<WallCut>> = vec![Vec::new(); joints.len()];
    // per joint, whether its start, its end, is joined at a corner: square there (Q286)
    let mut square: Vec<[bool; 2]> = vec![[false; 2]; joints.len()];
    // per joint, how far its bead is carried past its start and its end (a mitre)
    let mut carried: Vec<[f64; 2]> = vec![[0.0; 2]; joints.len()];
    let mut pieces: Vec<Brep> = Vec::new();
    // beads that run on smoothly into each other at a corner (each joint and its length), and
    // the cuts at inside corners below 90 degrees still to place (T29): a bead whose part
    // behind the other's wall runs past its own edge (a tube's foot split by its seam near
    // the corner) has the cut placed on the beads it runs on into as well
    let mut smooth: Vec<SmoothJoin> = Vec::new();
    let mut walls: Vec<WallRun> = Vec::new();
    // joint `i`'s span reaching its start, or its end: a joint's end is in a corner only
    // where its own first span starts, or its last ends, there
    let reaching = |i: usize, at_start: bool| -> Option<BeadSpan> {
        let along = spans_of(spans, i);
        if at_start {
            along.first().copied().filter(|s| s.from <= 0.0)
        } else {
            along.last().copied().filter(|s| s.to >= 1.0)
        }
    };
    for c in corners {
        let refuse = || not_built_at(c.site);
        let mut wraps = Vec::new();
        // the ends whose span reaches the corner; fewer than two beads there: no corner, each
        // end is a free end, its own shape, and the beads are joined as they are below
        let joined: Vec<(usize, bool)> = c
            .ends
            .iter()
            .copied()
            .filter(|&(i, at_start)| reaching(i, at_start).is_some())
            .collect();
        let mut meeting: Vec<usize> = joined.iter().map(|e| e.0).collect();
        meeting.sort_unstable();
        meeting.dedup();
        if meeting.len() < 2 {
            continue;
        }
        let vertex = c.at;
        let mut corner = Vec::new();
        for &(i, at_start) in &joined {
            let (Some(joint), Some(size)) = (joints.get(i), sizes.get(i)) else {
                return Err(defect("a corner listed a joint index with no joint or no size, though its indices come from the joints given"));
            };
            let ChamferSize::Distances(legs) = *size else {
                return Err(SolidError::invalid_input(
                    OP,
                    "a weld bead's size is its two legs",
                ));
            };
            let end = CornerEnd::at(k, parts, joint, legs, at_start)?;
            // the corner is joined square, whatever shape the weld asks for its ends (Q286)
            if let Some([start, end]) = square.get_mut(i) {
                *if at_start { start } else { end } = true;
            }
            // the bead's length at the corner: its span there
            let share = reaching(i, at_start).map_or(1.0, |s| s.share());
            let length = share
                * Curve::from(end.blend.leader().clone()).length(
                    k,
                    end.blend.interval(),
                    LENGTH_ACCURACY,
                )?;
            corner.push((end, legs, length));
        }
        // the unit normal of support `i` of a corner's bead end at `uv`
        let normal = |k: &Kernel, e: &CornerEnd, i: usize, uv: Point2| -> Result<Vec3> {
            let side = e.blend.sides().get(i).ok_or_else(|| {
                defect("a corner's bead end had no support of an index its own faces gave")
            })?;
            normal_at(k, &side.surface, uv)?
                .ok_or_else(|| {
                    defect("a support's surface had no normal at a foot just solved on it")
                })?
                .unitize()
        };
        // how far the foot on support `w` of a corner's bead end stands off the normal of its
        // support `j` (the floor) through the root: `leg sin(delta)` for a wall `delta` off
        // square to the floor. Read from the foot's place, not from the wall's normal at the
        // foot: a wall curved in its section can stand upright at a foot that is not over
        // the root
        let off_square = |k: &Kernel, e: &CornerEnd, j: usize, w: usize| -> Result<f64> {
            let root_uv = e
                .station
                .root_uv
                .get(j)
                .copied()
                .ok_or_else(|| defect("a corner's bead end had no root parameters on its floor, though every station is built with both"))?;
            let axis = normal(k, e, j, root_uv)?;
            let foot = e
                .station
                .feet
                .get(w)
                .copied()
                .ok_or_else(|| defect("a corner's bead end had no foot on its wall, though every station is built with both"))?;
            let rise = foot - e.station.root;
            Ok((rise - axis * rise.dot(axis)).length())
        };
        let pairs: Vec<(usize, usize)> = (0..corner.len())
            .flat_map(|a| ((a + 1)..corner.len()).map(move |b| (a, b)))
            .collect();
        for (a, b) in pairs {
            let (Some((ea, legs_a, _)), Some((eb, legs_b, _))) = (corner.get(a), corner.get(b))
            else {
                return Err(defect("a pair of a corner's beads named an end the corner does not hold, though the pairs are built from its ends"));
            };
            // Two edges running on smoothly (a tangent line and arc, or two collinear pieces)
            // already share one square end: joined as they are, with no piece. Taken first:
            // collinear pieces share both their faces, which the corner below refuses.
            let sine = ea.away.cross(eb.away).length();
            if sine <= EFF_ZERO_RAD && ea.away.dot(eb.away) < 0.0 {
                if let (Some(&i), Some(&j), Some(la), Some(lb)) = (
                    joined.get(a),
                    joined.get(b),
                    corner.get(a).map(|e| e.2),
                    corner.get(b).map(|e| e.2),
                ) {
                    smooth.push(([i, j], [la, lb]));
                }
                continue;
            }
            // the face both beads lie on (the floor), and each bead's other face (its wall)
            let faces_a = ea.faces();
            let common: Vec<(usize, FaceId)> = eb
                .faces()
                .into_iter()
                .filter(|f| faces_a.contains(f))
                .collect();
            // beads that share no face cross at the vertex (lapped bars: one bead above the
            // joint, one below): each runs through whole and they are joined as they are, the
            // overlap once (T27, decided 17 Nov); two leaving the vertex the same way lie on
            // each other and are refused below
            if common.is_empty() && sine > EFF_ZERO_RAD {
                continue;
            }
            let [floor] = common[..] else {
                return Err(refuse());
            };
            let (Some(ja), Some(jb)) = (ea.side_on(floor), eb.side_on(floor)) else {
                return Err(refuse());
            };
            let (wa, wb) = (1 - ja, 1 - jb);
            let (ua, ub) = (ea.toward(ja)?, eb.toward(jb)?);
            let (wa_dir, wb_dir) = (ea.toward(wa)?, eb.toward(wb)?);
            // Two beads leaving the vertex the same way: back to back on the two sides of one
            // wall (a sheet welded on both sides), their walls' feet along each other and their
            // floors' feet on either side of them, joined as they are; any other pair overlaps,
            // and is refused.
            if sine <= EFF_ZERO_RAD {
                let one_wall =
                    wa_dir.cross(wb_dir).length() <= EFF_ZERO_RAD && wa_dir.dot(wb_dir) > 0.0;
                if one_wall && wa_dir.cross(ua).dot(wa_dir.cross(ub)) < 0.0 {
                    continue;
                }
                return Err(refuse());
            }
            // A bead against the back of the other's wall (a sheet welded on both sides): the
            // wall parts them, joined as they are (T26)
            if against_back_of(ea, ja, wa, eb)? || against_back_of(eb, jb, wb, ea)? {
                continue;
            }
            // Inside or outside, and below 90 degrees, by signs: on the floor `eb.away` leaves
            // the vertex at `sine` off `ea.away`'s line, so `eb.away . ua` is that sine, to the
            // feet's accuracy, past the angle zero (the smooth case is taken out above); at 90
            // degrees exactly the cut and the plain join are the same body.
            let inside_ab = eb.away.dot(ua) > 0.0;
            let inside_ba = ea.away.dot(ub) > 0.0;
            if inside_ab != inside_ba {
                return Err(refuse());
            }
            let (Some(&end_a), Some(&end_b)) = (joined.get(a), joined.get(b)) else {
                return Err(defect("a pair of a corner's beads had no index in the corner's list, though the pairs are built from it"));
            };
            let (ia, ib) = (end_a.0, end_b.0);
            if inside_ab {
                // below 90 degrees each bead runs into the other's wall: cut it there
                // (90 degrees to rounding is the plain join, the same body)
                if ea.away.dot(eb.away) > EFF_ZERO_RAD {
                    // each wall square to the floor, as round an outside corner: the block
                    // below is sized for a square wall (a bead's part behind a leaning wall
                    // runs farther along it than `lead / sine`)
                    let off = off_square(k, ea, ja, wa)? + off_square(k, eb, jb, wb)?;
                    if off > WELD_FIT_TOLERANCE {
                        return Err(refuse());
                    }
                    // each bead is cut by a block sized from its own legs: its part behind
                    // the other's wall runs at most `lead / sine` along it from the vertex
                    // (a curved wall is the outside of a cylinder, convex toward the bead: it
                    // recedes from the other bead, whose part behind it is shorter still)
                    for (me, cut_end, wall_end, wall, w, u) in [
                        (end_a, (legs_a, a), eb, wb, wb_dir, ub),
                        (end_b, (legs_b, b), ea, wa, wa_dir, ua),
                    ] {
                        let (legs, own) = cut_end;
                        let length = corner.get(own).map_or(0.0, |c| c.2);
                        let lead = legs[0].max(legs[1]) + rise(face);
                        let reach = 4.0 * lead / sine;
                        let cut = if wall_end.planar(wall) {
                            let mut n = wall_end.away.cross(w).unitize()?;
                            if n.dot(u) > 0.0 {
                                n = -n;
                            }
                            let block = WallCut::new(vertex, n, reach)?;
                            // a curved bead (a tube's foot) can come round behind the wall's
                            // plane far from the corner, past the wall: its block is kept
                            // ahead of the vertex along the wall's foot, where the wall is.
                            // Every point of the bead near the corner lies there (inside the
                            // corner, its floor's foot leaves toward the wall's bead)
                            let straight = match corner.get(own) {
                                Some(c) => c.0.blend.straight_between_planes()?,
                                None => true,
                            };
                            if straight {
                                block
                            } else {
                                block.ahead(wall_end.away)?
                            }
                        } else {
                            // T29: a cylinder whose material is inside it (the wall's own
                            // bead leaves it along the floor away from its axis); any other
                            // curved wall is refused
                            let rod = wall_end
                                .blend
                                .sides()
                                .get(wall)
                                .and_then(|s| Rod::of(&s.surface))
                                .filter(|r| u.dot(r.off_axis(vertex)) > 0.0)
                                .ok_or_else(refuse)?;
                            WallCut::inside(vertex, rod, reach)?
                        };
                        walls.push((me, length, lead / sine, cut, c.site));
                    }
                }
            } else {
                // an outside corner: a planar floor
                if !ea.planar(ja) || !eb.planar(jb) {
                    return Err(refuse());
                }
                // the floor's normal, exact for a plane, is the turning axis; turning `ua` to
                // `ub` about it, positive about `ua x ub`
                let root_uv = ea
                    .station
                    .root_uv
                    .get(ja)
                    .copied()
                    .ok_or_else(|| defect("a corner's bead end had no root parameters on its floor, though every station is built with both"))?;
                let axis = normal(k, ea, ja, root_uv)?;
                let ax = if ua.cross(ub).dot(axis) >= 0.0 {
                    axis
                } else {
                    -axis
                };
                let angle = det::acos(ua.dot(ub).clamp(-1.0, 1.0));
                // Two beads: wrapped round, the section changing from the first's to the
                // second's (Q06), whatever their legs and faces and however the walls lean,
                // unless a mitre is asked for this corner (Q03, pg2 W2)
                // A mitre builds for two beads of the same legs...
                let mitre_builds = |k: &Kernel| -> Result<bool> {
                    if legs_a.get(ja) != legs_b.get(jb) || legs_a.get(wa) != legs_b.get(wb) {
                        return Ok(false);
                    }
                    // ...of two halves, the same half on the floor (so on the wall too): each
                    // half is its own face's (support i's foot takes half i), and with the
                    // faces named in other orders the floor's half differs unless both halves
                    // are the same. The profiles below run floor to wall, so the halves meet
                    // face by face...
                    if let BeadFace::Halves(halves) = face {
                        if halves.get(ja) != halves.get(jb) {
                            return Ok(false);
                        }
                    }
                    // ...each wall's foot over the root along the floor's normal, the two
                    // feet's offsets from it together within the weld's fit tolerance: the
                    // wall's rung sweeps a cone about the axis, which stays within that of the
                    // walls' corner only where the walls are square to the floor there (two
                    // walls leaning alike turn one section onto the other exactly, and their
                    // rungs' cone still cuts into their corner)...
                    let off = off_square(k, ea, ja, wa)? + off_square(k, eb, jb, wb)?;
                    if off > WELD_FIT_TOLERANCE {
                        return Ok(false);
                    }
                    // ...the first bead's end profile (its root, its rungs, its section) turned
                    // to the second's meeting the second's end profile within the weld's fit
                    // tolerance, as every other rung of a bead: the gap is bounded over the
                    // whole profile (`turned_gap`), not read from the feet's offsets alone (a
                    // foot off the axis also stands lower). Two halves are compared point by
                    // point too, so each half has to meet the other bead's half on the same
                    // face...
                    let profile =
                        |e: &CornerEnd, legs: [f64; 2], floor: usize| -> Result<Profile> {
                            let (mut points, mut weights) =
                                e.blend.end_section(k, e.t, legs, face)?.control_polygon()?;
                            // from the floor's foot to the wall's: the same curve run
                            // backwards, each half still at its own foot
                            if floor != 0 {
                                points.reverse();
                                weights.reverse();
                            }
                            Ok(Profile {
                                root: e.station.root,
                                points,
                                weights,
                            })
                        };
                    let turned = profile(ea, *legs_a, ja)?.turned(ea.station.root, ax, angle);
                    let receiving = profile(eb, *legs_b, jb)?;
                    if !turned_gap(&turned, &receiving).is_some_and(|g| g <= WELD_FIT_TOLERANCE) {
                        return Ok(false);
                    }
                    // ...and straight joints between planes.
                    Ok(
                        ea.blend.straight_between_planes()?
                            && eb.blend.straight_between_planes()?,
                    )
                };
                let mitred = corner.len() > 2 || outside.of(vertex) == OutsideCorner::Mitre;
                // wrapped, the mitre is only read, and one that cannot be read does not build
                let builds = if mitred {
                    mitre_builds(k)?
                } else {
                    outside.read && mitre_builds(k).unwrap_or(false)
                };
                if corner.len() == 2 && outside.read {
                    notices.push(BeadNotice::OutsideCorner {
                        at: vertex,
                        mitred,
                        mitre_builds: builds,
                    });
                }
                if !mitred {
                    wraps.push(Wrap {
                        a,
                        b,
                        floors: [ja, jb],
                        axis: ax,
                        angle,
                    });
                    continue;
                }
                if !builds {
                    // the same legs with the faces named in other orders: the halves differ
                    if let BeadFace::Halves(halves) = face {
                        if legs_a.get(ja) == legs_b.get(jb)
                            && legs_a.get(wa) == legs_b.get(wb)
                            && halves.get(ja) != halves.get(jb)
                        {
                            return Err(not_built(WeldGap::HalvesDifferAtCorner, c.site));
                        }
                    }
                    return Err(refuse());
                }
                // Mitred on request (Q03), or with more beads at the corner (an L of sheets
                // welded on both sides, Q285 C): the outside pair is mitred to a sharp point
                // (Q04), each bead carried past the
                // vertex on its own foot blend and kept to its cell, `(p - v).a_i >= (p - v).a_j`
                // (`a` the beads' directions away from the vertex): a block behind the plane
                // between the two cells is cut from each.
                let cos = ea.away.dot(eb.away);
                let ats = (joined.get(a).map(|e| e.1), joined.get(b).map(|e| e.1));
                let (Some(at_a), Some(at_b)) = ats else {
                    return Err(defect("a pair of a corner's beads had no end in the corner's list, though the pairs are built from it"));
                };
                for (me, at_start, mine, other, legs) in
                    [(ia, at_a, ea, eb, legs_a), (ib, at_b, eb, ea, legs_b)]
                {
                    // a point of the section `lead` at most from the root, carried `s` past the
                    // vertex, is in the cell where `s (1 - cos) <= q . a_j`, and `q . a_j` is at
                    // most `lead sqrt(1 - cos^2)` (`q` square to `a_i`): carried twice that far,
                    // and the block reaches every point carried, `carry + lead` from the vertex
                    let lead = legs[0].max(legs[1]) + rise(face);
                    let carry = 2.0 * lead * ((1.0 + cos) / (1.0 - cos)).sqrt();
                    let n = (other.away - mine.away).unitize()?;
                    if let Some(c) = cuts.get_mut(me) {
                        c.push(WallCut::new(vertex, n, 2.0 * (carry + lead))?);
                    }
                    if let Some(end) = carried
                        .get_mut(me)
                        .and_then(|by| by.get_mut(usize::from(!at_start)))
                    {
                        *end = end.max(carry);
                    }
                }
            }
        }
        // the outside corners' pieces: the first bead's end section blended into the second's
        for w in wraps {
            let (Some((ea, legs_a, _)), Some((eb, legs_b, _))) = (corner.get(w.a), corner.get(w.b))
            else {
                return Err(defect("an outside corner's wrap named an end the corner does not hold, though the wraps are built from its ends"));
            };
            let [ja, jb] = w.floors;
            let lead = legs_a[0].max(legs_a[1]).max(legs_b[0]).max(legs_b[1]) + rise(face);
            let ends = [
                (ea, ja, wrap_end(k, ea, *legs_a, ja, face, false)?),
                (eb, jb, wrap_end(k, eb, *legs_b, jb, face, false)?),
            ];
            let (piece, lean) = wrap_piece(k, ends, lead, w.axis, w.angle, WELD_FIT_TOLERANCE)?
                .ok_or_else(refuse)?;
            if let Some(lean) = lean {
                notices.push(BeadNotice::WrapOnLeaningWalls { at: c.at, lean });
            }
            pieces.push(piece);
        }
    }
    // each cut at an inside corner below 90 degrees on its bead, and on the beads that bead
    // runs on into smoothly from its other end until their lengths together pass its part
    // behind the wall (`lead / sine`), along material that runs on: a bead whose span stops
    // short of its other end (a weld in spans) has a gap there, past which nothing of this
    // part is. A run no longer than that bound with no bead to run on into is decided from the
    // cut itself (the bound is a plane's: a curved bead shorter than it can come out in front
    // of the wall): it is built where its last bead keeps material out of the cut at its free
    // other end ([`keeps_material_at`]), and refused otherwise, as across a gap
    let whole = |i: usize| {
        spans_of(spans, i).len() == 1 && reaching(i, true).is_some() && reaching(i, false).is_some()
    };
    for ((me, at_start), length, need, cut, site) in walls {
        let mut run = length;
        let mut seen = vec![me];
        // the bead the run is on, and whether it came in at its start
        let mut on = (me, at_start);
        if let Some(c) = cuts.get_mut(me) {
            c.push(cut);
        }
        while run <= need {
            if !whole(on.0) {
                return Err(not_built_at(site));
            }
            // the run leaves the bead at its other end
            let out = (on.0, !on.1);
            let next = smooth.iter().find_map(|&([i, j], [li, lj])| {
                if i == out && !seen.contains(&j.0) {
                    Some((j, lj))
                } else if j == out && !seen.contains(&i.0) {
                    Some((i, li))
                } else {
                    None
                }
            });
            let Some((into, lj)) = next else {
                // the cut is on every bead of the run: does it leave the last one any material
                // at that bead's other end, a free end, square ends asked
                if ends == [BeadEnd::Square; 2]
                    && keeps_material_at(k, parts, joints, sizes, corners, out, &cut)?
                {
                    break;
                }
                return Err(not_built_at(site));
            };
            seen.push(into.0);
            run += lj;
            on = into;
            if let Some(c) = cuts.get_mut(into.0) {
                c.push(cut);
            }
        }
    }
    // the free ends at a side of a part the other part crosses at an angle, cut along it
    let at_sides = side_cuts(k, parts, joints, sizes, face, spans, ends, &square)?;
    for ((sides, cuts), carried) in at_sides.into_iter().zip(&mut cuts).zip(&mut carried) {
        for (side, by) in sides.into_iter().zip(carried) {
            if let Some((cut, carry)) = side {
                cuts.push(cut);
                *by = carry;
            }
        }
    }
    // the beads that meet no other and are not cut in one body, as without corners
    let mut at_corner: Vec<usize> = corners
        .iter()
        .flat_map(|c| c.ends.iter().map(|e| e.0))
        .collect();
    at_corner.extend((0..joints.len()).filter(|&i| cuts.get(i).is_some_and(|c| !c.is_empty())));
    let mut free_at = Vec::new();
    let (mut free_joints, mut free_sizes, mut free_spans) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (joint, &size)) in joints.iter().zip(sizes).enumerate() {
        if !at_corner.contains(&i) {
            free_at.push(i);
            free_joints.push(joint.clone());
            free_sizes.push(size);
            free_spans.push(spans_of(spans, i).to_vec());
        }
    }
    let mut joined: Option<Brep> = if free_joints.is_empty() {
        None
    } else {
        let mut told = Vec::new();
        let beads = beads_together(
            k,
            parts,
            &free_joints,
            &free_sizes,
            face,
            &free_spans,
            ends,
            &[],
            &[],
            &[],
            &mut told,
        )?;
        notices.extend(named_by(told, &free_at));
        Some(beads)
    };
    // each bead whose end meets another's alone, cut at the walls it runs into, square where
    // it is joined at a corner, then all joined (beads whose ends meet with no corner, a span
    // short of it, can still overlap there)
    for (i, (joint, size)) in joints.iter().zip(sizes).enumerate() {
        if !at_corner.contains(&i) {
            continue;
        }
        let mine = cuts.get(i).cloned().unwrap_or_default();
        let by = carried.get(i).copied().unwrap_or_default();
        let squared = square.get(i).copied().unwrap_or_default();
        let mut told = Vec::new();
        let mut bead = beads_together(
            k,
            parts,
            core::slice::from_ref(joint),
            core::slice::from_ref(size),
            face,
            &[spans_of(spans, i).to_vec()],
            ends,
            core::slice::from_ref(&mine),
            core::slice::from_ref(&by),
            core::slice::from_ref(&squared),
            &mut told,
        )?;
        notices.extend(named_by(told, &[i]));
        for cut in &mine {
            let block = wall_block(k, cut)?;
            bead = boolean_difference(k, bead, block)?;
        }
        joined = Some(match joined {
            None => bead,
            Some(body) => crate::boolean::api_brep::boolean_union(k, body, bead)?,
        });
    }
    let mut body = joined.ok_or_else(|| {
        defect("a corner joined no bead, though it is built only for two or more ends")
    })?;
    for piece in pieces {
        body = crate::boolean::api_brep::boolean_union(k, body, piece)?;
    }
    Ok(body)
}

/// An outside corner's wrap-around ([`wrap_piece`]): its two ends (indices into the corner's
/// ends, the wrap turning from the first to the second), each end's floor support, the unit
/// turning axis (the floor's normal) and the turn in radians.
struct Wrap {
    a: usize,
    b: usize,
    floors: [usize; 2],
    axis: Vec3,
    angle: f64,
}

/// A bead's end as an outside corner's wrap-around takes it ([`wrap_end`]): its profile (the
/// rung from the root to the floor's foot, the end section to the wall, and back to the root),
/// how far its wall's foot stands out over the bead from the floor's normal through the root
/// (negative: back from it), the wall's lean off square to the floor in degrees (signed alike),
/// the wall's unit normal toward the bead, whether the wall's surface is a plane, and whether the
/// section keeps clear of the floor and the wall (no control point behind either: an arc's
/// tangent at a toe runs to its control point).
struct WrapEnd {
    curves: Vec<Curve>,
    off: f64,
    lean: f64,
    wall_normal: Vec3,
    wall_planar: bool,
    clear: bool,
}

/// The arc of bead end `e`'s section at `sagitta`, from its first foot to its second, as one
/// rational quadratic piece. The kernel's own sections are two pieces
/// ([`BeadArc::rows`]), and two such arcs of other heights blend into a face with a crease along
/// its middle; with one piece each the face is smooth.
///
/// # Errors
///
/// Those of the piece ([`half_rows`]): an arc that turns near a half circle has none.
fn whole_arc(e: &CornerEnd, sagitta: f64) -> Result<BSplineCurve> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    use crate::surface::procedural_blend::bead::half_rows;
    let [a, b] = e.station.feet;
    let convex = (a + (b - a) * 0.5) - e.station.root;
    // the first half of a face over a chord twice as long is the arc over this one
    let ([_, corner, ..], [_, weight, ..]) = half_rows(
        a,
        a + (b - a) * 2.0,
        e.station.tangent,
        convex,
        [sagitta, 0.0],
    )?;
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 2,
        control_points: &[a, corner, b],
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[3, 3],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&[1.0, weight, 1.0]),
        trim: None,
    })
}

/// The profile of bead end `e` (legs `legs`, floor support `floor`) that a wrap-around turns:
/// in the plane of its end section, from the root along the floor to the floor's foot, along
/// the end section (`face`: a curve, or a curve per half, the kink between them a vertex) to
/// the wall's foot, and back to the root. With `one_piece` an arc is one piece ([`whole_arc`]), so it
/// pairs with an arc of another height and with a chord.
///
/// # Errors
///
/// Those of the end section, the curves and the directions.
fn wrap_end(
    k: &Kernel,
    e: &CornerEnd,
    legs: [f64; 2],
    floor: usize,
    face: BeadFace,
    one_piece: bool,
) -> Result<WrapEnd> {
    crate::profile::profile_scope!(k, "weld::bead::wrap_end");
    let wall = 1 - floor;
    let s = &e.station;
    let (Some(&foot), Some(&top)) = (s.feet.get(floor), s.feet.get(wall)) else {
        return Err(defect("a corner's bead end had no foot on one of its two supports, though every station is built with both"));
    };
    let u = e.toward(floor)?;
    let rise = top - s.root;
    let off = rise.dot(u);
    let lean = det::atan2(off, (rise - u * off).length()).to_degrees();
    let mut wall_normal = e.away.cross(e.toward(wall)?).unitize()?;
    if wall_normal.dot(u) < 0.0 {
        wall_normal = -wall_normal;
    }
    let mut floor_normal = e.away.cross(u);
    if floor_normal.dot(rise) < 0.0 {
        floor_normal = -floor_normal;
    }
    let arcs = match face {
        BeadFace::Arc(sagitta) if one_piece && sagitta != 0.0 => vec![whole_arc(e, sagitta)?],
        _ => e.blend.end_section_curves(k, e.t, legs, face)?,
    };
    let slack = 1e-9 * (1.0 + legs[0].max(legs[1]));
    let mut clear = true;
    for arc in &arcs {
        for p in arc.control_polygon()?.0 {
            let from_root = p - s.root;
            clear &= from_root.dot(floor_normal) >= -slack && from_root.dot(wall_normal) >= -slack;
        }
    }
    // the end section from the floor's foot to the wall's: the curves run backwards and in
    // the other order where the floor is support 2, each half still at its own foot
    let mut section: Vec<Curve> = arcs.into_iter().map(Curve::from).collect();
    if floor != 0 {
        section.reverse();
        for arc in &mut section {
            let whole = arc.natural_interval();
            arc.reverse_parameterization(k, &whole)?;
        }
    }
    let mut curves = vec![Curve::from(create_line_segment(s.root, foot)?)];
    curves.extend(section);
    curves.push(Curve::from(create_line_segment(top, s.root)?));
    Ok(WrapEnd {
        curves,
        off,
        lean,
        wall_normal,
        wall_planar: e.planar(wall),
        clear,
    })
}

/// The piece that closes an outside corner between two bead ends (each with its floor support
/// and its profile, [`wrap_end`]; `lead` the farthest a section reaches from the root), the first
/// turned `angle` about the unit `axis` (the floor's normal) through its root to the second (Q06):
/// a blended revolve whose section changes from the first end's profile to the second's
/// ([`blended_revolve`]), any legs and face profiles. A
/// wall whose foot stands out over its bead past `tolerance` (a wall leaning out) turns into
/// the part near the walls' corner: the part's corner, the block behind both walls' planes, is
/// cut from the piece (Q287), so both walls must then be flat (a plane, or a surface flat within
/// `tolerance`). A wall leaning away from its bead
/// past `tolerance` would put the profile behind the axis; its bead is refused before (its end
/// toe lies past the wall's face at the corner), and the corner too. With the piece, the larger
/// lean in degrees where a wall's foot stands off the normal past `tolerance` (what the user is
/// told); `None` for a corner not built.
///
/// # Errors
///
/// Those of the revolve and the boolean.
fn wrap_piece(
    k: &mut Kernel,
    ends: [(&CornerEnd, usize, WrapEnd); 2],
    lead: f64,
    axis: Vec3,
    angle: f64,
    tolerance: f64,
) -> Result<Option<(Brep, Option<f64>)>> {
    crate::profile::profile_scope!(k, "weld::bead::wrap_piece");
    let [(ea, ja, from), (eb, jb, to)] = ends;
    if from.off < -tolerance || to.off < -tolerance {
        return Ok(None);
    }
    // where either wall leans out the part's corner is cut behind both walls' planes: each
    // must be flat, a plane or a surface flat within the tolerance (an upright wall made as a
    // B-spline too)
    let over = from.off > tolerance || to.off > tolerance;
    if over {
        for (wall, e, j) in [(&from, ea, ja), (&to, eb, jb)] {
            if !(wall.wall_planar || e.flat(k, 1 - j, tolerance)?) {
                return Ok(None);
            }
        }
    }
    let mut piece = blended_revolve(
        k,
        &from.curves,
        &to.curves,
        ea.station.root,
        axis,
        angle,
        tolerance,
    )?;
    if over {
        let wedge = corner_wedge(
            k,
            ea.station.root,
            from.wall_normal,
            to.wall_normal,
            4.0 * lead,
        )?;
        piece = boolean_difference(k, piece, wedge)?;
    }
    let leaning = from.off.abs() > tolerance || to.off.abs() > tolerance;
    let lean = if from.lean.abs() >= to.lean.abs() {
        from.lean
    } else {
        to.lean
    };
    Ok(Some((piece, leaning.then_some(lean))))
}

/// One of the two beads [`corner_between`] closes a corner between.
#[derive(Debug, Clone, Copy)]
pub struct CornerBead<'a> {
    /// The joints it lies along; one end of one of them is at the corner.
    pub joints: &'a [BeadJoint],
    /// Its two legs, the first along each joint's first face.
    pub legs: [f64; 2],
    /// Its face.
    pub face: BeadFace,
}

impl<'a> CornerBead<'a> {
    /// Its joints' ends: each with its joint, whether it is the joint's start, and its point.
    ///
    /// # Errors
    ///
    /// Those of the joints' curves.
    fn ends(&self, k: &Kernel, parts: &[&mut Brep]) -> Result<Vec<(&'a BeadJoint, bool, Point3)>> {
        let mut ends = Vec::with_capacity(2 * self.joints.len());
        for joint in self.joints {
            let (curve, interval) = joint.curve(parts)?;
            for (at_start, t) in [(true, interval.min()), (false, interval.max())] {
                ends.push((joint, at_start, curve.evaluate_point(k, t)?));
            }
        }
        Ok(ends)
    }
}

/// The piece round an outside corner between two beads laid apart, each with its own legs and its
/// own face: the wrap-around of [`bead_body`]'s corners ([`OutsideCorner::Wrap`]) as a body of its
/// own, its section growing round the corner from the first bead's end section to the second's,
/// its two flat ends the beads' own end sections. The beads themselves are not built. The corner
/// is where an end of a joint of the first meets one of the second's (within the weld's fit
/// tolerance); or, with `round`, the part's face (its part and the face) that rounds the corner
/// off, a cylinder both walls run on into smoothly: each bead then ends where its wall does, and
/// the piece turns about the cylinder's axis, its wall that cylinder exactly.
///
/// Both beads lie on one plane (the floor) on the same side of it. Each face is flat, convex or
/// concave as it likes, or both have two halves (a flat one counts as two flat halves); each leg
/// changes on its own. A sharp corner takes leaning walls as [`bead_body`] does; a rounded one
/// needs walls square to the floor. Every part is only read. Not looked at, as for the wrap in a
/// weld: whether the piece's toe stays on the floor, and other faces of the parts near it.
///
/// # Errors
///
/// Native invalid input for a joint naming a part not given, beads with no one end each at the
/// corner, a `round` that is not a cylinder and an arc that turns near a half circle;
/// [`BlendFailure::SizeBelowResolution`]; [`WeldGap::BeadsMeetAtVertex`] at the corner where it is
/// not an outside corner of two beads on one plane, a round corner's wall leans or does not run on
/// into the round, two halves meet an arc, or a section would cut into the floor or its wall (its
/// own bead is refused with the size that fits); those of the joints' foot blends and the revolve.
pub fn corner_between(
    k: &mut Kernel,
    parts: &[&mut Brep],
    beads: [CornerBead<'_>; 2],
    round: Option<(usize, FaceId)>,
) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::corner_between");
    use crate::blend::foot_blend::WELD_FIT_TOLERANCE;
    use core::f64::consts::{PI, TAU};
    let tol = WELD_FIT_TOLERANCE;
    let [first, second] = beads;
    for bead in &beads {
        bead.face.check()?;
    }
    let rod = match round {
        None => None,
        Some((i, face)) => {
            let surface = part(parts, i)?.face(face)?.surface.as_ref();
            Some(surface.and_then(Rod::of).ok_or_else(|| {
                SolidError::invalid_input(OP, "the face that rounds a corner off is a cylinder")
            })?)
        }
    };
    let on_rod = |r: &Rod, p: Point3| (r.off_axis(p).length() - r.radius).abs() <= tol;
    let mut found = Vec::new();
    for (joint_a, start_a, p) in first.ends(k, parts)? {
        for (joint_b, start_b, q) in second.ends(k, parts)? {
            let meet = match &rod {
                None => p.distance(q) <= tol,
                Some(r) => on_rod(r, p) && on_rod(r, q),
            };
            if meet {
                found.push(((joint_a, start_a), (joint_b, start_b), p));
            }
        }
    }
    let [((joint_a, start_a), (joint_b, start_b), at)] = found[..] else {
        return Err(SolidError::invalid_input(
            OP,
            "two beads round a corner each have one end there",
        ));
    };
    let refuse = || not_built_at(Site::point(at));
    below_resolution(first.legs, joint_a.resolution(parts)?)?;
    below_resolution(second.legs, joint_b.resolution(parts)?)?;
    // flat beside two halves: two flat halves; an arc beside them has no halves to pair with
    let faces = match (first.face, second.face) {
        (BeadFace::Halves(a), BeadFace::Arc(0.0)) => {
            [BeadFace::Halves(a), BeadFace::Halves([0.0; 2])]
        }
        (BeadFace::Arc(0.0), BeadFace::Halves(b)) => {
            [BeadFace::Halves([0.0; 2]), BeadFace::Halves(b)]
        }
        (BeadFace::Halves(_), BeadFace::Arc(_)) | (BeadFace::Arc(_), BeadFace::Halves(_)) => {
            return Err(refuse());
        }
        (a, b) => [a, b],
    };
    let ea = CornerEnd::at(k, parts, joint_a, first.legs, start_a)?;
    let eb = CornerEnd::at(k, parts, joint_b, second.legs, start_b)?;
    let on_a = ea.faces();
    let common: Vec<(usize, FaceId)> = eb
        .faces()
        .into_iter()
        .filter(|f| on_a.contains(f))
        .collect();
    let [floor] = common[..] else {
        return Err(refuse());
    };
    let (Some(ja), Some(jb)) = (ea.side_on(floor), eb.side_on(floor)) else {
        return Err(refuse());
    };
    if !ea.planar(ja) || !eb.planar(jb) {
        return Err(refuse());
    }
    // the floor's normal, the way the corner turns on from the first bead's end
    let (ua, ub) = (ea.toward(ja)?, eb.toward(jb)?);
    let axis = ea.away.cross(ua).unitize()?;
    let mut angle = det::atan2(ua.cross(ub).dot(axis), ua.dot(ub));
    if angle < 0.0 {
        angle += TAU;
    }
    // an outside corner: less than half a turn at a sharp edge, and the turn comes to the second
    // bead's end the way that bead goes on
    let most = if rod.is_some() { TAU } else { PI };
    let outside = angle > EFF_ZERO_RAD
        && angle < most - EFF_ZERO_RAD
        && axis.cross(ub).dot(eb.away) > 0.0
        && ea.toward(1 - ja)?.dot(axis) * eb.toward(1 - jb)?.dot(axis) > 0.0;
    if !outside {
        return Err(refuse());
    }
    let from = wrap_end(k, &ea, first.legs, ja, faces[0], true)?;
    let to = wrap_end(k, &eb, second.legs, jb, faces[1], true)?;
    if !from.clear || !to.clear {
        return Err(refuse());
    }
    let reach = |b: &CornerBead<'_>| b.legs[0].max(b.legs[1]) + rise(b.face);
    let lead = reach(&first).max(reach(&second));
    let Some(rod) = rod else {
        let ends = [(&ea, ja, from), (&eb, jb, to)];
        return wrap_piece(k, ends, lead, axis, angle, tol)?
            .map(|(piece, _)| piece)
            .ok_or_else(refuse);
    };
    // round a cylinder: its axis the floor's normal, each wall square to the floor and running on
    // into it, all to the tolerance over the section's reach
    let mut runs_on =
        from.off.abs() <= tol && to.off.abs() <= tol && rod.axis.cross(axis).length() * lead <= tol;
    for (e, u) in [(&ea, ua), (&eb, ub)] {
        runs_on &= (rod.off_axis(e.station.root).unitize()? - u).length() * lead <= tol;
    }
    if !runs_on {
        return Err(refuse());
    }
    let centre = ea.station.root - rod.off_axis(ea.station.root);
    blended_revolve(k, &from.curves, &to.curves, centre, axis, angle, tol)
}

/// The block of a part's outside corner at `at` between two planar walls of unit normals `na`
/// and `nb` (out of the part): every point behind both walls' planes within `reach` of their
/// line, swept along that line `reach` either way.
///
/// # Errors
///
/// Those of the directions (walls parallel) and the sweep.
fn corner_wedge(k: &mut Kernel, at: Point3, na: Vec3, nb: Vec3, reach: f64) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::corner_wedge");
    let e = na.cross(nb).unitize()?;
    // each wall's direction square to the corner's line, into the part along it
    let mut ta = e.cross(na);
    if ta.dot(nb) > 0.0 {
        ta = -ta;
    }
    let mut tb = e.cross(nb);
    if tb.dot(na) > 0.0 {
        tb = -tb;
    }
    let o = at - e * reach;
    let corners = [o, o + ta * reach, o + (ta + tb) * reach, o + tb * reach];
    let mut sides = Vec::with_capacity(4);
    for (i, &p) in corners.iter().enumerate() {
        let q = corners.get((i + 1) % 4).copied().ok_or_else(|| {
            defect("a corner block's outline lost a corner while its sides were walked")
        })?;
        sides.push(Curve::from(create_line_segment(p, q)?));
    }
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    create_linear_sweep(k, &refs, e, 2.0 * reach, true)
}

/// The block of `cut` ([`WallCut`]).
///
/// # Errors
///
/// Those of the sweep.
fn wall_block(k: &mut Kernel, cut: &WallCut) -> Result<Brep> {
    crate::profile::profile_scope!(k, "weld::bead::wall_block");
    let (o, x, y) = (cut.o, cut.x, cut.y);
    if let Some(rod) = cut.rod {
        // the cylinder from `reach` below the corner along the axis to `reach` above it
        let base = o - rod.off_axis(o) - rod.axis * cut.reach;
        let frame = Axis2Placement::new(base, x, y);
        return crate::primitive::api_primitives::create_cylinder_on(
            k,
            &frame,
            rod.radius,
            2.0 * cut.reach,
        );
    }
    let h = 2.0 * cut.reach;
    // from the vertex out only, where it is kept ahead
    let back = if cut.ahead { 0.0 } else { h };
    let corners = [
        o - x * back - y * h,
        o + x * h - y * h,
        o + x * h + y * h,
        o - x * back + y * h,
    ];
    let mut sides = Vec::with_capacity(4);
    for (i, &p) in corners.iter().enumerate() {
        let q = corners.get((i + 1) % 4).copied().ok_or_else(|| {
            defect("a wall block's square lost a corner while its sides were walked")
        })?;
        sides.push(Curve::from(create_line_segment(p, q)?));
    }
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    create_linear_sweep(k, &refs, cut.n, cut.reach, true)
}

/// The stretches of one edge that `keep` takes, in order, each with whether its start and its
/// end face another stretch taken: a gap in the joint ([`CutShort::gaps`]). A stretch left out
/// is no joint, so an end facing only that is where the bead stops, not a gap (`CodeRabbit` on
/// #29090).
fn kept_with_gaps<T>(
    stretches: Vec<T>,
    mut keep: impl FnMut(&T) -> Result<bool>,
) -> Result<Vec<(T, [bool; 2])>> {
    let mut kept = Vec::new();
    for s in stretches {
        if keep(&s)? {
            kept.push(s);
        }
    }
    let last = kept.len().saturating_sub(1);
    Ok(kept
        .into_iter()
        .enumerate()
        .map(|(at, s)| (s, [at > 0, at < last]))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{
        keeps_material, kept_with_gaps, overlap_in_part, turned_gap, Profile, Rod, WallCut,
    };

    /// A gap is told only between stretches that are kept: an end facing a stretch that is no
    /// joint is where the bead stops (`CodeRabbit` on #29090).
    #[test]
    fn a_gap_is_only_between_stretches_kept() {
        let flags = |keep: [bool; 3]| -> Vec<(usize, [bool; 2])> {
            kept_with_gaps(vec![0, 1, 2], |&i| Ok(keep[i])).unwrap()
        };
        assert_eq!(
            flags([true, true, true]),
            vec![(0, [false, true]), (1, [true, true]), (2, [true, false])]
        );
        // the last stretch is no joint: the middle one stops at its end, with no gap there
        assert_eq!(
            flags([true, true, false]),
            vec![(0, [false, true]), (1, [true, false])]
        );
        assert_eq!(flags([false, true, false]), vec![(1, [false, false])]);
    }
    use crate::blend::foot_blend::WELD_FIT_TOLERANCE;
    use crate::geom::vector3d::{Point3, Vec3};

    fn profile(points: &[Point3], weights: &[f64]) -> Profile {
        Profile {
            root: Point3::new(0.0, 0.0, 0.0),
            points: points.to_vec(),
            weights: weights.to_vec(),
        }
    }

    /// A short bead's refusal is decided from what the cut leaves: a plane cut through the
    /// origin, its block behind `y = 0` (the normal `+y` into the wall), and points of a bead
    /// against parts of tolerance 1e-5, whose least size is 8 x 1e-5 = 8e-5. A point 1 mm in
    /// front keeps material; one 4e-5 in front is a sliver that counts as nothing, and one on or
    /// behind the plane is cut; one 9e-5 in front among them keeps material. Against a rod of
    /// radius 10 the same, read from the cylinder.
    #[test]
    fn a_bead_keeps_material_out_of_a_cut_only_past_the_least_size_built() {
        let o = Point3::new(0.0, 0.0, 0.0);
        let plane = WallCut::new(o, Vec3::new(0.0, 1.0, 0.0), 10.0).unwrap();
        // a point `front` in front of the wall: on the side away from its normal
        let at = |front: f64| Point3::new(3.0, -front, 0.0);
        assert!(keeps_material(&plane, &[at(1.0)], 1e-5));
        assert!(!keeps_material(&plane, &[at(4e-5)], 1e-5));
        assert!(!keeps_material(&plane, &[at(-1.0), at(0.0)], 1e-5));
        assert!(keeps_material(&plane, &[at(-1.0), at(9e-5)], 1e-5));
        assert!(!keeps_material(&plane, &[], 1e-5));
        let rod = Rod {
            origin: o,
            axis: Vec3::new(0.0, 0.0, 1.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            radius: 10.0,
        };
        let cylinder = WallCut::inside(Point3::new(10.0, 0.0, 0.0), rod, 10.0).unwrap();
        let out = |r: f64| Point3::new(r, 0.0, 2.0);
        assert!(keeps_material(&cylinder, &[out(11.0)], 1e-5));
        assert!(!keeps_material(&cylinder, &[out(10.0 + 4e-5)], 1e-5));
        assert!(!keeps_material(&cylinder, &[out(9.0)], 1e-5));
    }

    /// A square wrap: the floor `z = 0`, the first bead's floor foot along `x` turned a quarter
    /// about `z` lands on the second's along `y`, the wall foot over the root stays, and an
    /// arc's middle point turns with them: the gap is rounding only.
    #[test]
    fn a_profile_turned_onto_its_twin_meets_it() {
        let w = [1.0, 0.8, 1.0];
        let first = profile(
            &[
                Point3::new(5.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 3.0),
                Point3::new(0.0, 0.0, 5.0),
            ],
            &w,
        );
        let second = profile(
            &[
                Point3::new(0.0, 5.0, 0.0),
                Point3::new(0.0, 3.0, 3.0),
                Point3::new(0.0, 0.0, 5.0),
            ],
            &w,
        );
        let turned = first.turned(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            core::f64::consts::FRAC_PI_2,
        );
        let gap = turned_gap(&turned, &second);
        assert!(gap.is_some_and(|g| g < 1e-9), "{gap:?}");
        // the same points with other weights: the weights' spread over the reach
        let heavier = profile(&second.points, &[1.0, 0.9, 1.0]);
        let gap = turned_gap(&turned, &heavier).unwrap_or(f64::INFINITY);
        let want = (0.9 / 0.8 - 1.0) * 5.0;
        assert!(gap >= want && gap < want + 1e-9, "{gap} {want}");
    }

    /// The reviewer's case on #18495: wall legs 0.01, the turned wall foot 0.0099 off the axis
    /// and so only 0.00141 above the root, the receiving one on the axis at 0.01. The feet's
    /// offsets from the axis add to 0.0099, under the fit tolerance (0.01), but the feet are
    /// 0.0131 apart: refused by the gap.
    #[test]
    fn a_wall_foot_off_the_axis_and_low_is_caught_by_the_gap() {
        let low = (0.01_f64 * 0.01 - 0.0099 * 0.0099).sqrt();
        let turned = profile(
            &[Point3::new(0.01, 0.0, 0.0), Point3::new(-0.0099, 0.0, low)],
            &[],
        );
        let receiving = profile(
            &[Point3::new(0.01, 0.0, 0.0), Point3::new(0.0, 0.0, 0.01)],
            &[],
        );
        let gap = turned_gap(&turned, &receiving).unwrap_or(0.0);
        assert!(gap > WELD_FIT_TOLERANCE, "{gap}");
        assert!((gap - 0.0131).abs() < 1e-4, "{gap}");
    }

    /// Two joints on one line, each over its own stretch: one along 0..60 and one along 0..100
    /// share 0..60 and overlap in part in either order (#26408); 0..50 and 50..100 only touch,
    /// and 0..40 and 60..100 lie apart: neither overlaps.
    #[test]
    fn joints_on_one_line_overlap_in_part_only_where_they_share_a_stretch() {
        use crate::curve::curve::Curve;
        use crate::kernel::Kernel;
        use crate::primitive::api_curves::create_line_segment;
        let k = Kernel::default();
        let joint = |a: f64, b: f64| {
            let c = Curve::from(
                create_line_segment(Point3::new(45.0, a, 10.0), Point3::new(45.0, b, 10.0))
                    .unwrap(),
            );
            let i = c.natural_interval();
            let ends =
                [i.min(), i.evaluate(0.5), i.max()].map(|t| c.evaluate_point(&k, t).unwrap());
            (c, ends)
        };
        let overlap = |(c, x): &(Curve, [Point3; 3]), (d, y): &(Curve, [Point3; 3])| {
            overlap_in_part(&k, (c, *x), (d, *y), 1e-6).unwrap()
        };
        let (short, long) = (joint(0.0, 60.0), joint(0.0, 100.0));
        assert!(overlap(&short, &long) && overlap(&long, &short));
        let (first, second) = (joint(0.0, 50.0), joint(50.0, 100.0));
        assert!(!overlap(&first, &second) && !overlap(&second, &first));
        let (near, far) = (joint(0.0, 40.0), joint(60.0, 100.0));
        assert!(!overlap(&near, &far) && !overlap(&far, &near));
    }

    /// A sagitta refusal where no sagitta builds (a bound of 0, below or not a number) has no
    /// fit, and the readers that look on from it (`beads_apart`'s edges after it, the shaped
    /// ends of `ends_at_sagitta_fit`) read it as a sagitta of 0, as they read the fit of 0 it
    /// gave before. A leg below the body's resolution names no fit and does not say that no
    /// leg builds either.
    #[test]
    fn where_no_sagitta_builds_the_sagitta_read_on_is_0() {
        use super::{no_leg_below_resolution, sagitta_fit_of, sagitta_refusal, OP};
        use crate::error::blend::BlendFailure;
        use crate::error::{Bound, Failure, Fit, FitMeasure};
        let edge = crate::topology::EdgeId::from_index(2);
        for bound in [0.0, -1.0, f64::NAN] {
            let refused = sagitta_refusal(edge, bound);
            assert_eq!(refused.fit(), None, "{bound}");
            assert_eq!(refused.none_builds(), Some(FitMeasure::Sagitta), "{bound}");
            assert_eq!(sagitta_fit_of(&refused), Some(0.0), "{bound}");
        }
        let below = f64::from_bits(1.5f64.to_bits() - 1);
        assert_eq!(sagitta_fit_of(&sagitta_refusal(edge, 1.5)), Some(below));
        let no_leg = Failure::new(OP, BlendFailure::NoRoom(super::NoRoomReason::NoToeAtLeg))
            .with_fit(Fit::closed(0.0, FitMeasure::Leg, Bound::AtMost, None))
            .into_error();
        let kept = no_leg_below_resolution(1e-6, no_leg);
        assert_eq!((kept.fit(), kept.none_builds()), (None, None));
    }

    #[test]
    fn least_corner_point_treats_signed_zeros_as_equal_and_survives_nan() {
        let p = Point3::new(0.0, 0.0, 0.0);
        let q = Point3::new(-0.0, 0.001, 0.0);
        assert_eq!(super::least_corner_point([p, q]).unwrap().y, 0.0);
        assert_eq!(super::least_corner_point([q, p]).unwrap().y, 0.0);
        let nan = Point3::new(f64::NAN, 0.0, 0.0);
        assert_eq!(super::least_corner_point([nan, q, p]), Some(p));
        assert_eq!(super::least_corner_point([p, q, nan]), Some(p));
    }
}
