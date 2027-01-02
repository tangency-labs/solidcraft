//! Boundary surfaces (Surface › Boundary): one B-spline face through curves in one or two
//! directions (a loft between curves, a Coons patch inside four, a Gordon surface through a
//! network), made from sketch curves, 3D sketch curves or a body's edges. A boundary curve that
//! is a chain of open edges of a surface may carry a continuity condition with the face beside
//! it: G1 (tangent) or G2 (curvature). Any curve may lie in a mirror plane, which the surface
//! then leaves square to it ([`CurveSource::Mirrored`]).
//!
//! The surface is solidcore's (`solidcore_ops::network::boundary_surface`, the kernel's
//! `nurbs::network`): this module passes it the curves and the faces beside them as record data,
//! words its refusals with the curves' labels, and makes the face of the surface it returns.
//!
//! The two-curve bridge with G0–G3 against a sketch's plane is [`crate::boundary`]; this is the
//! general case: three or four sides, interior curves, 3D curves and edges.

use solidcore_ops::curve_plane::CurvePlane;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::network::guide::{self, GuideEnd, StraightGuide, align_guide_controls};
use solidcore_ops::network::{
    self as ops_net, Beside, BoundaryCurve as OpsCurve, CurveId, EdgePiece, Family, Fitted, MirrorRefusal, NetworkSurfaceRefusal, SideNote,
    SourceRefusal,
};
use solidcore_record::brep::Brep;
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::bspline::{HPoint, NurbsSurface};
use solidcraft_geom::prelude::*;
use solidcraft_smlib::flat::MAX_TOLERANCE;

use solidcraft_kernel_api::op_values::{BoundaryMade, BoundaryNote};

use crate::body::Body;
use crate::continuity_order::{Construction, Continuity};
use crate::history::FaceOrigin;
use crate::surfaces::{Parts, spline_curve, spline_surface, surface_body, uv_line};
use crate::text::point_text;
use crate::{KernelError, PathSeg, PointPath, Result};

/// How far apart curves of the two directions may pass and still cross (mm).
pub const CROSS_TOLERANCE: f64 = 0.01;
/// How far the surface may stray from its curves (mm).
pub const FIT_TOLERANCE: f64 = 1e-4;
/// Most curves in one direction of a network: kernel-api's, so every build names it.
pub use solidcraft_kernel_api::op_values::MAX_NETWORK_CURVES;
/// Most points picking the edges of one curve, and most sketch curves one curve of a boundary
/// surface chains: kernel-api's, so every build names them.
pub use solidcraft_kernel_api::op_values::{MAX_CHAIN_CURVES, MAX_EDGE_PICKS};
// kernel-api repeats solidcore's number; the two must agree.
const _: () = assert!(MAX_NETWORK_CURVES == ops_net::MAX_BOUNDARY_CURVES);
/// The smallest and largest tangent strength of a G1 or G2 curve: kernel-api's, so every build
/// names them (the kernel's, `solidcore::nurbs::network::{MIN_STRENGTH, MAX_STRENGTH}`).
pub use solidcraft_kernel_api::op_values::{MAX_TANGENT_STRENGTH, MIN_TANGENT_STRENGTH};
// kernel-api repeats solidcore's numbers; they must agree.
const _: () = assert!(MIN_TANGENT_STRENGTH.to_bits() == ops_net::MIN_STRENGTH.to_bits());
const _: () = assert!(MAX_TANGENT_STRENGTH.to_bits() == ops_net::MAX_STRENGTH.to_bits());

/// The network's continuity for a curve's, refused past what a network builds
/// ([`Construction::Network`]).
fn net_order(c: &BoundaryCurve) -> Result<ops_net::Continuity> {
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("{}: {why}", c.label)),
        other => other,
    };
    match crate::continuity_order::built_by(c.continuity, Construction::Network).map_err(named)? {
        Continuity::G0 => Ok(ops_net::Continuity::G0),
        Continuity::G1 => Ok(ops_net::Continuity::G1),
        Continuity::G2 => Ok(ops_net::Continuity::G2),
        higher => Err(KernelError::Failed(format!("a curve network has no {} condition yet", higher.code()))),
    }
}

/// Where a curve of a boundary surface comes from: kernel-api's, over this crate's body.
pub type CurveSource<'a> = solidcraft_kernel_api::op_values::CurveSource<'a, Body>;

/// A curve of a boundary surface: kernel-api's, over this crate's body.
pub type BoundaryCurve<'a> = solidcraft_kernel_api::op_values::BoundaryCurve<'a, Body>;

/// The face beside edge `e` of `r`, walked the way `forward` says: its surface and domain, and
/// whether its loop runs the edge the way the chain does. Refused for an edge that is not an
/// open edge of one face.
fn beside(label: &str, r: &Brep, e: usize, forward: bool) -> Result<Beside> {
    let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid(format!("{label}: an edge reference")))?;
    let [u] = edge.uses.as_slice() else {
        return Err(KernelError::Invalid(format!("{label}: G1 and G2 need an open edge of a surface (an edge with a face on one side only)")));
    };
    // How the face's loop (counter-clockwise about its surface's natural normal) runs the edge.
    let face = r.faces.get(u.face as usize).ok_or_else(|| KernelError::Failed("boundary surface: an edge's face".into()))?;
    let in_loop = match face.loops.get(u.r#loop as usize) {
        Some(solidcore_record::brep::Loop::Edges { edges }) => edges.get(u.position as usize).map(|x| x.forward),
        _ => None,
    };
    let in_loop = in_loop.ok_or_else(|| KernelError::Failed("boundary surface: an edge's face".into()))?;
    Ok(Beside { surface: face.parameters().clone(), domain: face.domain, along: in_loop == forward })
}

/// The surface's record spline as a [`NurbsSurface`].
fn nurbs_of(s: &solidcore_record::brep::Surface) -> Result<NurbsSurface> {
    let fail = || KernelError::Failed("boundary surface: the surface is not a spline".into());
    let solidcore_record::brep::Surface::Spline { u_knots, v_knots, points } = s else {
        return Err(fail());
    };
    let nu = points.len();
    let nv = points.first().map_or(0, Vec::len);
    let du = u_knots.len().checked_sub(nu + 1).ok_or_else(fail)?;
    let dv = v_knots.len().checked_sub(nv + 1).ok_or_else(fail)?;
    let mut pts = Vec::with_capacity(nu * nv);
    for b in 0..nv {
        for col in points {
            let p = col.get(b).ok_or_else(fail)?;
            pts.push(Vec3::new(p[0], p[1], p[2]));
        }
    }
    let weights = vec![1.0; pts.len()];
    NurbsSurface::new([du, dv], [u_knots.clone(), v_knots.clone()], &pts, &weights).map_err(|e| KernelError::Failed(format!("boundary surface: {e}")))
}

/// The curve `c` names, of `u` or `v`.
fn curve_of<'c, 'a>(c: CurveId, u: &'c [BoundaryCurve<'a>], v: &'c [BoundaryCurve<'a>]) -> Option<&'c BoundaryCurve<'a>> {
    (if c.family == Family::V { v } else { u }).get(c.index)
}

/// The label of the curve `c` names, or "a curve".
fn label_of(c: CurveId, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> String {
    curve_of(c, u, v).map_or_else(|| "a curve".to_owned(), |x| x.label.clone())
}

/// A curve the kernel cannot make, in the words the boundary surface has always used, naming
/// it by label.
fn describe_source(curve: CurveId, problem: SourceRefusal, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> KernelError {
    let l = label_of(curve, u, v);
    let edges = matches!(curve_of(curve, u, v).map(|c| c.source.curve()), Some(CurveSource::Edges { .. }));
    KernelError::Invalid(match problem {
        SourceRefusal::Count => format!("{l} has no curves, or too many"),
        SourceRefusal::Apart => format!("{l}: its curves don't meet end to end"),
        SourceRefusal::NoLength => format!("{l} has no length"),
        SourceRefusal::NotEvaluated if edges => format!("{l}: an edge can't be evaluated"),
        SourceRefusal::NotEvaluated => format!("{l} can't be evaluated"),
        SourceRefusal::NotFinite => format!("{l} has a point that is not a finite number"),
        SourceRefusal::Refused(why) => format!("{l}: {why}"),
        SourceRefusal::FaceRefused(why) => return KernelError::Failed(format!("boundary surface: {l}: the face beside it: {why}")),
        SourceRefusal::NotFollowed(why) => format!("{l} can't be followed smoothly: {why}"),
    })
}

/// The error of the ops boundary surface as the kernel's: a refusal in the boundary surface's
/// words, a panic the ops session caught as internal, anything else as a failure.
fn ops_error(e: solidcore_ops::Error, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> KernelError {
    match e {
        solidcore_ops::Error::Boundary(r) => describe(r, u, v),
        solidcore_ops::Error::BoundarySource { curve, problem } => describe_source(curve, problem, u, v),
        solidcore_ops::Error::Argument => KernelError::Invalid("boundary surface: a curve or face the kernel refuses".into()),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("boundary surface: {m}")),
        other => KernelError::Failed(format!("boundary surface: {other}")),
    }
}

/// A plane as the kernel's curves take it: a point of it and its normal.
fn curve_plane(p: Plane) -> CurvePlane {
    let (o, n) = (p.origin, p.normal());
    CurvePlane { origin: [o.x, o.y, o.z], normal: [n.x, n.y, n.z] }
}

/// The chain of `edges` of `r`, each run forwards or back, as its side of a mirror plane is read,
/// with `points` along it.
pub(crate) fn mirror_edge(r: &Brep, edges: &[(usize, bool)], points: Vec<Vec3>) -> Result<ops_net::MirrorEdge> {
    let piece = |&(e, forward): &(usize, bool)| {
        let edge = r.edges.get(e).ok_or_else(|| KernelError::Failed("mirror plane: edge reference".into()))?;
        let [a, z] = edge.interval;
        Ok((edge.parameters().clone(), if forward { [a, z] } else { [z, a] }))
    };
    Ok(ops_net::MirrorEdge { pieces: edges.iter().map(piece).collect::<Result<_>>()?, ..mirror_points(points) })
}

/// A curve known by `points` along it, as its side of a mirror plane is read.
pub(crate) fn mirror_points(points: Vec<Vec3>) -> ops_net::MirrorEdge {
    ops_net::MirrorEdge { points: points.into_iter().map(|p| [p.x, p.y, p.z]).collect(), pieces: Vec::new() }
}

/// The unit direction in which a surface leaves the mirror plane of its edge `own` (called `label`
/// in messages), square to it: `plane`, or with none the plane the edge lies in itself, to the side
/// of it `others` are on.
pub(crate) fn mirror_direction(label: &str, own: &ops_net::MirrorEdge, others: &[ops_net::MirrorEdge], plane: Option<Plane>) -> Result<Vec3> {
    let [x, y, z] = ops_net::mirror_direction(own, others, plane.map(curve_plane), FIT_TOLERANCE)
        .map_err(|e| ops_error(e, &[], &[]))?
        .map_err(|why| describe_mirror(label, why))?;
    Ok(Vec3::new(x, y, z))
}

/// Why the curve `l` has no mirror plane to leave square, in words.
fn describe_mirror(l: &str, problem: MirrorRefusal) -> KernelError {
    // a distance to the micrometre, a shorter one as it is
    let mm = |d: f64| if d < 1e-3 { format!("{d:.1e} mm") } else { format!("{d:.3} mm") };
    KernelError::Invalid(match problem {
        MirrorRefusal::Point => format!("{l} is a point: a mirror plane needs a curve"),
        MirrorRefusal::NoPlane => format!("{l}: its mirror plane has no direction"),
        MirrorRefusal::Straight => format!("{l} is straight, so it lies in many planes: pick the mirror plane it is in"),
        MirrorRefusal::NotPlanar { off } => {
            format!("{l} lies in no plane (it strays {} from the one that fits it), so it can't lie in a mirror plane", mm(off))
        }
        MirrorRefusal::OffPlane { off } => format!("{l} does not lie in its mirror plane: it is up to {} off it", mm(off)),
        MirrorRefusal::BothSides { reach } => {
            format!("the other curves run {} past the mirror plane of {l}: the surface would cross its own mirror image", mm(reach))
        }
        MirrorRefusal::AllInPlane => format!("every curve lies in the mirror plane of {l}: the surface has no side of it to leave to"),
    })
}

/// The largest number of tenths strictly below `bound`: a strength that fits where every
/// strength below `bound` fits and `bound` does not.
fn below_in_tenths(bound: f64) -> f64 {
    ((bound * 10.0).ceil() - 1.0) / 10.0
}

/// The largest number of tenths at most `shown`: a strength that fits where `shown` was shown
/// to fit.
fn at_most_in_tenths(shown: f64) -> f64 {
    (shown * 10.0).floor() / 10.0
}

/// The refusal in the words the boundary surface has always used, naming the curves by label.
fn describe(r: NetworkSurfaceRefusal, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> KernelError {
    use NetworkSurfaceRefusal as R;
    let label = |c: CurveId| label_of(c, u, v);
    let mirrored = |c: CurveId| curve_of(c, u, v).is_some_and(|x| x.source.is_mirrored());
    let invalid = KernelError::Invalid;
    let unsupported = |m: String| KernelError::Invalid(format!("not supported yet: {m}"));
    match r {
        R::TooManyPieces { curve } => KernelError::TooLarge(format!("{} has more than 1024 joints between its pieces", label(curve))),
        R::NotEvaluated { curve } => invalid(format!("{} can't be evaluated", label(curve))),
        R::PointMoves { curve } => invalid(format!("{} is meant to be a point but moves", label(curve))),
        R::PointConditioned { curve } => invalid(format!("{} is a point: a continuity condition needs a curve", label(curve))),
        R::StrengthOutOfRange { curve, strength } => invalid(format!(
            "{}: the tangent strength must be a number from {MIN_TANGENT_STRENGTH} to {MAX_TANGENT_STRENGTH}, not {strength}",
            label(curve)
        )),
        R::NoLength { curve } => invalid(format!("{} has no length", label(curve))),
        R::Miss { a, b, gap, at, tol } => invalid(format!(
            "{} and {} don't meet: they pass {gap:.4} mm apart near ({:.3}, {:.3}, {:.3}) (the crossing tolerance is {tol} mm)",
            label(a),
            label(b),
            at[0],
            at[1],
            at[2]
        )),
        R::CrossTwice { a, b } => invalid(format!("{} and {} cross more than once", label(a), label(b))),
        R::NotFitted { what, off, joint } => {
            let field = matches!(what, Fitted::CrossTangent(_));
            let name = match what {
                Fitted::Curve(c) => label(c),
                Fitted::CrossTangent(c) => format!("the cross-boundary tangent along {}", label(c)),
            };
            let what = format!("{name} (off by {off:.2e} at the best fit)");
            unsupported(match (joint, field) {
                (Some((p, angle)), _) => format!(
                    "{what} can't be fitted closely enough; its curves meet at {} turning by {:.1}°: a curve with a sharp corner, or one that turns very sharply, can't be part of a boundary surface. To make it a corner of the surface, give the curves on either side of it as separate curves",
                    point_text(Vec3::new(p[0], p[1], p[2])),
                    angle.to_degrees()
                ),
                (None, false) => {
                    format!("{what} can't be fitted closely enough: a curve that turns very sharply can't be part of a boundary surface")
                }
                (None, true) => {
                    format!("{what} can't be fitted closely enough: the face beside that edge bends or twists too abruptly along it")
                }
            })
        }
        R::CrossedOutOfOrder { curve } => invalid(format!("{} is crossed out of order", label(curve))),
        R::TooManyCurves => KernelError::TooLarge(format!("more than {MAX_NETWORK_CURVES} curves in one direction")),
        R::ClosedBothWaysOneCurve { curve } => invalid(format!(
            "{} is the only curve in its direction: a surface closed both ways round, as a torus is, needs two closed curves or more in each",
            label(curve)
        )),
        R::PointOnRing { curve } => {
            invalid(format!("{} is a point: every curve of a surface closed both ways round, as a torus is, runs round it", label(curve)))
        }
        R::RingFolds { between: [a, b], at } => invalid(format!(
            "the surface closed both ways round these curves pinches or turns over on itself near {}, or comes too near it to tell: add a curve between {} and {}, where the gap between curves is widest",
            point_text(Vec3::new(at[0], at[1], at[2])),
            label(a),
            label(b)
        )),
        R::RingUndecided { between: [a, b] } => invalid(format!(
            "whether the surface closed both ways round these curves holds open everywhere couldn't be decided: checking it took more work than is allowed. A curve between {} and {}, where the gap between curves is widest, may help",
            label(a),
            label(b)
        )),
        R::RingCurvesMeet { a, b, at } => invalid(format!(
            "{} and {} meet near {}: the closed curves of one direction run side by side round a surface closed both ways, and it can't pass between two that meet; move one clear of the other, or leave it out",
            label(a),
            label(b),
            point_text(Vec3::new(at[0], at[1], at[2]))
        )),
        R::RingEitherWay { curve } => invalid(format!(
            "the curves don't tell which way round {} runs beside the others of its direction, and the surface closed both ways differs with it: add a third closed curve across them",
            label(curve)
        )),
        R::ClosedAndOpen { closed, open } => invalid(format!(
            "{} is closed and {} is open: the curves of one direction are all closed (rings round a tube) or all open",
            label(closed),
            label(open)
        )),
        R::ClosedConditioned { curve } if mirrored(curve) => {
            unsupported(format!("{} is closed: a mirror plane on a closed curve; set it to Position", label(curve)))
        }
        R::ClosedConditioned { curve } => {
            unsupported(format!("{} is closed: Tangent or Curvature continuity on a closed curve; set it to Position", label(curve)))
        }
        R::ConditionsBothWays => unsupported("continuity conditions on curves of both directions with fewer than two curves in one of them".into()),
        R::CreasedCorner { u: uc, v: vc, at, degrees } if mirrored(uc) || mirrored(vc) => invalid(format!(
            "{} and {} can't both be met where they cross, at {}: a surface square to the mirror plane there is {degrees:.2}° off the other curve's; set one of the two curves to Position",
            label(uc),
            label(vc),
            point_text(Vec3::from(at))
        )),
        R::CreasedCorner { u: uc, v: vc, at, degrees } => invalid(format!(
            "the faces along {} and {} meet at {degrees:.2}° where the two curves cross, at {}: no surface is tangent to both faces there; set one of the two curves to Position",
            label(uc),
            label(vc),
            point_text(Vec3::from(at))
        )),
        R::CornerBends { u: uc, v: vc, at, difference } => invalid(format!(
            "the faces along {} and {} bend differently where the two curves cross, at {}: their curvatures differ by up to {difference:.5} /mm there, and no surface has both; set one of the two curves to Tangent",
            label(uc),
            label(vc),
            point_text(Vec3::from(at))
        )),
        R::CornerNotFitted { u: uc, v: vc, off } => unsupported(format!(
            "the surface where {} and {} meet (off by {off:.2e} at the best fit) can't be fitted closely enough: their faces bend too differently there",
            label(uc),
            label(vc)
        )),
        R::TooFewCurves => invalid("a boundary surface needs two curves in one direction, or crossing curves".into()),
        R::OneCurve => invalid("a boundary surface needs two curves in one direction".into()),
        R::PointMisplaced => invalid("a point can stand for one side of the patch only, with curves running from it to the side across".into()),
        R::OutOfOrder { curve } => invalid(format!("{} crosses the other curves out of order (or two of them at one point)", label(curve))),
        R::MeetAtEnd { a, b } => invalid(format!(
            "{} and {} meet at an end the other curves don't reach, so a surface through the curves in turn would fold back past them there. Curves that meet end to end are the sides of a patch: give the two that share a corner (the surface spans to the side across), or cross them with curves of the other direction",
            label(a),
            label(b)
        )),
        R::PointInside { curve } => invalid(format!("{} lies inside the network: a point can only stand for a side", label(curve))),
        R::ConditionInside { curve } => invalid(format!("{} lies inside the network: continuity applies only to a boundary curve", label(curve))),
        R::MustStartOn { v: vc, u: uc } => invalid(format!("{} must start on {}: it crosses it partway along", label(vc), label(uc))),
        R::NoDirection { v: vc, u: uc } => invalid(format!("{} has no direction where it meets {}", label(vc), label(uc))),
        R::LeavesFace { v: vc, u: uc, degrees, .. } if mirrored(uc) => invalid(format!(
            "{} reaches the mirror plane of {} {degrees:.2}° off the direction a surface square to the plane has there: the curve must meet the plane at a right angle",
            label(vc),
            label(uc)
        )),
        R::LeavesFace { v: vc, u: uc, continuity, degrees } => invalid(format!(
            "{} meets the {} boundary {} at {degrees:.2}° to its face: it must leave the face tangent to it there",
            label(vc),
            if continuity == ops_net::Continuity::G2 { "G2" } else { "G1" },
            label(uc)
        )),
        R::LeansOffFace { curve, boundary, degrees, strength } => {
            let (c, b) = (label(curve), label(boundary));
            if mirrored(boundary) {
                return invalid(format!(
                    "{c} reaches the mirror plane of {b} {degrees:.2}° off the direction a surface square to the plane has there: make {c} meet the plane at a right angle, or set {b} to Position"
                ));
            }
            // Above 1 the strength scales the lean's slope error, so lowering it can be enough.
            let lower = if strength > 1.0 { format!(", lower the tangent strength of {b} from {strength} toward 1") } else { String::new() };
            invalid(format!(
                "{c} leaves the face of {b} at {degrees:.2}° where it meets it: make {c} tangent to the face there{lower}, or set {b} to Position"
            ))
        }
        R::TurnsBack { v: vc, u: uc } => invalid(format!("{} turns back over the face of {} where it meets it", label(vc), label(uc))),
        R::CurvatureOff { v: vc, u: uc, got, want } => invalid(format!(
            "{} meets the G2 boundary {} with a normal curvature of {got:.5} /mm where the face has {want:.5} /mm: it must follow the face's curvature there",
            label(vc),
            label(uc)
        )),
        R::TangentTurnsBack { curve } => invalid(format!("the surface's tangent across {} would turn back over its face", label(curve))),
        R::StrengthFolds { curve, strength, largest } => invalid(format!(
            "{}: a tangent strength of {strength} would fold the surface; try a lower strength, about {}",
            label(curve),
            below_in_tenths(largest)
        )),
        R::StrengthNotProved { curve, strength, largest } => invalid(format!(
            "{}: a tangent strength of {strength} could not be shown to keep the surface from folding; try a lower strength, about {}",
            label(curve),
            at_most_in_tenths(largest)
        )),
        R::FaceNotEvaluated { curve, at } => {
            invalid(format!("the face along {} can't be evaluated at ({:.3}, {:.3}, {:.3})", label(curve), at[0], at[1], at[2]))
        }
        R::FaceNoNormal { curve } => invalid(format!("the face along {} has no normal", label(curve))),
        R::AlongNormal { curve } => invalid(format!("{} runs along its face's normal", label(curve))),
        R::NoOutward { curve } => invalid(format!("the face along {} has no outward direction", label(curve))),
        R::CrossEndAndPartway => invalid("a curve crosses the others at the end of some and partway along others".into()),
        R::CrossOppositeEnds { curve } => invalid(format!(
            "{} crosses the other curves at opposite ends (the start of one, the end of another): a single crossing curve must meet them all at the same end or all partway along; add another crossing curve",
            label(curve)
        )),
        R::CrossOutOfOrder => invalid("the curves cross out of order".into()),
        R::SamePlace => invalid("two curves cross the others at the same place".into()),
        R::OnEachOther { a, b } => invalid(format!("{} and {} lie on each other", label(a), label(b))),
        R::Mirror { curve, problem } => describe_mirror(&label(curve), problem),
        // a failure of the kernel's fit, not of the input: still a failure, now with its reason
        R::FitFailed { what, failure } => {
            let fit = match what {
                Some(Fitted::Curve(c)) => format!("the fit of {}", label(c)),
                Some(Fitted::CrossTangent(c)) => format!("the fit of the cross-boundary tangent along {}", label(c)),
                None => "the fit of the surface through the curves".to_owned(),
            };
            KernelError::Failed(format!("boundary surface: {fit} failed: {failure}"))
        }
    }
}

/// The chain of `body`'s edges picked by the points `at`: each pick takes the whole edge the
/// user sees ([`crate::surfaces::picked_whole_chain`]), so a rim that a face's seam cuts in two
/// is one curve from a pick on either piece (#27910). Where the whole edges close on themselves
/// (a full rim, picked for a part of it) or do not chain, the pieces as picked
/// ([`crate::surfaces::picked_chain`]).
fn edge_chain(body: &Body, at: &[Vec3]) -> Result<crate::surfaces::Chain> {
    match crate::surfaces::picked_whole_chain(body, at) {
        Ok((chain, false)) => Ok(chain),
        _ => crate::surfaces::picked_chain(body, at).map(|(chain, _)| chain),
    }
}

/// One B-spline face through curves `u` (two or more; or one with a continuity condition, crossed
/// by `v`) and `v` (none: a loft through `u`; two each way and no more: a Coons patch; more: a
/// Gordon surface through the network). A surface body; its history has no operands (the face
/// and its edges are new). Refused, naming the curves: curves that miss each other (by more than
/// [`CROSS_TOLERANCE`]) or cross twice, curves out of order, a continuity condition on anything
/// but an open edge of a surface. Closed curves in one direction (sketch circles, closed chains
/// of edges) are rings round a tube: the surface is closed round them, its face on one seam edge
/// (the first curve across). Closed curves in both directions, two or more each, are a network
/// round a ring (a torus is one): the face is closed both ways, on two seam edges, the first curve
/// each way (#35149), facing out, with no open edge; one that pinches, turns over or is found to
/// pass through itself between its curves is refused, and so are two curves of a direction that
/// meet. A direction of closed and open curves, and continuity on a closed curve, are refused
/// (#34061). Conditions on curves of both directions
/// need two curves each way, and are refused where the two faces at a corner have no common
/// tangent plane or, with G2 on both, bend differently there (#40199).
pub fn boundary_surface(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<Body> {
    boundary_surface_noted(u, v).map(|made| made.body)
}

/// What the kernel says of a conditioned side, naming its curve by label.
fn side_note(n: SideNote, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> BoundaryNote {
    match n {
        SideNote::Eased { curve, strength } => BoundaryNote::Eased { label: label_of(curve, u, v), strength },
        SideNote::TurnsBack { curve } => BoundaryNote::TurnsBack { label: label_of(curve, u, v) },
    }
}

/// How the surface `made` (a boundary surface through `curve`, or the body it was joined into)
/// meets the faces beside `curve`'s edges, edge by edge along its chain and between the surface's
/// corners, which the edges may run past: the gap, the angle and
/// the curvature difference, measured as `inspect.continuity` measures a seam (#40199). `None` for
/// a curve that is no chain of edges, which has no face beside it.
pub fn boundary_side_seams(
    made: &Body,
    curve: &BoundaryCurve,
    samples: usize,
    tolerances: crate::ContinuityTolerances,
) -> Result<Option<crate::ContinuityReport>> {
    let CurveSource::Edges { body, at } = &curve.source else { return Ok(None) };
    body.require_brep("continuity")?;
    made.require_brep("continuity")?;
    crate::guard("continuity", || {
        let chain: Vec<usize> = edge_chain(body, at)?.into_iter().map(|(edge, _)| edge).collect();
        crate::continuity::seams_beside(body, &chain, made, samples, tolerances).map(Some)
    })
}

/// [`boundary_surface`] with what a caller may want to say of the surface that was built
/// ([`BoundaryNote`]): a side whose tangent was shortened because the full one turned the surface
/// back over itself, or one beside which it turns back whatever the length (#37172); and whether
/// it closes both ways round, which makes its body a surface still (the caller keeps it one).
pub fn boundary_surface_noted(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<BoundaryMade<Body>> {
    let open = |body: Body, notes: Vec<BoundaryNote>| BoundaryMade { body, notes, closed_both_ways: false };
    for c in u.iter().chain(v) {
        if let CurveSource::Edges { body, .. } = c.source.curve() {
            body.require_brep("boundary surface")?;
        }
    }
    {
        let mut corners: Vec<Vec3> = Vec::new();
        // Each curve as the network takes it, and the start of a chain of edges (where a ring's
        // edges begin and end).
        let mut to_net = |c: &BoundaryCurve| -> Result<(OpsCurve, Option<Vec3>)> {
            let order = net_order(c)?;
            let mirrored = c.source.is_mirrored();
            if mirrored && order != ops_net::Continuity::G0 {
                return Err(KernelError::Invalid(format!("{}: a curve in a mirror plane has no G1 or G2 of its own", c.label)));
            }
            if order != ops_net::Continuity::G0 && !matches!(c.source, CurveSource::Edges { .. }) {
                return Err(KernelError::Invalid(format!("{}: G1 and G2 apply only to a body's edges", c.label)));
            }
            if c.strength != 1.0 && order == ops_net::Continuity::G0 && !mirrored {
                return Err(KernelError::Invalid(format!("{}: a tangent strength applies only to a curve with G1 or G2", c.label)));
            }
            let (curve, start) = match c.source.curve() {
                CurveSource::Sketch { plane, segs } => {
                    if segs.is_empty() || segs.len() > MAX_CHAIN_CURVES {
                        return Err(KernelError::Invalid(format!("{} has no curves, or too many", c.label)));
                    }
                    let pieces: Vec<_> = sketch_pieces(&c.label, plane, segs)?.into_iter().map(|curve| (curve, crate::freeform::INTERVAL)).collect();
                    if pieces.is_empty() {
                        return Err(KernelError::Invalid(format!("{} has no length", c.label)));
                    }
                    (OpsCurve::Sketch(pieces), None)
                }
                CurveSource::Points(pts) => (OpsCurve::Points(pts.iter().map(|p| [p.x, p.y, p.z]).collect()), None),
                CurveSource::Path(path) => (OpsCurve::Points(crate::point_path_points(path).iter().map(|p| [p.x, p.y, p.z]).collect()), None),
                CurveSource::ExactPath(path) => (OpsCurve::Sketch(path_pieces(path)?), None),
                CurveSource::Point(p) => {
                    if !p.is_finite() {
                        return Err(KernelError::Invalid(format!("{} is not a finite point", c.label)));
                    }
                    (OpsCurve::Point([p.x, p.y, p.z]), None)
                }
                CurveSource::Edges { body, at } => {
                    if at.is_empty() || at.len() > MAX_EDGE_PICKS || at.iter().any(|p| !p.is_finite()) {
                        return Err(KernelError::Invalid(format!("{}: pick 1 to {MAX_EDGE_PICKS} points on its edges", c.label)));
                    }
                    let chain = edge_chain(body, at)?;
                    // The chain's inner vertices: the face's sides are split there, so that a
                    // join shares the body's edges one for one. Its start too where the network
                    // takes it as a ring round a tube (below): the surface's seam need not be
                    // there.
                    let r = body.record();
                    let starts: Vec<Vec3> = chain
                        .iter()
                        .filter_map(|&(e, forward)| r.edges.get(e).and_then(|x| r.vertices.get(x.vertices[if forward { 0 } else { 1 }] as usize)))
                        .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))
                        .collect();
                    corners.extend(starts.iter().skip(1));
                    let chain_start = starts.first().copied();
                    let mut pieces = Vec::with_capacity(chain.len());
                    for &(e, forward) in &chain {
                        let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid(format!("{}: an edge reference", c.label)))?;
                        let [t0, t1] = edge.interval;
                        let beside = match order {
                            ops_net::Continuity::G0 => None,
                            _ => Some(beside(&c.label, r, e, forward)?),
                        };
                        pieces.push(EdgePiece { curve: edge.parameters().clone(), interval: if forward { [t0, t1] } else { [t1, t0] }, beside });
                    }
                    (OpsCurve::Edges { pieces, continuity: order, strength: c.strength }, chain_start)
                }
                CurveSource::Mirrored { .. } => return Err(KernelError::Internal("boundary surface: a mirrored curve names none".into())),
            };
            let CurveSource::Mirrored { plane, .. } = &c.source else { return Ok((curve, start)) };
            let plane = plane.map(curve_plane);
            Ok((OpsCurve::Mirrored { curve: Box::new(curve), plane, strength: c.strength }, start))
        };
        let (nu, starts_u): (Vec<OpsCurve>, Vec<Option<Vec3>>) = u.iter().map(&mut to_net).collect::<Result<Vec<_>>>()?.into_iter().unzip();
        let (nv, starts_v): (Vec<OpsCurve>, Vec<Option<Vec3>>) = v.iter().map(&mut to_net).collect::<Result<Vec<_>>>()?.into_iter().unzip();
        let (record, placed, notes) = ops_net::boundary_surface_noted(&nu, &nv, CROSS_TOLERANCE, FIT_TOLERANCE).map_err(|e| ops_error(e, u, v))?;
        let notes: Vec<BoundaryNote> = notes.into_iter().map(|n| side_note(n, u, v)).collect();
        let surface = nurbs_of(&record)?;
        // The sides are the curves the kernel placed there, and whether the surface is a tube
        // (its u-curves rings, closed round in u, its seam the first curve across), or a ring
        // (closed round both ways, its two seams the first curve each way), is the
        // kernel's word too: the kernel orders the curves (the end rings of a tube need not be
        // the first and last given) and decides which are rings, so the sides proved here are
        // the ones the face has.
        let side_curve = |id: CurveId| curve_of(id, u, v).ok_or_else(|| KernelError::Internal("boundary surface: a side names no curve".into()));
        let ends = placed.u_ends.map(side_curve);
        let [low, high] = ends;
        let (low, high) = (low?, high?);
        let [closed_u, closed_v] = placed.closed;
        if closed_u {
            let (along, across) = if placed.u_ends[0].family == Family::V { (&starts_v, &starts_u) } else { (&starts_u, &starts_v) };
            corners.extend(along.iter().flatten());
            if closed_v {
                corners.extend(across.iter().flatten());
            }
        }
        let closed = match placed.closed {
            [false, _] => Closed::Open,
            [true, false] => Closed::Tube([low, high].map(|c| matches!(c.source.curve(), CurveSource::Point(_)))),
            [true, true] => Closed::Ring,
        };
        // The surface is fitted to its curves (a non-rational surface cannot hold an arc
        // exactly), so each side's edges carry the proved distance of its input curve from the
        // surface as their tolerance: the B-rep states the construction's real error, and a
        // body built on the same curve is sewn to it within that tolerance.
        let (made, tolerance) = face_of(&surface, &corners, &[], closed)?;
        // The kernel shows a ring has a normal everywhere; two parts of it can still pass through
        // each other, as a section that crosses itself makes them.
        if closed == Closed::Ring
            && let Some(at) = self_crossing(&made)?
        {
            return Err(KernelError::Invalid(format!(
                "the surface closed both ways round these curves passes through itself near {}",
                point_text(at)
            )));
        }
        // The sides: the first and last curves each way; on a tube, its two end rings and its
        // seam (the other curves across and rings lie inside it); on a ring, its two seams.
        let mut sides: Vec<(&BoundaryCurve, bool)> = vec![(low, closed_u), (high, closed_u)];
        for id in placed.v_ends.into_iter().flatten() {
            sides.push((side_curve(id)?, closed_v));
        }
        let mut boundary: Vec<&BoundaryCurve> = Vec::new();
        let mut rings: Vec<bool> = Vec::new();
        for (c, ring) in sides {
            if !boundary.iter().any(|b| std::ptr::eq(*b, c)) {
                boundary.push(c);
                rings.push(ring);
            }
        }
        // Where two sides meet tangent to each other the patch has a flat corner (see
        // [`flat_corner_refusal`]). The surface of a loop of one sketch's curves is that sketch's
        // plane, whatever the corners: the face is the plane bounded by the loop, exact. Any
        // other loop with such a corner has no surface here.
        let flat = made.smlib()?.face_flat_corners(0).map_err(|e| crate::smlib_error("SMLib flat corners", e))?;
        if let Some(&[x, y, z]) = flat.first() {
            if let Some(face) = flat_loop(u.len() + v.len(), &boundary)? {
                // a plane, made without the network's tangents: nothing to say of them
                return Ok(open(face, Vec::new()));
            }
            return Err(flat_corner_refusal(Vec3::new(x, y, z), &boundary)?);
        }
        // At a corner that opens past 180° (or beside a side that bends far into the loop) the
        // blend between opposite sides runs out of the loop and folds back over itself: its area
        // is too large, and the curves are measured to the wrong sheet of it. A loop of one
        // sketch's curves is the flat face there too (#38273). Where that can't be made, the
        // blend stays.
        if let Some(turned) = folded_flat(&surface, &boundary)
            && let Ok(Some(face)) = flat_loop(u.len() + v.len(), &boundary)
        {
            // the side the blend shows the most of, so a wall still grows the same way
            let face = if turned { crate::surfaces::reverse_faces(&face, &[])? } else { face };
            return Ok(open(face, Vec::new()));
        }
        // (a record's tolerance is twice SMLib's: the import halves it into the zone tolerance
        // the validity check holds a gap to)
        let zone = tolerance / 2.0;
        let mut inputs: Vec<(Option<[Vec3; 2]>, f64)> = Vec::new();
        for (c, ring) in boundary.into_iter().zip(rings) {
            let scale = if ring { zone.max(default_tolerance(surface.reach()) / 2.0) } else { zone };
            if let Some((mut ends, mut gap)) = input_gap(c, &made, scale, ring)? {
                if closed_u {
                    // A line across that runs past the end rings is measured whole above: only the
                    // part between them is the seam (#40425), whose edge takes that part's distance.
                    if gap > CROSS_TOLERANCE
                        && let Some(past) = ends
                        && let Some(border) = border_gap(c, &made, scale, past)?
                    {
                        gap = border;
                        ends = seam_ends(&surface);
                    }
                    within_crossing(&c.label, gap)?;
                }
                // A curve that runs past the surface's corners is measured whole above, and no side
                // takes that number (its ends are no corners): only the part between the corners
                // borders the surface, and says whether it was built closely enough (#39729).
                let mut needed = 2.0 * gap;
                if needed > MAX_TOLERANCE
                    && let Some(ends) = ends
                    && let Some(border) = border_gap(c, &made, scale, ends)?
                {
                    needed = 2.0 * border;
                }
                within_tolerance_limit(c, needed, u.iter().chain(v).any(|c| c.continuity != Continuity::G0 || c.source.is_mirrored()))?;
                inputs.push((ends, 2.0 * gap));
            }
        }
        if inputs.iter().all(|(_, needed)| *needed <= tolerance) {
            return Ok(BoundaryMade { body: made, notes, closed_both_ways: closed == Closed::Ring });
        }
        let (body, _) = face_of(&surface, &corners, &inputs, closed)?;
        Ok(BoundaryMade { body, notes, closed_both_ways: closed == Closed::Ring })
    }
}

/// The curves of the sketch segments `segs` of the curve `label` on `plane`, each on
/// [`crate::freeform::INTERVAL`]: the pieces both the network and the proof of the face's sides
/// take. A segment of no length adds nothing to the chain: it is left out, as the chain measured
/// by length always passed over it. A segment the curve maker refuses is refused naming `label`.
fn sketch_pieces(label: &str, plane: &Plane, segs: &[Seg2]) -> Result<Vec<solidcore_record::brep::Curve>> {
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("{label}: {why}")),
        other => other,
    };
    segs.iter().filter(|s| s.length() != 0.0).map(|s| crate::freeform::segment(plane, s).map(|(curve, _)| curve).map_err(named)).collect()
}

/// The curves the 3D sketch path `path` is made of, each on its interval, in the path's order: a
/// drawn spline's spans (cubics), an arc as its circle, any other exact curve as itself, and a
/// polyline's lines. A span is one curve however many points [`crate::point_path_points`] gives it
/// ([`solidcraft_geom::catmull_rom::SPAN_SAMPLES`] for a drawn spline's): the proof of a side
/// runs once a curve ([`input_gap`]), and a proof costs the same for a short line as for a whole
/// span (#26358). A curve of no length is left out: it bounds nothing, as a line between two
/// equal points bounds nothing.
fn path_pieces(path: &PointPath) -> Result<Vec<(solidcore_record::brep::Curve, [f64; 2])>> {
    let mut out = Vec::new();
    for seg in crate::point_path::path_segs(path)? {
        if seg.length().is_some_and(|l| l <= 0.0) {
            continue;
        }
        out.push(match seg {
            // from `a`, `angle` about `axis`: a turn the other way is a turn about the axis reversed
            PathSeg::Arc { a, center, axis, angle } => {
                let (normal, sweep) = if angle < 0.0 { (-axis, -angle) } else { (axis, angle) };
                crate::backend::datum::arc_curve(center, normal, a.dist(center), a, sweep)?
            }
            seg => crate::point_path::record_curve(&seg)?,
        });
    }
    Ok(out)
}

/// Adapt the guide only at planar supports, as existing saved lofts request.
pub fn adapt_boundary_guide(path: &PointPath, sections: &[BoundaryCurve<'_>]) -> Result<PointPath> {
    aligned_guide(path, sections, None)
}

/// Match guide derivatives at the selected sections, ordered from first to last section,
/// even if the guide curve itself runs in the opposite direction.
pub fn align_boundary_guide(path: &PointPath, sections: &[BoundaryCurve<'_>], selected: [bool; 2]) -> Result<PointPath> {
    let cropped = if selected.contains(&true) { crop_straight_guide(path, sections)? } else { None };
    aligned_guide(cropped.as_ref().unwrap_or(path), sections, Some(selected))
}

/// A straight rail can continue past a section. Keep only the part between the
/// two outside sections when each of their edge chains gives a single crossing.
fn crop_straight_guide(path: &PointPath, sections: &[BoundaryCurve<'_>]) -> Result<Option<PointPath>> {
    let segments = crate::point_path::path_segs(path)?;
    let [seg] = segments.as_slice() else { return Ok(None) };
    let (curve, _) = crate::point_path::record_curve(seg)?;
    if !matches!(curve, solidcore_record::brep::Curve::Line { .. }) {
        return Ok(None);
    }
    let (a, b) = (seg.start(), seg.end());
    let Some(line) = StraightGuide::new(a, b) else { return Ok(None) };
    let Some(first) = sections.first() else { return Ok(None) };
    let Some(last) = sections.last() else { return Ok(None) };
    let crossing = |section: &BoundaryCurve<'_>| -> Result<Option<Vec3>> {
        let CurveSource::Edges { body, at } = &section.source else { return Ok(None) };
        let (chain, _) = crate::surfaces::picked_chain(body, at)?;
        let form = body.ops_body_result("loft guide", || KernelError::Invalid("a mesh has no loft section edges".into()))?;
        let (ops, order) = &*form;
        let mut point: Option<Vec3> = None;
        for (index, _) in chain {
            let hit = ops.closest_to_segment(order, &[], &[index], a.into(), b.into()).map_err(|e| crate::body::ops_failure("loft guide", e))?;
            let Some(hit) = hit.filter(|hit| hit.distance <= CROSS_TOLERANCE) else { continue };
            let Some(edge) = body.record().edges.get(index) else { continue };
            // A rail running along an edge has no unique crossing.
            let param = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, hit.to, CROSS_TOLERANCE).ok().flatten();
            let Some(tangent) = param.and_then(|hit| ExactCurve::read(edge.parameters()).ok()?.derivs(hit.parameter).map(|(_, tangent)| tangent))
            else {
                return Ok(None);
            };
            if !line.crosses(tangent) {
                return Ok(None);
            }
            let at = Vec3::from(hit.from);
            if point.is_some_and(|p| p.dist(at) > CROSS_TOLERANCE) {
                return Ok(None);
            }
            point = Some(at);
        }
        Ok(point)
    };
    let (Some(first), Some(last)) = (crossing(first)?, crossing(last)?) else { return Ok(None) };
    if first.dist(last) <= CROSS_TOLERANCE {
        return Ok(None);
    }
    let (from, to) = line.ordered(first, last);
    if from.dist(a) <= CROSS_TOLERANCE && to.dist(b) <= CROSS_TOLERANCE {
        return Ok(None);
    }
    Ok(Some(PointPath { pieces: vec![crate::PointPiece::Spans(vec![PathSeg::Line { a: from, b: to }])] }))
}

fn aligned_guide(path: &PointPath, sections: &[BoundaryCurve<'_>], selected: Option<[bool; 2]>) -> Result<PointPath> {
    use solidcore_record::brep::Curve;
    let segments = crate::point_path::path_segs(path)?;
    let [seg] = segments.as_slice() else {
        return Err(KernelError::Invalid("guide adaptation needs one polynomial spline span".into()));
    };
    let ends = [seg.start(), seg.end()];
    let pieces = path_pieces(path)?;
    let [(curve, interval)] = pieces.as_slice() else {
        return Err(KernelError::Invalid("guide adaptation needs one polynomial spline span".into()));
    };
    let mut support = [None; 2];
    let last = sections.len().saturating_sub(1);
    for (i, section) in sections.iter().enumerate() {
        let enabled = selected.is_none_or(|[first, end]| (i == 0 && first) || (i == last && end));
        if !enabled || section.continuity == Continuity::G0 {
            continue;
        }
        let CurveSource::Edges { body, at } = &section.source else { continue };
        let (chain, _) = crate::surfaces::picked_chain(body, at)?;
        let record = body.record();
        let mut met = false;
        for (index, forward) in chain {
            let Some([use_]) = record.edges.get(index).map(|edge| edge.uses.as_slice()) else { continue };
            let plane = body.planar_face(use_.face as usize);
            if selected.is_none() && plane.is_none() {
                continue;
            }
            for (stop, p) in ends.into_iter().enumerate() {
                if plane.is_some_and(|pl| pl.height(p).abs() > CROSS_TOLERANCE)
                    || !body.closest_to_point(&[], &[index], p.into())?.is_some_and(|on| on.distance <= CROSS_TOLERANCE)
                {
                    continue;
                }
                let match_curvature = section.continuity == Continuity::G2;
                let end = if let Some(pl) = plane {
                    GuideEnd { point: p, normal: guide::plane_normal(pl.x, pl.y), curvature: match_curvature.then_some(0.0) }
                } else {
                    let fail = || KernelError::Invalid(format!("{}: could not align the guide to the support face", section.label));
                    let beside = beside(&section.label, record, index, forward)?;
                    let surface = solidcore_ops::eval_surface::ExactSurface::new(&beside.surface).map_err(|_| fail())?;
                    let uv = surface.project(p, None, CROSS_TOLERANCE).ok_or_else(fail)?;
                    let (_, su, sv) = surface.derivs(uv[0], uv[1]).ok_or_else(fail)?;
                    let normal = guide::unit_normal(su, sv).ok_or_else(fail)?;
                    let curvature = if match_curvature {
                        let rail = ExactCurve::read(curve).map_err(|_| fail())?;
                        let (_, tangent) = rail.derivs(interval[stop]).ok_or_else(fail)?;
                        let direction = guide::tangent_direction(tangent, normal).ok_or_else(fail)?;
                        Some(crate::fill::normal_curvature(&surface, uv, normal, direction)?)
                    } else {
                        None
                    };
                    GuideEnd { point: p, normal, curvature }
                };
                support[stop] = Some(end);
                met = true;
            }
        }
        if selected.is_some() && !met {
            return Err(KernelError::Invalid(format!("{}: the guide must end on its support edge to align to the surface", section.label)));
        }
    }
    if support.iter().all(Option::is_none) {
        return Ok(path.clone());
    }
    let spline = as_spline(curve.clone(), *interval).ok_or_else(guide_spline_error)?;
    let mut middle = polynomial_guide(spline)?;
    // A tangent line has no second control to compare against the requested curvature.
    // Elevation preserves the line and gives each end independent derivative controls.
    if support.iter().flatten().any(|end| end.curvature.is_some()) {
        middle = elevate_guide(middle)?;
    }
    let Curve::Spline { points, .. } = &middle else { return Err(guide_spline_error()) };
    let [start, end] = interval;
    let [first, last] = support;
    let needs_alignment = |support: GuideEnd, reversed| {
        let mut aligned = points.clone();
        align_guide_controls(&mut aligned, support, reversed);
        aligned.iter().zip(points).any(|(a, b)| Vec3::from(*a).dist(Vec3::from(*b)) > 1e-10)
    };
    // These are fractions of the original spline parameter, not of its arc length.
    const END_FRACTION: f64 = 0.2;
    let split = |curve: &Curve, t| solidcore_ops::curve_knots::split_at(curve, t).map_err(|e| KernelError::Invalid(format!("guide adaptation: {e}")));
    let first = first.filter(|&support| needs_alignment(support, false));
    let last = last.filter(|&support| needs_alignment(support, true));
    if first.is_none() && last.is_none() {
        return Ok(path.clone());
    }
    let mut spans = Vec::with_capacity(3);
    if let Some(support) = first {
        let (head, rest) = split(&middle, start + (end - start) * END_FRACTION)?;
        spans.push(adapt_guide_span(head, support, false)?);
        middle = rest;
    }
    let tail = if let Some(support) = last {
        let (rest, tail) = split(&middle, end - (end - start) * END_FRACTION)?;
        middle = rest;
        Some(adapt_guide_span(tail, support, true)?)
    } else {
        None
    };
    spans.push(guide_bezier(middle)?);
    spans.extend(tail);
    Ok(PointPath { pieces: vec![crate::PointPiece::Spans(spans)] })
}

fn guide_spline_error() -> KernelError {
    KernelError::Invalid("guide adaptation needs a non-rational spline".into())
}

/// A common homogeneous weight cancels exactly. Unequal weights change the curve.
fn polynomial_guide(curve: solidcore_record::brep::Curve) -> Result<solidcore_record::brep::Curve> {
    use solidcore_record::brep::Curve;
    match curve {
        Curve::Spline { .. } => Ok(curve),
        Curve::RationalSpline { knots, homogeneous } => {
            let w = homogeneous.first().ok_or_else(guide_spline_error)?[3];
            if !w.is_finite() || w == 0.0 || homogeneous.iter().any(|p| p[3] != w) {
                return Err(guide_spline_error());
            }
            let points = homogeneous.into_iter().map(|[x, y, z, _]| [x / w, y / w, z / w]).collect::<Vec<_>>();
            if points.iter().flatten().any(|v| !v.is_finite()) {
                return Err(guide_spline_error());
            }
            Ok(Curve::Spline { knots, points })
        }
        _ => Err(guide_spline_error()),
    }
}

fn elevate_guide(curve: solidcore_record::brep::Curve) -> Result<solidcore_record::brep::Curve> {
    let curve = polynomial_guide(curve)?;
    let solidcore_record::brep::Curve::Spline { points, .. } = &curve else { return Err(guide_spline_error()) };
    if points.len() >= 6 {
        return Ok(curve);
    }
    let (elevated, _) = solidcore_ops::curve_knots::set_degree(&curve, 5, 0.0).map_err(|e| KernelError::Invalid(format!("guide adaptation: {e}")))?;
    polynomial_guide(elevated)
}

fn adapt_guide_span(curve: solidcore_record::brep::Curve, support: GuideEnd, reversed: bool) -> Result<PathSeg> {
    let mut elevated = elevate_guide(curve)?;
    let solidcore_record::brep::Curve::Spline { points, .. } = &mut elevated else { return Err(guide_spline_error()) };
    align_guide_controls(points, support, reversed);
    guide_bezier(elevated)
}

fn guide_bezier(curve: solidcore_record::brep::Curve) -> Result<PathSeg> {
    let solidcore_record::brep::Curve::Spline { points, .. } = polynomial_guide(curve)? else {
        return Err(guide_spline_error());
    };
    let controls = points.into_iter().map(|p| HPoint::weighted(Vec3::from(p), 1.0)).collect::<Vec<_>>();
    crate::SpaceBezier::new(&controls)
        .map(PathSeg::Bezier)
        .ok_or_else(|| KernelError::Invalid("guide adaptation could not build the spline span".into()))
}

/// The record curve `c` as a spline on its own parameter over `interval` (a line as a degree-1
/// spline whose knots span `interval`, its parameter as the line's: `start + t * (end - start)`,
/// which an edge's interval need not keep inside `[0, 1]`); `None` for a curve with no spline form
/// here.
fn as_spline(c: solidcore_record::brep::Curve, [t0, t1]: [f64; 2]) -> Option<solidcore_record::brep::Curve> {
    use solidcore_record::brep::Curve as C;
    match c {
        C::Line { start, end } => {
            let at = |t: f64| std::array::from_fn(|i| start[i] + t * (end[i] - start[i]));
            Some(C::Spline { knots: vec![t0, t0, t1, t1], points: vec![at(t0), at(t1)] })
        }
        // a circle or ellipse has the exact rational form the kernel gives it where it is bounded
        C::Spline { .. } | C::RationalSpline { .. } | C::Circle { .. } | C::Ellipse { .. } => Some(c),
        _ => None,
    }
}

/// The exact curves `c` is made of, each a spline over its interval; `None` only for a point (it has
/// no edge to bound). A side with a curve that has no spline form (its gap cannot be enclosed),
/// or with no curve at all, is refused by name.
fn input_curves(c: &BoundaryCurve) -> Result<Option<Vec<(solidcore_record::brep::Curve, [f64; 2])>>> {
    let mut out = Vec::new();
    match c.source.curve() {
        CurveSource::Sketch { plane, segs } => {
            for curve in sketch_pieces(&c.label, plane, segs)? {
                let Some(curve) = as_spline(curve, crate::freeform::INTERVAL) else {
                    return Err(unproved(&c.label, "a curve has no spline form"));
                };
                out.push((curve, crate::freeform::INTERVAL));
            }
        }
        CurveSource::Points(pts) => {
            for w in pts.windows(2) {
                if w[0].dist(w[1]) > 0.0 {
                    let line = solidcore_record::brep::Curve::Line { start: [w[0].x, w[0].y, w[0].z], end: [w[1].x, w[1].y, w[1].z] };
                    let Some(curve) = as_spline(line, [0.0, 1.0]) else {
                        return Err(unproved(&c.label, "a curve has no spline form"));
                    };
                    out.push((curve, [0.0, 1.0]));
                }
            }
        }
        CurveSource::Path(path) | CurveSource::ExactPath(path) => {
            for (curve, interval) in path_pieces(path)? {
                let Some(curve) = as_spline(curve, interval) else {
                    return Err(unproved(&c.label, "a curve has no spline form"));
                };
                out.push((curve, interval));
            }
        }
        CurveSource::Edges { body, at } => {
            let chain = edge_chain(body, at)?;
            let r = body.record();
            for (e, _) in chain {
                let Some(edge) = r.edges.get(e) else {
                    return Err(unproved(&c.label, "an edge reference"));
                };
                let Some(curve) = as_spline(edge.parameters().clone(), edge.interval) else {
                    return Err(unproved(&c.label, "a curve has no spline form"));
                };
                out.push((curve, edge.interval));
            }
        }
        CurveSource::Point(_) | CurveSource::Mirrored { .. } => return Ok(None),
    }
    if out.is_empty() {
        return Err(unproved(&c.label, "no curve"));
    }
    Ok(Some(out))
}

/// The ends of the boundary curve `c` (the ends of its pieces that no other piece shares) and the
/// proved distance of all of it from the face of `made`; `None` for a point, an error (naming the
/// side) when the distance is not enclosed; the ends are `None` for a `ring` (an end ring of a
/// tube, as the kernel placed it, whose ends are one vertex). A hundredth of `zone` is the scale
/// below which a tighter bound changes nothing: the edges' own zone tolerance for a side with two
/// ends, and for a ring the one an open face of the tube's size has ([`NurbsSurface::reach`]: a
/// tube's four corners all lie on its seam, and so say how long it is, not how wide). Held to the
/// seam's length alone, a ring 48 times wider in radius than the tube is long (or past a radius of
/// 480 for one shorter than 10) needed more pieces than the kernel's bound takes, and came back
/// with the bound of the pieces it stopped at, 2.3e-4 of the radius (#35147 review).
fn input_gap(c: &BoundaryCurve, made: &Body, zone: f64, ring: bool) -> Result<Option<(Option<[Vec3; 2]>, f64)>> {
    let Some(curves) = input_curves(c)? else {
        return Ok(None);
    };
    let smlib = made.smlib()?;
    let ends = if ring { Vec::new() } else { free_ends(&c.label, &curves)? };
    // An end ring is proved in pieces between the face's vertices on it: the seam vertex at its
    // end lies on it, and across the seam its nearest points on the face jump from one end of
    // the face's parameters to the other. However near the cut comes to the seam, the kernel
    // reads each piece on one side of it, so one that runs a hair past it is bounded by that
    // hair more, not by the tube's width ([`RING_PROOF_MARGIN`]).
    let vertices: Vec<Vec3> =
        if ring { made.record().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect() } else { Vec::new() };
    let mut gap = 0.0_f64;
    for (curve, interval) in &curves {
        let mut cuts = vec![interval[0]];
        if !vertices.is_empty() {
            let eval = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("boundary surface: {e}")))?;
            cuts.extend(cuts_on(&eval, *interval, &vertices, RING_PROOF_MARGIN, true).into_iter().map(|(t, _)| t));
        }
        cuts.push(interval[1]);
        for w in cuts.windows(2) {
            if let [a, z] = w {
                gap = gap.max(piece_gap(&c.label, &smlib, curve, [*a, *z], zone)?);
            }
        }
    }
    if ring {
        // a side whose two ends are one vertex
        return Ok(Some((None, gap)));
    }
    match ends.as_slice() {
        [a, z] => Ok(Some((Some([*a, *z]), gap))),
        _ => Err(unproved(&c.label, "its ends")),
    }
}

/// The proved distance of the piece of `curve` over `interval`, of the side `label`, from the face
/// of `smlib`; an error naming the side when it is not enclosed. `zone` as [`input_gap`] takes it.
fn piece_gap(label: &str, smlib: &solidcraft_smlib::Brep, curve: &solidcore_record::brep::Curve, interval: [f64; 2], zone: f64) -> Result<f64> {
    let fail = |e| crate::smlib_error("SMLib curve/face gap", e);
    let mut bound = smlib.curve_face_gap_bound(curve, interval, 0, 1e-2 * zone).map_err(fail)?;
    // A face that turns back over its own side (a tangent's overshoot) draws the nearest points
    // off that side, and the bound over them is far past the gap: a side it would refuse is
    // measured along the face's side itself.
    if bound.is_none_or(|g| 2.0 * g > MAX_TOLERANCE)
        && let Some(side) = smlib.curve_face_side_gap_bound(curve, interval, 0, 1e-2 * zone).map_err(fail)?
    {
        bound = Some(bound.map_or(side, |g| g.min(side)));
    }
    proved_or_refused(label, bound)
}

/// The proved distance from the face of `made` of the part of the boundary curve `c` that borders
/// it, for a curve that runs past the face's corners (#39729): from the first of the face's
/// vertices on the curve to the last. `None` where both of the curve's `ends` are vertices of the
/// face, or where fewer than two vertices lie on the curve: all of it is the side then
/// ([`input_gap`]).
fn border_gap(c: &BoundaryCurve, made: &Body, zone: f64, ends: [Vec3; 2]) -> Result<Option<f64>> {
    let vertices: Vec<Vec3> = made.record().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect();
    if ends.iter().all(|e| vertices.iter().any(|v| v.dist(*e) <= CROSS_TOLERANCE)) {
        return Ok(None);
    }
    let Some(curves) = input_curves(c)? else {
        return Ok(None);
    };
    let Some(part) = between_vertices(&c.label, &curves, &vertices)? else {
        return Ok(None);
    };
    let smlib = made.smlib()?;
    let mut gap = 0.0_f64;
    for (curve, interval) in part {
        gap = gap.max(piece_gap(&c.label, &smlib, curve, interval, zone)?);
    }
    Ok(Some(gap))
}

/// The ends of a tube's seam: the first and last points of the surface's first column.
fn seam_ends(s: &NurbsSurface) -> Option<[Vec3; 2]> {
    let last = s.count()[1].checked_sub(1)?;
    Some([s.point(0, 0).project()?, s.point(0, last).project()?])
}

/// The pieces of `curves` (the boundary curve `label`, its pieces end to end, each drawn either way
/// round) from the first of `vertices` on it to the last, the pieces they lie on cut there; `None`
/// with fewer than two places on it. A vertex is on the curve within twice [`CROSS_TOLERANCE`]:
/// curves that miss each other by that much still cross, and the surface is fitted beside them.
fn between_vertices<'c>(
    label: &str,
    curves: &'c [(solidcore_record::brep::Curve, [f64; 2])],
    vertices: &[Vec3],
) -> Result<Option<Vec<(&'c solidcore_record::brep::Curve, [f64; 2])>>> {
    let mut evals = Vec::with_capacity(curves.len());
    let mut tips = Vec::with_capacity(curves.len());
    for (curve, [t0, t1]) in curves {
        let eval = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("boundary surface: {e}")))?;
        let tip = |t: f64| eval.point(t).ok_or_else(|| unproved(label, "an end is not evaluated"));
        tips.push([tip(*t0)?, tip(*t1)?]);
        evals.push(eval);
    }
    // whether the curve runs piece `i` from its last parameter to its first: the end it shares
    // with the piece after it (the last piece: with the one before it) says so
    let backwards = |i: usize| {
        let Some([a, z]) = tips.get(i) else { return false };
        let to = |p: &Vec3, [q, r]: &[Vec3; 2]| p.dist(*q).min(p.dist(*r));
        match (tips.get(i + 1), i.checked_sub(1).and_then(|k| tips.get(k))) {
            (Some(next), _) => to(a, next) < to(z, next),
            (None, Some(before)) => to(z, before) < to(a, before),
            (None, None) => false,
        }
    };
    // Where each vertex lies along the curve: the number of its piece and the share of it before.
    let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in vertices {
        let mut nearest = (2.0 * CROSS_TOLERANCE, None);
        for (i, (eval, (_, [t0, t1]))) in evals.iter().zip(curves).enumerate() {
            let d = |t: f64| eval.point(t).map_or(f64::INFINITY, |q| q.dist(*p));
            let t = nearest_parameter(d, [*t0, *t1]);
            if d(t) <= nearest.0 {
                let share = (t - t0) / (t1 - t0);
                nearest = (d(t), Some(i as f64 + if backwards(i) { 1.0 - share } else { share }));
            }
        }
        if let Some(at) = nearest.1 {
            first = first.min(at);
            last = last.max(at);
        }
    }
    let mut part = Vec::new();
    for (i, (curve, [t0, t1])) in curves.iter().enumerate() {
        let share = |at: f64| (at - i as f64).clamp(0.0, 1.0);
        let (mut a, mut z) = (share(first), share(last));
        if backwards(i) {
            (a, z) = (1.0 - z, 1.0 - a);
        }
        // a sliver left beside a joint is no piece to prove: the piece it runs on into is
        if z - a > SIDE_CUT_MARGIN {
            part.push((curve, [t0 + a * (t1 - t0), t0 + z * (t1 - t0)]));
        }
    }
    Ok((!part.is_empty()).then_some(part))
}

/// The parameter in `[t0, t1]` where the distance `d` is least: golden-section search beside the
/// nearest of 256 samples, or the end itself where that is as near.
pub(crate) fn nearest_parameter(d: impl Fn(f64) -> f64, [t0, t1]: [f64; 2]) -> f64 {
    const SAMPLES: usize = 256;
    let at = |i: usize| t0 + (t1 - t0) * i as f64 / SAMPLES as f64;
    let i = (0..=SAMPLES).min_by(|a, b| d(at(*a)).total_cmp(&d(at(*b)))).unwrap_or(0);
    let t = golden_section(&d, at(i.saturating_sub(1)), at((i + 1).min(SAMPLES)));
    if d(at(i)) <= d(t) { at(i) } else { t }
}

/// The parameter between `lo` and `hi` where `d`, falling and then rising there, is least.
fn golden_section(d: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> f64 {
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if d(x) < d(y) {
            hi = y;
        } else {
            lo = x;
        }
    }
    0.5 * (lo + hi)
}

/// The ends of the pieces `curves` of the boundary curve `label` that no other piece shares.
fn free_ends(label: &str, curves: &[(solidcore_record::brep::Curve, [f64; 2])]) -> Result<Vec<Vec3>> {
    let mut ends: Vec<Vec3> = Vec::new();
    for (curve, interval) in curves {
        let eval = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("boundary surface: {e}")))?;
        for t in *interval {
            let p = eval.point(t).ok_or_else(|| unproved(label, "an end is not evaluated"))?;
            // a piece's end another piece starts or ends at is inside the chain
            match ends.iter().position(|q| q.dist(p) <= CROSS_TOLERANCE) {
                Some(i) => {
                    ends.swap_remove(i);
                }
                None => ends.push(p),
            }
        }
    }
    Ok(ends)
}

/// The refusal of a boundary surface whose face has a flat corner at `corner`: a corner where the
/// surface's u and v directions are parallel, as they must be where two of its sides meet tangent
/// to each other (a circle cut into four arcs, an arc running on into a straight line). No
/// four-sided surface through those sides has a corner the kernel's check accepts there
/// (`SmSurface::Test #1 Bad Surf FlatCorner`), and Stitch runs that check: the surface is refused
/// here, naming the two `boundary` curves that meet there, rather than left for the next
/// operation to fail on. Whether a corner is flat is the kernel's own test of the built face
/// ([`solidcraft_smlib::Brep::face_flat_corners`]); the curves named are the sides with an end
/// at the corner, within [`CROSS_TOLERANCE`] ([`meet`]).
fn flat_corner_refusal(corner: Vec3, boundary: &[&BoundaryCurve]) -> Result<KernelError> {
    // the sides with an end at the corner
    let mut named: Vec<&str> = Vec::new();
    for c in boundary {
        let Some(curves) = input_curves(c)? else { continue };
        for end in free_ends(&c.label, &curves)? {
            if meet(end, corner)? {
                named.push(&c.label);
                break;
            }
        }
    }
    // to the thousandth, with no "-0.000"
    let mm = |x: f64| (x * 1000.0).round() / 1000.0 + 0.0;
    let at = format!("({:.3}, {:.3}, {:.3})", mm(corner.x), mm(corner.y), mm(corner.z));
    let sides = match named.as_slice() {
        [a, b] => format!("{a} and {b} meet tangent to each other at {at}"),
        _ => format!("two sides meet tangent to each other at {at}"),
    };
    Ok(KernelError::Invalid(format!(
        "boundary surface: {sides}, so the surface's two directions run parallel at that corner, which the kernel's check (and so Stitch) refuses. Give sides that meet at an angle at every corner, or, for a flat loop, use Patch"
    )))
}

/// Whether two points meet within [`CROSS_TOLERANCE`], as the kernel measures them
/// ([`solidcore_ops::measure::points_meet`]).
fn meet(a: Vec3, b: Vec3) -> Result<bool> {
    solidcore_ops::measure::points_meet([a.x, a.y, a.z], [b.x, b.y, b.z], CROSS_TOLERANCE)
        .map_err(|e| KernelError::Failed(format!("boundary surface: the ends of the curves can't be compared: {e}")))
}

/// How far a flat patch may turn over anywhere before it is taken to fold, as a share of the most
/// area it covers per unit of its parameters: past rounding beside a side collapsed to a point.
const FOLDED_SHARE: f64 = 1e-4;

/// Whether the surface through the sides `boundary`, seen along the normal of the plane of the
/// first one drawn in a sketch, folds back over itself ([`NurbsSurface::seen_along`]), and if so
/// whether most of it faces against that normal; `None` when it does not fold, or can't be told.
fn folded_flat(surface: &NurbsSurface, boundary: &[&BoundaryCurve]) -> Option<bool> {
    let plane = boundary.iter().find_map(|c| if let CurveSource::Sketch { plane, .. } = &c.source { Some(plane) } else { None })?;
    let (area, [least, greatest]) = surface.seen_along(plane.normal())?;
    (greatest.min(-least) > FOLDED_SHARE * greatest.max(-least)).then_some(area < 0.0)
}

/// The flat face of a network of only its sides `boundary` (no curves inside), each a chain of
/// curves of sketches on one plane, chained end to end into one loop: the plane region inside the
/// loop ([`crate::patch_region`]), exact (every curve of such a network lies in that plane, so the
/// network's surface is that region). `None` for a network with curves inside it (`curves` counts
/// them all: a face of the region alone would leave out any part of one that runs outside the
/// loop), with any other curve (a 3D curve, a body's edges; a point is the apex of a three-sided
/// loop), or with sides that do not close into one loop within [`CROSS_TOLERANCE`] ([`meet`]).
fn flat_loop(curves: usize, boundary: &[&BoundaryCurve]) -> Result<Option<Body>> {
    if curves != boundary.len() {
        return Ok(None);
    }
    let mut plane: Option<Plane> = None;
    let mut sides: Vec<&[Seg2]> = Vec::new();
    for c in boundary {
        let (p, segs) = match &c.source {
            CurveSource::Sketch { plane, segs } => (plane, segs),
            // the apex of a three-sided patch: where the two sides beside it meet
            CurveSource::Point(_) => continue,
            _ => return Ok(None),
        };
        match plane {
            None => plane = Some(*p),
            Some(q) if q == *p => {}
            Some(_) => return Ok(None),
        }
        sides.push(segs);
    }
    let Some(plane) = plane else { return Ok(None) };
    // sketch points, compared in the sketch's plane
    let at = |p: Vec2| Vec3::new(p.x, p.y, 0.0);
    // the sides in loop order, each turned to run on from the one before
    let Some((first, rest)) = sides.split_first() else { return Ok(None) };
    let mut segs: Vec<Seg2> = first.to_vec();
    let mut left: Vec<&[Seg2]> = rest.to_vec();
    while !left.is_empty() {
        let Some(end) = segs.last().map(|s| at(s.end())) else { return Ok(None) };
        let mut next = None;
        for (i, side) in left.iter().enumerate() {
            let (Some(a), Some(z)) = (side.first(), side.last()) else { return Ok(None) };
            if meet(at(a.start()), end)? {
                next = Some((i, false));
            } else if meet(at(z.end()), end)? {
                next = Some((i, true));
            }
            if next.is_some() {
                break;
            }
        }
        let Some((i, reversed)) = next else { return Ok(None) };
        let side = left.swap_remove(i);
        if reversed {
            segs.extend(side.iter().rev().map(|s| s.reversed()));
        } else {
            segs.extend_from_slice(side);
        }
    }
    let (Some(start), Some(end)) = (segs.first().map(|s| at(s.start())), segs.last().map(|s| at(s.end()))) else { return Ok(None) };
    if !meet(start, end)? {
        return Ok(None);
    }
    let region = solidcore_record::Region2 { outer: solidcore_record::Loop2 { segs }, holes: Vec::new() };
    crate::patch_region(&plane, &region).map(Some)
}

/// The proved distance of a boundary curve's piece from the surface. A side whose distance
/// cannot be enclosed has no certificate for its edges' tolerance, so the construction is
/// refused and names the side.
fn proved_or_refused(label: &str, bound: Option<f64>) -> Result<f64> {
    bound.ok_or_else(|| unproved(label, "the surface's gap is not enclosed"))
}

/// A tube's side `label`, `gap` from the surface at most, refused by name where that is past
/// [`CROSS_TOLERANCE`] (#35147 review). The network takes curves that miss each other by up to
/// that, and the surface is fitted within [`FIT_TOLERANCE`] of the curves as it read them, so a
/// larger bound says that the proof failed or that the curve was read as another one, and it
/// is no tolerance to give an edge: a ring proved across the seam came back as 20 mm, its edge
/// as 40 mm, and SMLib refuses to load a body with an edge tolerance over 1 mm.
///
/// An open network's sides are not held to it: a drawn path's lines and arcs are read as the
/// curve through their points, which can bow from them by tenths of a millimetre, and such a
/// surface has always been built with its sides' real distance as their tolerance
/// (`a_path_of_an_arc_a_line_and_a_spline_is_proved_on_each`).
fn within_crossing(label: &str, gap: f64) -> Result<()> {
    if gap <= CROSS_TOLERANCE {
        return Ok(());
    }
    Err(unproved(label, &format!("the bound found, {gap:.3} mm, is past the {CROSS_TOLERANCE} mm the curves may miss each other by")))
}

/// The side `c`, whose edge needs the tolerance `needed` (mm), refused where that is past
/// the largest a body takes ([`MAX_TOLERANCE`]): the body could be made, but not measured,
/// thickened or listed by its faces afterwards. The sides of [`boundary_surface`] are the only
/// edges its face gives more than the default tolerance.
///
/// The refusal says how far the surface would miss the curve, half of `needed`, and what helps: with
/// a condition on one of the network's curves (`conditioned`), another one. With none, it is a drawn
/// path with a straight line in it: the surface follows the smooth curve through the path's points,
/// a line has only its ends, and beside a curve that smooth curve bows off it.
fn within_tolerance_limit(c: &BoundaryCurve, needed: f64, conditioned: bool) -> Result<()> {
    if needed <= MAX_TOLERANCE {
        return Ok(());
    }
    let has_line = matches!(c.source.curve(), CurveSource::Path(path) if path.pieces.iter().any(|p| matches!(p, crate::PointPiece::Polyline(_))));
    let advice = match (conditioned, has_line) {
        (true, _) => ". Try another continuity on a side (Position, Tangent or Curvature)",
        (false, true) => ". Where a straight line in it runs into a curve, draw the line as a spline with a point between its ends",
        (false, false) => "",
    };
    Err(KernelError::Invalid(format!(
        "boundary surface: {}: the surface can't be built closely enough along it (it would miss the curve by {:.3} mm, past the kernel's limit of {} mm){advice}",
        c.label,
        needed / 2.0,
        MAX_TOLERANCE / 2.0
    )))
}

/// The refusal of a non-point side whose distance from the surface is not proved.
fn unproved(label: &str, why: &str) -> KernelError {
    KernelError::Failed(format!("boundary surface: {label}: its distance from the surface can't be proved ({why})"))
}

/// `made` (a boundary surface) sewn into `target` along the edges they share: one body, a solid
/// when it closes the gap. Refused when they share no edge.
pub fn boundary_join(target: &Body, made: &Body) -> Result<Body> {
    target.require_brep("join")?;
    sewn_along_an_edge(target, made, crate::surfaces::stitch)
}

/// [`boundary_join`], the two sewn by `stitch` within the tolerance it is given (the router's, for
/// bodies another kernel holds: that kernel sews them).
pub fn boundary_join_with(target: &Body, made: &Body, stitch: impl FnOnce(&[&Body], f64) -> Result<Body>) -> Result<Body> {
    for body in [target, made] {
        body.refuse_mesh("join")?;
    }
    sewn_along_an_edge(target, made, stitch)
}

/// `target` and `made` sewn by `stitch`, refused where no edge of one joined the other's.
fn sewn_along_an_edge(target: &Body, made: &Body, stitch: impl FnOnce(&[&Body], f64) -> Result<Body>) -> Result<Body> {
    let joined = stitch(&[target, made], CROSS_TOLERANCE)?;
    // A kernel that doesn't say which body each face is from leaves only the edges to count.
    let together = sewn_together(&joined).unwrap_or_else(|| joined.edge_count() != target.edge_count() + made.edge_count());
    if !together {
        return Err(KernelError::Invalid("the surface shares no edge with the body it joins".into()));
    }
    Ok(joined)
}

/// Whether some edge of `joined`, sewn from two bodies, has faces of both beside it. The numbers of
/// edges don't tell: a surface sewn on from one end of a longer edge takes one edge away and splits
/// that one in two (#44508). `None` where the body doesn't say of every face which of the two it is
/// from (another kernel's stitch may keep no history).
fn sewn_together(joined: &Body) -> Option<bool> {
    let history = joined.history()?;
    let operand = |origin: &FaceOrigin| match origin {
        FaceOrigin::Face { operand, .. } => Some(*operand),
        _ => None,
    };
    let from: Vec<Vec<usize>> = history.faces.iter().map(|f| f.origins.iter().filter_map(operand).collect()).collect();
    if from.len() != joined.face_count() || from.iter().any(Vec::is_empty) {
        return None;
    }
    let topology = joined.topology();
    Some((0..topology.edge_count()).any(|edge| {
        let faces = topology.edge_faces(edge);
        [0, 1].into_iter().all(|body| faces.iter().any(|face| from.get(*face).is_some_and(|f| f.contains(&body))))
    }))
}

/// A point where a face of `made` passes through itself, where the kernel finds one
/// ([`solidcore_ops::Body::first_self_crossing`]: a search, no proof that there is none).
fn self_crossing(made: &Body) -> Result<Option<Vec3>> {
    let what = "a surface through itself";
    let form = made.ops_body_result(what, || KernelError::Internal("boundary surface: a mesh body".into()))?;
    let (ops, _) = &*form;
    let found = crate::guard(what, || crate::watch::under_stop(|| ops.first_self_crossing()).map_err(|e| crate::body::ops_failure(what, e)))?;
    Ok(found.map(Into::into))
}

/// The tolerance an edge of a face `size` across has where nothing asks for more (record units).
fn default_tolerance(size: f64) -> f64 {
    (size * 1e-6).max(1e-5)
}

/// How a network surface closes round, in the kernel's word ([`ops_net::NetworkSides`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Closed {
    /// Not at all: four sides.
    Open,
    /// In u, its first and last columns one curve: a tube, its two ends rings, or points where
    /// this says so (a cone's apex).
    Tube([bool; 2]),
    /// In u and in v, its first and last rows one curve too: a ring, with no side but its seams.
    Ring,
}

/// The face of a network surface: its four sides from the surface's boundary rows, each split
/// at the `corners` that lie on it (inner vertices of edge chains), the pieces edges on the side's
/// own curve over parts of its interval. A side collapsed to a point (a three-sided patch) is left
/// out: the two sides beside it meet at one vertex there. Two sides shrunk to a point leave a
/// lens of two edges; refused when fewer than two sides are left. A tube (`closed`)
/// has one seam edge where its columns meet, used by both sides along v, and its two sides along
/// u are rings, each one edge from a vertex back to itself, or left out where that end is a
/// point (a cone's apex). A ring has a second seam edge, used by both sides along u: two edges,
/// each from the one vertex back to itself. A side between the ends of one of `inputs` takes at
/// least its tolerance (record units), a closed one the largest of the closed inputs' (a tube's
/// two end rings, a ring's two seams); the
/// face and the default tolerance of its edges are returned.
fn face_of(s: &NurbsSurface, corners: &[Vec3], inputs: &[(Option<[Vec3; 2]>, f64)], closed: Closed) -> Result<(Body, f64)> {
    let fail = |m: &str| KernelError::Failed(format!("boundary surface: {m}"));
    let [nu, nv] = s.count();
    if nu < 2 || nv < 2 {
        return Err(fail("control net"));
    }
    let [ku, kv] = s.knots().clone();
    let [[u0, u1], [v0, v1]] = s.domain();
    let corner = |i: usize, j: usize| s.point(i, j).project().ok_or_else(|| fail("a corner has no position"));
    let c = [corner(0, 0)?, corner(nu - 1, 0)?, corner(nu - 1, nv - 1)?, corner(0, nv - 1)?];
    // (the corners of a ring are one point, and say nothing of its size)
    let size = match closed {
        Closed::Ring => s.reach(),
        Closed::Open | Closed::Tube(_) => c.iter().map(|p| p.dist(c[0])).fold(0.0, f64::max),
    }
    .max(1.0);
    let row = |j: usize| (0..nu).map(|i| s.point(i, j)).collect::<Vec<_>>();
    let column = |i: usize| (0..nv).map(|j| s.point(i, j)).collect::<Vec<_>>();
    // Bottom (v0) and top (v1) along u, left (u0) and right (u1) along v, each from its first
    // corner to its second; the loop runs bottom, right, top backwards, left backwards.
    let sides = [
        (row(0), ku.clone(), [0, 1], true, [None, Some(v0)]),
        (column(nu - 1), kv.clone(), [1, 2], true, [Some(u1), None]),
        (row(nv - 1), ku, [3, 2], false, [None, Some(v1)]),
        (column(0), kv, [0, 3], false, [Some(u0), None]),
    ];
    // On a tube, the side across from each along v (the seam: the right side's edges are the
    // left side's), and the rings along u, collapsed where they are points; on a ring, the side
    // across from each; on an open surface, sides whose ends meet are collapsed.
    let (partner, collapsed): ([Option<usize>; 4], [bool; 4]) = match closed {
        Closed::Tube([low, high]) => ([None, Some(3), None, Some(1)], [low, false, high, false]),
        Closed::Ring => ([Some(2), Some(3), Some(0), Some(1)], [false; 4]),
        Closed::Open => ([None; 4], sides.each_ref().map(|(_, _, [a, z], ..)| c[*a].dist(c[*z]) <= size * 1e-9)),
    };
    let ring = |k: usize| match closed {
        Closed::Open => false,
        Closed::Tube(_) => matches!(k, 0 | 2),
        Closed::Ring => true,
    };
    // Two sides left at least: a lens (the two opposite sides, or two beside each other, shrunk).
    if collapsed.iter().filter(|x| !**x).count() < 2 {
        return Err(KernelError::Invalid("not supported yet: a boundary surface with fewer than two sides left".into()));
    }
    // Vertices: the corners, a collapsed side's two ends one vertex (chains of them one vertex),
    // and the ends of a ring (a side across a seam) one vertex.
    let mut vertex_of = [0usize, 1, 2, 3];
    for _ in 0..4 {
        for (k, (_, _, [a, z], ..)) in sides.iter().enumerate() {
            if collapsed.get(k).copied().unwrap_or(false) || ring(k) {
                let low = vertex_of[*a].min(vertex_of[*z]);
                vertex_of[*a] = low;
                vertex_of[*z] = low;
            }
        }
    }
    let base = default_tolerance(size);
    // Each side's tolerance: at least the one `inputs` gives the input curve that runs between
    // its corners (within the crossing tolerance, either way round).
    let side_tolerance: Vec<f64> = sides
        .iter()
        .enumerate()
        .map(|(k, (_, _, [a, z], ..))| {
            let at = |p: Vec3, q: Vec3| p.dist(q) <= CROSS_TOLERANCE;
            inputs
                .iter()
                .filter(|(ends, _)| match ends {
                    Some([p, q]) => (at(*p, c[*a]) && at(*q, c[*z])) || (at(*p, c[*z]) && at(*q, c[*a])),
                    None => ring(k),
                })
                .fold(base, |t, (_, gap)| t.max(*gap))
        })
        .collect();
    // A corner's tolerance is at least that of every side it ends.
    let mut corner_tolerance = [base; 4];
    for (k, (_, _, [a, z], ..)) in sides.iter().enumerate() {
        if collapsed.get(k).copied().unwrap_or(false) {
            continue;
        }
        let t = side_tolerance.get(k).copied().unwrap_or(base);
        for i in [*a, *z] {
            let j = vertex_of[i];
            corner_tolerance[j] = corner_tolerance[j].max(t);
        }
    }
    let mut parts = Parts { tolerance: base, ..Parts::default() };
    parts.vertices =
        c.iter().zip(corner_tolerance).map(|(p, tolerance)| solidcore_record::brep::Vertex { point: [p.x, p.y, p.z], tolerance }).collect();
    let mut uses = Vec::new();
    // The edges of each side built so far, with their intervals: a seam's second side uses its
    // partner's.
    let mut built: [Vec<(usize, [f64; 2])>; 4] = Default::default();
    for (k, (ctrl, knots, [a, z], forward, fixed)) in sides.into_iter().enumerate() {
        if collapsed.get(k).copied().unwrap_or(false) {
            continue;
        }
        let uv = |t: f64| [fixed[0].unwrap_or(t), fixed[1].unwrap_or(t)];
        let seam = partner.get(k).copied().flatten().and_then(|o| built.get(o)).filter(|b| !b.is_empty()).cloned();
        if let Some(edges) = seam {
            let mut pieces = Vec::with_capacity(edges.len());
            for (edge, interval) in edges {
                pieces.push(solidcore_record::brep::OrientedEdge {
                    edge: index(edge)?,
                    forward,
                    pcurve: uv_line(uv(interval[0]), uv(interval[1]), interval).into(),
                });
            }
            if !forward {
                pieces.reverse();
            }
            uses.extend(pieces);
            continue;
        }
        let tolerance = side_tolerance.get(k).copied().unwrap_or(base);
        let (curve, [t0, t1]) = spline_curve(&ctrl, knots)?;
        let eval = ExactCurve::read(&curve).map_err(|e| fail(&e.to_string()))?;
        let mut cuts = cuts_on(&eval, [t0, t1], corners, SIDE_CUT_MARGIN, ring(k));
        if ring(k) {
            long_enough(&mut cuts, &curve, [t0, t1], tolerance);
        }
        let mut breaks = vec![t0];
        breaks.extend(cuts.iter().map(|(t, _)| *t));
        breaks.push(t1);
        let mut ends = vec![vertex_of[a]];
        for (_, p) in &cuts {
            ends.push(parts.vertices.len());
            parts.vertices.push(solidcore_record::brep::Vertex { point: [p.x, p.y, p.z], tolerance });
        }
        ends.push(vertex_of[z]);
        let mut pieces = Vec::with_capacity(breaks.len());
        for (w, e) in breaks.windows(2).zip(ends.windows(2)) {
            let interval = [w[0], w[1]];
            if let Some(b) = built.get_mut(k) {
                b.push((parts.edges.len(), interval));
            }
            let edge = index(parts.edges.len())?;
            let vertices = [index(e[0])?, index(e[1])?];
            parts.edges.push(solidcore_record::brep::Edge { nurbs: None, curve: curve.clone(), interval, vertices, tolerance, uses: Vec::new() });
            pieces.push(solidcore_record::brep::OrientedEdge { edge, forward, pcurve: uv_line(uv(w[0]), uv(w[1]), interval).into() });
        }
        if !forward {
            pieces.reverse();
        }
        uses.extend(pieces);
    }
    let face = solidcore_record::brep::Face {
        nurbs: None,
        surface: spline_surface(s),
        domain: s.domain(),
        loops: vec![solidcore_record::brep::Loop::Edges { edges: uses }],
    };
    parts.faces.push((face, true));
    let body = surface_body(&parts.canonical()?.brep)?;
    Ok((crate::surfaces::all_new(body, &[])?, base))
}

/// The points of `corners` on a side's curve (within [`CROSS_TOLERANCE`]) strictly between its
/// ends, more than `margin` of its interval from either, with their parameters, in order: each
/// found from its nearest of 256 samples by golden-section search. On a `ring` the first and
/// last samples are one point, and rounding alone says which is the nearer to a corner beside
/// it: the search then runs from both, since the one on the far side of the ring's start from the
/// corner only finds that start (#35147 review: no cut was found at the seam of a tube whose
/// second ring starts a hair from it, for about half the distances tried, and the ring was proved
/// as one piece across the seam; and a tube whose seam is within 0.7° of a pipe rim's vertex was
/// not split at that vertex, and shared no edge with the pipe).
fn cuts_on(c: &ExactCurve, [t0, t1]: [f64; 2], corners: &[Vec3], margin: f64, ring: bool) -> Vec<(f64, Vec3)> {
    const SAMPLES: usize = 256;
    let margin = (t1 - t0) * margin;
    let mut cuts: Vec<(f64, Vec3)> = corners
        .iter()
        .filter_map(|p| {
            let d = |t: f64| c.point(t).map_or(f64::INFINITY, |q| q.dist(*p));
            let at = |i: usize| t0 + (t1 - t0) * i as f64 / SAMPLES as f64;
            let nearest = |i: usize| {
                let t = golden_section(d, at(i.saturating_sub(1)), at((i + 1).min(SAMPLES)));
                (t > t0 + margin && t < t1 - margin && d(t) <= CROSS_TOLERANCE).then(|| (t, c.point(t).unwrap_or(*p)))
            };
            let i = (0..=SAMPLES).min_by(|a, b| d(at(*a)).total_cmp(&d(at(*b))))?;
            let other = if i == 0 { SAMPLES } else { 0 };
            nearest(i).or_else(|| (ring && (i == 0 || i == SAMPLES)).then(|| nearest(other)).flatten())
        })
        .collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    cuts.dedup_by(|x, y| (x.0 - y.0).abs() <= margin);
    cuts
}

/// Leaves out the `cuts` of a ring's `curve` over its interval that would make a piece no longer
/// than `least`, the tolerance of its edges: the piece's two vertices are one point to the body,
/// and a rim's vertex that near the seam is joined to the seam's. [`SIDE_CUT_MARGIN`] alone is a
/// fraction of the ring, which on a ring of radius 0.05 let through a piece of 8.7e-7 mm against
/// a tolerance of 2e-5 (#35147 review). A piece the kernel can't measure keeps its cut.
fn long_enough(cuts: &mut Vec<(f64, Vec3)>, curve: &solidcore_record::brep::Curve, [t0, t1]: [f64; 2], least: f64) {
    let short = |a: f64, z: f64| solidcore_ops::curve::arc_length(curve, Some([a, z])).is_ok_and(|l| l <= least);
    let mut from = t0;
    cuts.retain(|&(t, _)| {
        let keep = !short(from, t) && !short(t, t1);
        if keep {
            from = t;
        }
        keep
    });
}

/// How near an end of a side's curve (a fraction of its interval) a corner may be and not split
/// the side: a piece of an edge that short is nothing a join could share.
const SIDE_CUT_MARGIN: f64 = 1e-6;

/// How near an end of a ring's curve (a fraction of its interval) the seam vertex may be and not
/// cut the ring's proof there. Nearer, the ring is proved whole, and the part of it past the seam
/// is bounded from the seam: that adds at most this fraction of the ring's length to the bound
/// (6e-8 mm on a ring of radius 10, against a fit of [`FIT_TOLERANCE`]). A piece cut much shorter
/// has too few parameters between its ends for the bound's points, and had no bound (#35147
/// review: 1e-9 mm of a ring of radius 10).
const RING_PROOF_MARGIN: f64 = 1e-9;

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| KernelError::TooLarge("boundary surface: too many edges".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch_region;
    use cad_geom::det::DetMath;
    use solidcore_ops::eval_surface::ExactSurface;
    use solidcore_record::{Loop2, Region2};

    fn sketch(label: &str, plane: Plane, segs: Vec<Seg2>) -> BoundaryCurve<'static> {
        BoundaryCurve { label: label.into(), source: CurveSource::Sketch { plane, segs }, continuity: Continuity::G0, strength: 1.0 }
    }

    fn line3(label: &str, a: Vec3, b: Vec3) -> BoundaryCurve<'static> {
        BoundaryCurve { label: label.into(), source: CurveSource::Points(vec![a, b]), continuity: Continuity::G0, strength: 1.0 }
    }

    fn face_surface(b: &Body) -> ExactSurface {
        ExactSurface::new(&b.record().faces[0].surface).unwrap()
    }

    /// The flat sheet y ∈ [−10, 0], x ∈ [0, 10] in z = 0, its edge along y = 0 open.
    fn sheet() -> Body {
        let sq = Loop2::polygon(&[Vec2::new(0.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0)]);
        patch_region(&Plane::XY, &Region2 { outer: sq, holes: vec![] }).unwrap()
    }

    #[test]
    fn only_a_common_bezier_weight_cancels() {
        use solidcore_record::brep::Curve;
        let guide = |w| Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[0.0, 0.0, 0.0, 2.0], [2.0, 4.0, 0.0, w], [4.0, 0.0, 0.0, 2.0]],
        };
        let PathSeg::Bezier(span) = guide_bezier(guide(2.0)).unwrap() else { panic!("expected a polynomial span") };
        assert!(span.point(0.5).unwrap().dist(Vec3::new(1.0, 1.0, 0.0)) < 1e-12);
        assert!(guide_bezier(guide(1.0)).is_err());
    }

    #[test]
    fn adapting_a_guide_keeps_the_middle_and_joins_it_with_two_derivatives() {
        let support = sheet();
        let section = BoundaryCurve {
            label: "Support".into(),
            source: CurveSource::Edges { body: &support, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
            continuity: Continuity::G2,
            strength: 1.0,
        };
        let original =
            crate::SpaceBezier::cubic([Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 4.0, 2.0), Vec3::new(10.0, 12.0, 5.0), Vec3::new(10.0, 20.0, 9.0)])
                .unwrap();
        // Use the ordinary planar sketch representation of the polynomial.
        let plane = Plane { origin: Vec3::new(10.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let [p0, p1, p2, p3] = [Vec2::ZERO, Vec2::new(4.0, 2.0), Vec2::new(12.0, 5.0), Vec2::new(20.0, 9.0)];
        for segment in [PathSeg::Curve { plane, seg: Seg2::Cubic { p0, p1, p2, p3 } }, PathSeg::Bezier(original)] {
            let path = PointPath { pieces: vec![crate::PointPiece::Spans(vec![segment])] };
            let adapted = crate::point_path::path_segs(&adapt_boundary_guide(&path, std::slice::from_ref(&section)).unwrap()).unwrap();
            let [PathSeg::Bezier(head), PathSeg::Bezier(middle)] = &adapted[..] else {
                panic!("expected a corrected head and an exact remainder");
            };
            for p in &head.ctrl()[..3] {
                assert!(p.project().unwrap().z.abs() < 1e-12);
            }
            let second = |span: &crate::SpaceBezier, end: bool| {
                let n = span.degree();
                let ctrl = span.ctrl();
                let i = if end { n - 2 } else { 0 };
                (ctrl[i + 2] - ctrl[i + 1] * 2.0 + ctrl[i]).xyz() * (n * (n - 1)) as f64
            };
            assert!((head.derivative(1.0).unwrap() / 0.2).dist(middle.derivative(0.0).unwrap() / 0.8) < 1e-10);
            assert!((second(head, true) / 0.04).dist(second(middle, false) / 0.64) < 1e-10);
            for f in [0.0, 0.25, 0.5, 0.75, 1.0] {
                assert!(middle.point(f).unwrap().dist(original.point(0.2 + 0.8 * f).unwrap()) < 1e-12);
            }
        }
    }

    #[test]
    fn aligning_a_straight_guide_accepts_an_overhang_at_either_end() {
        let support = sheet();
        let section = |label: &str, y, continuity| BoundaryCurve {
            label: label.into(),
            source: CurveSource::Edges { body: &support, at: vec![Vec3::new(5.0, y, 0.0)] },
            continuity,
            strength: 1.0,
        };
        let sections = [section("start", 0.0, Continuity::G2), section("end", -10.0, Continuity::G0)];
        let endpoints = [Vec3::new(5.0, 3.0, 0.0), Vec3::new(5.0, -13.0, 0.0)];
        let expected = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, -10.0, 0.0)];
        for [start, end] in [[0, 1], [1, 0]] {
            let rail = PointPath { pieces: vec![crate::PointPiece::Spans(vec![PathSeg::Line { a: endpoints[start], b: endpoints[end] }])] };
            let aligned = crate::point_path::path_segs(&align_boundary_guide(&rail, &sections, [true, false]).unwrap()).unwrap();
            let [span] = aligned.as_slice() else { panic!("expected the cropped straight rail") };
            assert!(span.start().dist(expected[start]) < 1e-8);
            assert!(span.end().dist(expected[end]) < 1e-8);
        }
    }

    /// Extend a radius-10 cylinder along a single guide y = 10 - z²/20.
    /// At z = 0 the guide has tangent Z and normal curvature -1/10 about Y.
    #[test]
    fn guided_loft_matches_the_cylinder_along_the_shared_edge() {
        let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 };
        let cylinder = crate::extrude_sheet(&plane, &[vec![arc]], 0.0, 10.0).unwrap();
        let support = face_surface(&cylinder);
        let curve = crate::SpaceBezier::cubic([
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 10.0, 10.0 / 3.0),
            Vec3::new(0.0, 25.0 / 3.0, 20.0 / 3.0),
            Vec3::new(0.0, 5.0, 10.0),
        ])
        .unwrap();
        let path = PointPath { pieces: vec![crate::PointPiece::Spans(vec![PathSeg::Bezier(curve)])] };
        for continuity in [Continuity::G1, Continuity::G2] {
            let rim = BoundaryCurve {
                label: "rim".into(),
                source: CurveSource::Edges { body: &cylinder, at: vec![Vec3::new(5.0, 10.0, 0.0)] },
                continuity,
                strength: 1.0,
            };
            let top = line3("top", Vec3::new(0.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 10.0));
            let guide = BoundaryCurve { label: "guide".into(), source: CurveSource::ExactPath(&path), continuity: Continuity::G0, strength: 1.0 };
            let loft = face_surface(&boundary_surface(&[rim, top], &[guide]).unwrap());
            // Probe between the fitter's quarter-span samples as well as the original stations.
            // A prime subdivision avoids the dyadic grid of this straight rim.
            for x in (1..=9).map(f64::from).chain((1..97).map(|i| 10.0 * f64::from(i) / 97.0)) {
                let p = Vec3::new(x, 10.0, 0.0);
                let angle = normal_angle(&support, &loft, p).to_radians();
                assert!(angle < 1e-6, "{continuity:?} at x={x}: {angle} rad");
                if continuity == Continuity::G2 {
                    let k = |s| normal_curvature(s, p, Vec3::Z, Vec3::Y);
                    let difference = (k(&loft) - k(&support)).abs();
                    assert!(difference < 1e-4, "x={x}: {difference} per mm");
                }
            }
        }
    }

    #[test]
    fn aligns_a_reversed_guide_only_at_its_curved_support() {
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 };
        let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let cylinder = crate::extrude_sheet(&plane, &[vec![arc]], 0.0, 10.0).unwrap();
        let at = Vec3::new(5.0, 10.0, 0.0);
        let rim = BoundaryCurve {
            label: "rim".into(),
            source: CurveSource::Edges { body: &cylinder, at: vec![at] },
            continuity: Continuity::G2,
            strength: 1.0,
        };
        let straight = PointPath { pieces: vec![crate::PointPiece::Spans(vec![PathSeg::Line { a: at, b: at + Vec3::Z * 5.0 }])] };
        let fixed = align_boundary_guide(&straight, std::slice::from_ref(&rim), [true, false]).unwrap();
        let spans = crate::point_path::path_segs(&fixed).unwrap();
        let [PathSeg::Bezier(head), _] = spans.as_slice() else { panic!("expected G2 correction of tangent line") };
        let c = head.ctrl();
        let n = head.degree() as f64;
        let accel = (c[2] - c[1] * 2.0 + c[0]).xyz() * (n * (n - 1.0));
        assert!((accel.y / head.derivative(0.0).unwrap().len2() + 0.1).abs() < 1e-9);
        let far = Vec3::new(5.0, 7.0, 5.0);
        let other = line3("other section", far, far + Vec3::X);
        let plane = Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let seg = Seg2::Cubic { p0: Vec2::new(7.0, 5.0), p1: Vec2::new(9.0, 4.0), p2: Vec2::new(10.2, 2.0), p3: Vec2::new(10.0, 0.0) };
        let guide = PointPath { pieces: vec![crate::PointPiece::Spans(vec![PathSeg::Curve { plane, seg }])] };
        let aligned = crate::point_path::path_segs(&align_boundary_guide(&guide, &[rim, other], [true, false]).unwrap()).unwrap();
        let [PathSeg::Bezier(rest), PathSeg::Bezier(end)] = aligned.as_slice() else {
            panic!("only the end at the cylinder should be changed");
        };
        let d = end.degree();
        let c = end.ctrl();
        let [p0, p1, p2] = [c[d], c[d - 1], c[d - 2]];
        let tangent = (p1 - p0).xyz() * d as f64;
        let accel = (p2 - p1 * 2.0 + p0).xyz() * (d * (d - 1)) as f64;
        assert!(p0.project().unwrap().dist(at) < 1e-10);
        assert!(tangent.y.abs() < 1e-10);
        assert!((accel.y / tangent.len2() + 0.1).abs() < 1e-9);
        assert!(rest.point(0.0).unwrap().dist(far) < 1e-10);
    }

    /// A curve that leans out of a conditioned face is named with that face's curve, the angle,
    /// and what to change.
    #[test]
    fn a_curve_leaning_off_a_face_is_described() {
        let u = [line3("U1", Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0))];
        let v = [line3("V1", Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0))];
        let lean = |strength: f64| NetworkSurfaceRefusal::LeansOffFace {
            curve: CurveId { family: Family::V, index: 0 },
            boundary: CurveId { family: Family::U, index: 0 },
            degrees: 0.5,
            strength,
        };
        for strength in [1.0, 0.5] {
            let KernelError::Invalid(m) = describe(lean(strength), &u, &v) else { panic!("not an invalid input") };
            assert_eq!(m, "V1 leaves the face of U1 at 0.50° where it meets it: make V1 tangent to the face there, or set U1 to Position");
        }
        // Above 1 the strength scales the lean's slope error: lowering it is offered.
        let KernelError::Invalid(m) = describe(lean(2.0), &u, &v) else { panic!("not an invalid input") };
        assert_eq!(
            m,
            "V1 leaves the face of U1 at 0.50° where it meets it: make V1 tangent to the face there, lower the tangent strength of U1 from 2 toward 1, or set U1 to Position"
        );
    }

    /// Three lines of a triangle, two of them given as one curve: refused at the corner between
    /// them, with what to do. Given separately, alone or with the third across them, they build the
    /// triangle (#17197).
    #[test]
    fn a_curve_with_a_corner_is_refused_and_its_pieces_build() {
        let [a, b, c] = [Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(40.0, 60.0)];
        let side = |label: &str, p: Vec2, q: Vec2| sketch(label, Plane::XY, vec![Seg2::Line { a: p, b: q }]);
        let bent = sketch("U1", Plane::XY, vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }]);
        let refused = boundary_surface(&[bent, side("U2", c, a)], &[]).unwrap_err().to_string();
        assert!(refused.contains("turning by 135.0°") && refused.ends_with("give the curves on either side of it as separate curves"), "{refused}");
        let sides = [side("U1", a, b), side("U2", b, c)];
        for across in [&[][..], &[side("V1", c, a)]] {
            let area = boundary_surface(&sides, across).unwrap().smlib().unwrap().area(1e-8).unwrap();
            assert!((area - 3000.0).abs() < 1e-3, "{} across: {area}", across.len());
        }
    }

    /// A strength that would fold the surface is named with a lower strength to try: the kernel's
    /// estimate of the largest that fits, in tenths strictly below it (#24168 review). One the
    /// fold check could not decide is named as not shown, with the largest it showed to fit.
    #[test]
    fn a_strength_that_folds_is_described() {
        let u = [line3("U1", Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0))];
        let fold =
            |strength: f64, largest: f64| NetworkSurfaceRefusal::StrengthFolds { curve: CurveId { family: Family::U, index: 0 }, strength, largest };
        for (strength, largest, shown) in [(3.0, 1.9998, "1.9"), (3.0, 2.0, "1.9"), (2.1, 2.0074, "2"), (3.0, 3.0, "2.9"), (2.0, 1.3611, "1.3")] {
            let KernelError::Invalid(m) = describe(fold(strength, largest), &u, &[]) else { panic!("not an invalid input") };
            assert_eq!(m, format!("U1: a tangent strength of {strength} would fold the surface; try a lower strength, about {shown}"));
        }
        // Not proved: the largest shown to fit, in tenths at most it; 1 where nothing was shown.
        let open = |strength: f64, largest: f64| NetworkSurfaceRefusal::StrengthNotProved {
            curve: CurveId { family: Family::U, index: 0 },
            strength,
            largest,
        };
        for (strength, largest, shown) in [(3.0, 1.0, "1"), (2.5, 2.4375, "2.4"), (3.0, 2.0, "2")] {
            let KernelError::Invalid(m) = describe(open(strength, largest), &u, &[]) else { panic!("not an invalid input") };
            assert_eq!(
                m,
                format!(
                    "U1: a tangent strength of {strength} could not be shown to keep the surface from folding; try a lower strength, about {shown}"
                )
            );
        }
    }

    /// A Coons patch of four lines bounding the hyperbolic paraboloid z = x·y/10: every point of
    /// the face lies on it, and its area is the paraboloid's over the square.
    #[test]
    fn coons_patch_of_lines_is_a_hyperbolic_paraboloid() {
        let p = |x: f64, y: f64| Vec3::new(x, y, x * y / 10.0);
        let body = boundary_surface(
            &[line3("u0", p(0.0, 0.0), p(10.0, 0.0)), line3("u1", p(0.0, 10.0), p(10.0, 10.0))],
            &[line3("v0", p(0.0, 0.0), p(0.0, 10.0)), line3("v1", p(10.0, 0.0), p(10.0, 10.0))],
        )
        .unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let s = face_surface(&body);
        for i in 0..=10 {
            for j in 0..=10 {
                let q = s.point([i as f64 / 10.0, j as f64 / 10.0]).unwrap();
                assert!((q.z - q.x * q.y / 10.0).abs() < 1e-9, "{q:?}");
            }
        }
    }

    /// Sketch curves: a patch inside two arcs and two lines on one plane lies in that plane.
    #[test]
    fn coplanar_sketch_curves_give_a_plane() {
        use std::f64::consts::PI;
        // Two half-discs' arcs over [0, 10] (radius 5) facing out, joined by the lines x = 0, 10.
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        let high = Seg2::Arc { center: Vec2::new(5.0, 8.0), radius: 5.0, start: PI, sweep: -PI };
        let left = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 8.0) };
        let right = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 8.0) };
        let pl = Plane::XY.offset(3.0);
        let body = boundary_surface(
            &[sketch("low", pl, vec![low]), sketch("high", pl, vec![high])],
            &[sketch("left", pl, vec![left]), sketch("right", pl, vec![right])],
        )
        .unwrap();
        let s = face_surface(&body);
        for i in 0..=8 {
            for j in 0..=8 {
                assert!((s.point([i as f64 / 8.0, j as f64 / 8.0]).unwrap().z - 3.0).abs() < 1e-9);
            }
        }
    }

    /// A stadium: two half-circle arcs (radius 5) bulging out of the 10 × 8 rectangle between two
    /// lines. Each arc meets its lines at 180°, so the patch is singular at its corners, and a
    /// boundary walk can run from such a corner onto the surface's extrapolation past its domain
    /// (a planar spline passes through every point of its plane there): the face measured
    /// 289 mm² for its 158.5. The mesher is SolidCraft's own (`crate::tess::plan`), which keeps
    /// the walk on the domain. Its area is the stadium's, 80 + 25π, by the faces, the measuring
    /// mesh and the display mesh.
    #[test]
    fn a_patch_with_straight_corners_measures_its_own_area() {
        use std::f64::consts::PI;
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        let high = Seg2::Arc { center: Vec2::new(5.0, 8.0), radius: 5.0, start: PI, sweep: -PI };
        let left = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 8.0) };
        let right = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 8.0) };
        let pl = Plane::XY.offset(3.0);
        let body = boundary_surface(
            &[sketch("low", pl, vec![low]), sketch("high", pl, vec![high])],
            &[sketch("left", pl, vec![left]), sketch("right", pl, vec![right])],
        )
        .unwrap();
        let want = 80.0 + 25.0 * PI;
        // Chords of the arcs at 0.01 mm sag cut off up to (2/3)·sag·length ≈ 0.21 mm².
        let near = |a: f64| (a - want).abs() < 0.25;
        let faces = body.faces(0.01).unwrap();
        assert!(faces.len() == 1 && near(faces[0].area), "faces: {faces:?}");
        let tess = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().area;
        assert!(near(tess), "measuring mesh: {tess}");
        let display = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().area;
        assert!(near(display), "display mesh: {display}");
    }

    /// The network's own patch through the sketch curves `u` and `v` on `pl`, one curve to a
    /// side: solidcore's surface and its face, without the flat face of [`flat_loop`].
    fn network_patch(pl: &Plane, u: &[Seg2], v: &[Seg2]) -> Body {
        let net = |s: &Seg2| OpsCurve::Sketch(vec![(crate::freeform::segment(pl, s).unwrap().0, crate::freeform::INTERVAL)]);
        let (nu, nv): (Vec<OpsCurve>, Vec<OpsCurve>) = (u.iter().map(net).collect(), v.iter().map(net).collect());
        let record = ops_net::boundary_surface(&nu, &nv, CROSS_TOLERANCE, FIT_TOLERANCE).unwrap();
        face_of(&nurbs_of(&record).unwrap(), &[], &[], Closed::Open).unwrap().0
    }

    /// The flat patch of a network of one sketch's curves through `u` and `v`, which the kernel's
    /// check passes, and its area by its faces.
    fn flat(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> (Body, f64) {
        let body = boundary_surface(u, v).unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let area = body.faces(0.01).unwrap().iter().map(|f| f.area).sum();
        (body, area)
    }

    /// #23407: a circle of radius 50 cut into four quarter arcs, as a network (`a1`, `a3` one way,
    /// `a2`, `a4` the other). Each arc runs on into the next tangent to it, so a four-sided patch
    /// through them has its two directions parallel at every corner, which the kernel's check
    /// refuses (`Bad Surf FlatCorner`), and Stitch with it. The curves are one sketch's, so the
    /// surface is the disc in the sketch's plane: one face, valid, its four arcs for edges, of
    /// area 2500π. A square through the same corners is still the Coons patch.
    #[test]
    fn a_circle_of_four_tangent_arcs_is_its_flat_disc() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let q = |k: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 50.0, start: k * FRAC_PI_2, sweep: FRAC_PI_2 };
        let pl = Plane::XY.offset(2.0);
        let (disc, area) = flat(
            &[sketch("a1", pl, vec![q(0.0)]), sketch("a3", pl, vec![q(2.0)])],
            &[sketch("a2", pl, vec![q(1.0)]), sketch("a4", pl, vec![q(3.0)])],
        );
        assert_eq!(disc.edge_count(), 4, "one edge per arc");
        assert!(disc.smlib().unwrap().face_flat_corners(0).unwrap().is_empty());
        // chords of the arcs at 0.01 mm sag cut off up to (2/3)·sag·length ≈ 2.1 mm²
        assert!((area - 2500.0 * PI).abs() < 2.2, "area {area}");
        let s = face_surface(&disc);
        for uv in [[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]] {
            assert!((s.point(uv).unwrap().z - 2.0).abs() < 1e-12);
        }
        // the same four corners joined by lines: square corners, the Coons patch as before
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let (p, n) = (50.0, -50.0);
        let u = [sketch("l1", pl, vec![line([p, 0.0], [0.0, p])]), sketch("l3", pl, vec![line([n, 0.0], [0.0, n])])];
        let v = [sketch("l2", pl, vec![line([0.0, p], [n, 0.0])]), sketch("l4", pl, vec![line([0.0, n], [p, 0.0])])];
        let (square, area) = flat(&u, &v);
        assert!((area - 5000.0).abs() < 1e-6 * 5000.0, "area {area}");
        let patch = network_patch(&pl, &[line([p, 0.0], [0.0, p]), line([n, 0.0], [0.0, n])], &[line([0.0, p], [n, 0.0]), line([0.0, n], [p, 0.0])]);
        assert_eq!(square.record().faces, patch.record().faces, "the square is the network's own patch");
    }

    /// #38273: four lines with the corner (12, 12) pointing inward, drawn either way round. The
    /// blend between opposite sides folds over itself there (its area is 550 mm²); the face is the
    /// flat one inside the loop, 480 mm² by the shoelace formula, facing the way the blend does.
    /// At (19.9, 19.9) the corner opens to 180.6°, so the fold is tiny, and the face is flat still.
    /// Moved out to (30, 30) the corner no longer points inward, and the blend stays.
    #[test]
    fn a_loop_with_an_inward_corner_is_its_flat_face() {
        let pl = Plane::XY.offset(3.0);
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        for (k, area, own) in [(12.0, 480.0, false), (19.9, 796.0, false), (30.0, 1200.0, true)] {
            for back in [false, true] {
                let mut p = [[0.0, 0.0], [40.0, 0.0], [k, k], [0.0, 40.0]];
                if back {
                    p.reverse();
                }
                let sides = [line(p[0], p[1]), line(p[1], p[2]), line(p[2], p[3]), line(p[3], p[0])];
                let (u, v) = ([sides[0], sides[2]], [sides[1], sides[3]]);
                let name = |segs: [Seg2; 2]| segs.map(|s| sketch("side", pl, vec![s]));
                let (body, got) = flat(&name(u), &name(v));
                assert!((got - area).abs() < 1e-6 * area, "corner {k}, back {back}: area {got}");
                assert_eq!(body.edge_count(), 4);
                let blend = network_patch(&pl, &u, &v);
                assert_eq!(body.record().faces == blend.record().faces, own, "corner {k}, back {back}: the blend itself");
                // the outer corner (0, 0) is the same place on both, and the blend is not folded there
                let normal = |b: &Body| b.face_normal_at(0, Vec3::new(2.0, 2.0, 3.0)).unwrap().unwrap();
                assert!(normal(&body).dot(normal(&blend)) > 0.99, "corner {k}, back {back}: the side it faces");
            }
        }
    }

    /// #23407: the stadium of [`a_patch_with_straight_corners_measures_its_own_area`] (each
    /// half-circle runs on into its lines) is its flat face too, and the kernel's check passes it.
    #[test]
    fn a_stadium_is_its_flat_face() {
        use std::f64::consts::PI;
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        let high = Seg2::Arc { center: Vec2::new(5.0, 8.0), radius: 5.0, start: PI, sweep: -PI };
        let left = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 8.0) };
        let right = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 8.0) };
        let pl = Plane::XY.offset(3.0);
        let (_, area) = flat(
            &[sketch("low", pl, vec![low]), sketch("high", pl, vec![high])],
            &[sketch("left", pl, vec![left]), sketch("right", pl, vec![right])],
        );
        let want = 80.0 + 25.0 * PI;
        // as the patch measured: chords at 0.01 mm sag cut off up to 0.21 mm²
        assert!((area - want).abs() < 0.25, "area {area} vs {want}");
    }

    /// #23407: three sides, one corner tangent: a half circle below [0, 10] on the x axis, the
    /// line up from its end (10, 0) to (10, 8) that runs on from it, and the line back to (0, 0),
    /// the side across from the half circle collapsed to the apex (10, 8). The flat face of the
    /// loop, of area 40 + 12.5π.
    #[test]
    fn a_three_sided_loop_with_a_tangent_corner_is_its_flat_face() {
        use std::f64::consts::PI;
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        let up = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 8.0) };
        let back = Seg2::Line { a: Vec2::new(10.0, 8.0), b: Vec2::new(0.0, 0.0) };
        let pl = Plane::XY;
        let apex =
            BoundaryCurve { label: "apex".into(), source: CurveSource::Point(Vec3::new(10.0, 8.0, 0.0)), continuity: Continuity::G0, strength: 1.0 };
        let (_, area) = flat(&[sketch("low", pl, vec![low]), apex], &[sketch("back", pl, vec![back]), sketch("up", pl, vec![up])]);
        let want = 40.0 + 12.5 * PI;
        assert!((area - want).abs() < 0.25, "area {area} vs {want}");
    }

    /// #23407: the circle of four arcs with a curve inside it as well, a line across the circle
    /// from a2 to a4. Only a network of its sides alone is its flat face: the region inside the
    /// loop would leave out any part of an inner curve that ran outside it. With the inner curve,
    /// the patch's flat corners are refused, naming two arcs and a corner of the circle.
    #[test]
    fn a_circle_with_a_curve_inside_is_refused_at_a_corner() {
        use std::f64::consts::FRAC_PI_2;
        let q = |k: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 50.0, start: k * FRAC_PI_2, sweep: FRAC_PI_2 };
        let h = 50.0 / 2.0_f64.sqrt();
        let across = Seg2::Line { a: Vec2::new(-h, h), b: Vec2::new(h, -h) };
        let pl = Plane::XY;
        let e = boundary_surface(
            &[sketch("a1", pl, vec![q(0.0)]), sketch("across", pl, vec![across]), sketch("a3", pl, vec![q(2.0)])],
            &[sketch("a2", pl, vec![q(1.0)]), sketch("a4", pl, vec![q(3.0)])],
        )
        .unwrap_err();
        let m = e.to_string();
        assert!(matches!(e, KernelError::Invalid(_)), "{e:?}");
        let corners = [
            ("a1", "a2", "(0.000, 50.000, 0.000)"),
            ("a2", "a3", "(-50.000, 0.000, 0.000)"),
            ("a3", "a4", "(0.000, -50.000, 0.000)"),
            ("a4", "a1", "(50.000, 0.000, 0.000)"),
        ];
        assert!(corners.iter().any(|(a, b, at)| m.contains(at) && m.contains(a) && m.contains(b)), "two arcs and the corner they meet at: {m}");
    }

    /// #23407: a loop that does not lie in one plane, with two tangent corners: a half circle in
    /// z = 0 from (0, 0, 0) through (5, −5, 0) to (10, 0, 0), quarter arcs of radius 8 rising from
    /// its ends in the planes x = 0 and x = 10 (each leaving along +y, the way the half circle
    /// runs there), and a line across their tops at y = z = 8. No four-sided surface through these
    /// sides has a corner the kernel's check accepts where an arc runs on into the half circle, and
    /// no plane holds them: refused, naming the two curves and the corner.
    #[test]
    fn a_loop_out_of_plane_with_tangent_corners_is_refused_at_a_corner() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        // in a plane x = c: sketch x is world y, sketch y world z
        let rise = Seg2::Arc { center: Vec2::new(0.0, 8.0), radius: 8.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 };
        let e = boundary_surface(
            &[sketch("low", Plane::XY, vec![low]), line3("top", Vec3::new(0.0, 8.0, 8.0), Vec3::new(10.0, 8.0, 8.0))],
            &[sketch("left", Plane::YZ, vec![rise]), sketch("right", Plane::YZ.offset(10.0), vec![rise])],
        )
        .unwrap_err();
        let m = e.to_string();
        assert!(matches!(e, KernelError::Invalid(_)), "{e:?}");
        assert!(m.contains("meet tangent to each other at") && m.contains("Patch"), "{m}");
        let named = [("low", "left", "(0.000, 0.000, 0.000)"), ("low", "right", "(10.000, 0.000, 0.000)")];
        assert!(named.iter().any(|(a, b, at)| m.contains(at) && m.contains(a) && m.contains(b)), "the curves named meet at the corner named: {m}");
    }

    /// The network's own four-sided patch of the stadium, which Surface Boundary no longer makes
    /// (#23407): it has four flat corners, and the mesher still keeps its boundary walk on the
    /// domain there (see [`a_patch_with_straight_corners_measures_its_own_area`]).
    #[test]
    fn a_network_patch_with_flat_corners_measures_its_own_area() {
        use std::f64::consts::PI;
        let low = Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: PI };
        let high = Seg2::Arc { center: Vec2::new(5.0, 8.0), radius: 5.0, start: PI, sweep: -PI };
        let left = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 8.0) };
        let right = Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 8.0) };
        let pl = Plane::XY.offset(3.0);
        let body = network_patch(&pl, &[low, high], &[left, right]);
        assert_eq!(body.smlib().unwrap().face_flat_corners(0).unwrap().len(), 4, "a flat corner where each arc runs on into a line");
        let want = 80.0 + 25.0 * PI;
        let near = |a: f64| (a - want).abs() < 0.25;
        let faces = body.faces(0.01).unwrap();
        assert!(faces.len() == 1 && near(faces[0].area), "faces: {faces:?}");
        let tess = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().area;
        assert!(near(tess), "measuring mesh: {tess}");
    }

    /// Three sides: a quarter disc of radius 10 (two radii and the arc) is one face with three
    /// edges, the collapsed side left out of its loop, and measures 25π by its faces and both
    /// meshes.
    #[test]
    fn a_three_sided_patch_is_one_face_with_three_edges() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let r = 10.0;
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: 0.0, sweep: FRAC_PI_2 };
        let x = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(r, 0.0) };
        let y = Seg2::Line { a: Vec2::new(0.0, r), b: Vec2::new(0.0, 0.0) };
        let pl = Plane::XY;
        let apex = BoundaryCurve { label: "centre".into(), source: CurveSource::Point(Vec3::ZERO), continuity: Continuity::G0, strength: 1.0 };
        let body = boundary_surface(&[sketch("arc", pl, vec![arc]), apex], &[sketch("x", pl, vec![x]), sketch("y", pl, vec![y])]).unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        assert_eq!(body.edge_count(), 3, "the collapsed side is no edge");
        let want = PI * r * r / 4.0;
        let near = |a: f64| (a - want).abs() < 0.2;
        let faces = body.faces(0.01).unwrap();
        assert!(near(faces[0].area), "faces: {faces:?}");
        let tess = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().area;
        assert!(near(tess), "measuring mesh: {tess}");
        let display = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().measure().area;
        assert!(near(display), "display mesh: {display}");
        let p = |l: &str, q: Vec3| BoundaryCurve { label: l.into(), source: CurveSource::Point(q), continuity: Continuity::G0, strength: 1.0 };
        assert!(boundary_surface(&[sketch("arc", pl, vec![arc]), p("nan", Vec3::new(f64::NAN, 0.0, 0.0))], &[]).is_err());
    }

    /// Two arcs that meet at both ends (#11878) are a lens: both side curves collapse to a point,
    /// the face has the two arcs for its edges and the two ends for its vertices, and it measures
    /// the lens's area, two segments of radius 10 over a 12 mm chord.
    #[test]
    fn two_curves_meeting_at_both_ends_are_a_lens() {
        use std::f64::consts::PI;
        let r = 10.0_f64;
        let half = 6.0_f64;
        let h = (r * r - half * half).sqrt();
        let theta = (half / r).det_asin();
        let up = Seg2::Arc { center: Vec2::new(0.0, -h), radius: r, start: PI / 2.0 + theta, sweep: -2.0 * theta };
        let down = Seg2::Arc { center: Vec2::new(0.0, h), radius: r, start: -PI / 2.0 - theta, sweep: 2.0 * theta };
        let pl = Plane::XY;
        let body = boundary_surface(&[sketch("up", pl, vec![up]), sketch("down", pl, vec![down])], &[]).unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        assert_eq!(body.edge_count(), 2, "the two collapsed sides are no edges");
        let want = 2.0 * (r * r * theta - half * h);
        let faces = body.faces(0.01).unwrap();
        assert!((faces[0].area - want).abs() < 0.25, "area {} vs {want}", faces[0].area);
    }

    /// #19578: three hull sections, each a natural spline through fit points on a plane X =
    /// const, loft to one face. The bow section bends to a 34 mm radius near its foot, where its
    /// Bézier pieces meet tangent (0°) at different speeds and with a jump in the rate of change
    /// of curvature; it was refused as a sharp corner ("off by 2.09e-2 at the best fit"). Every
    /// point of every section lies on the face: within ten times the fit tolerance, which the fit
    /// meets at the points it checks.
    #[test]
    fn smooth_spline_sections_with_a_tight_bend_loft() {
        let v = Vec2::new;
        let sections: [(f64, Vec<Vec2>); 3] = [
            (0.0, vec![v(40.0, 1200.0), v(45.373332545769244, -62.868622627622926), v(17.293450399707694, -155.24526595568008), v(0.0, -160.0)]),
            (
                3000.0,
                vec![
                    v(0.0, -524.378317598476),
                    v(638.6560651833474, -421.88139234818084),
                    v(926.5359184238416, -145.54937416764426),
                    v(1187.1799350211795, 1200.0),
                ],
            ),
            (10000.0, vec![v(0.0, 0.0), v(1377.2647194380875, 394.8316231623623), v(1500.0, 1200.0)]),
        ];
        let plane = |x: f64| Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let segs = |pts: &[Vec2]| -> Vec<Seg2> {
            solidcore_ops::fit_projection::fit_beziers(pts, false)
                .unwrap()
                .into_iter()
                .map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 })
                .collect()
        };
        let curves: Vec<BoundaryCurve> =
            sections.iter().enumerate().map(|(i, (x, pts))| sketch(&format!("U{}", i + 1), plane(*x), segs(pts))).collect();
        let body = boundary_surface(&curves, &[]).unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let s = face_surface(&body);
        for (x, pts) in &sections {
            let pl = plane(*x);
            for seg in segs(pts) {
                for k in 0..=20 {
                    let p = pl.to_world(seg.point_at(k as f64 / 20.0));
                    let [u, w] = s.project(p, None, f64::INFINITY).unwrap();
                    let d = s.point([u, w]).unwrap().dist(p);
                    assert!(d < 10.0 * FIT_TOLERANCE, "{p:?} is {d} mm from the face");
                }
            }
        }
    }

    /// The angle between the two faces' normals across the edge at `p`.
    fn normal_angle(a: &ExactSurface, b: &ExactSurface, p: Vec3) -> f64 {
        let n = |s: &ExactSurface| {
            let [u, v] = s.project(p, None, f64::INFINITY).unwrap();
            let (_, su, sv) = s.derivs(u, v).unwrap();
            su.cross(sv).normalized().unwrap()
        };
        n(a).dot(n(b)).abs().clamp(0.0, 1.0).det_acos().to_degrees()
    }

    /// A G1 edge's tangent strength reaches the kernel (#24168): the loft from the sheet's edge
    /// to the line at (y, z) = (10, 5) is the quadratic section with the edge's value, the
    /// tangent `σ √125` along +y (the step's length times the strength) and the line's value, so
    /// at mid-section `y = σ √125 / 4 + 2.5` and `z = 1.25` (lines and a constant tangent are
    /// exact in the fit: to rounding). It stays tangent to the sheet. A strength out of range is
    /// refused naming the curve, and so is a strength on a curve without G1 or G2.
    #[test]
    fn a_tangent_strength_reaches_the_kernel() {
        let base = sheet();
        let edge = |g, strength| BoundaryCurve {
            label: "edge".into(),
            source: CurveSource::Edges { body: &base, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
            continuity: g,
            strength,
        };
        let far = || line3("far", Vec3::new(0.0, 10.0, 5.0), Vec3::new(10.0, 10.0, 5.0));
        let sb = face_surface(&base);
        for strength in [0.5, 2.0] {
            let loft = boundary_surface(&[edge(Continuity::G1, strength), far()], &[]).unwrap();
            let s = face_surface(&loft);
            let (mid, _, _) = s.derivs(0.5, 0.5).unwrap();
            let want = strength * 125.0_f64.sqrt() / 4.0 + 2.5;
            assert!((mid.y - want).abs() < 1e-9 && (mid.z - 1.25).abs() < 1e-9, "{strength}: {mid:?}, want y = {want}");
            for k in 0..=10 {
                let a = normal_angle(&sb, &s, Vec3::new(k as f64, 0.0, 0.0));
                assert!(a < 0.1, "strength {strength}, x = {k}: {a}°");
            }
        }
        let e = boundary_surface(&[edge(Continuity::G1, 5.0), far()], &[]).unwrap_err();
        assert_eq!(e.to_string(), KernelError::Invalid("edge: the tangent strength must be a number from 0.1 to 3, not 5".into()).to_string());
        let e = boundary_surface(&[edge(Continuity::G0, 0.5), far()], &[]).unwrap_err();
        assert_eq!(e.to_string(), KernelError::Invalid("edge: a tangent strength applies only to a curve with G1 or G2".into()).to_string());
        // To a line in the sheet's plane the step runs along the tangent: the section stops at
        // the line at strength 2 (`y' = 10 (σ + 2 (1 − σ) v)`) and turns back over itself past
        // it, so 3 folds and 1.9 is the largest in tenths that fits.
        let flat = || line3("flat", Vec3::new(0.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 0.0));
        let e = boundary_surface(&[edge(Continuity::G1, 3.0), flat()], &[]).unwrap_err();
        assert_eq!(
            e.to_string(),
            KernelError::Invalid("edge: a tangent strength of 3 would fold the surface; try a lower strength, about 1.9".into()).to_string()
        );
        assert!(boundary_surface(&[edge(Continuity::G1, 1.9), flat()], &[]).is_ok());
    }

    /// G1 against a flat sheet's open edge: a loft from the edge to a line above, and a patch
    /// whose sides are arcs leaving the sheet tangent to it. The normals across the shared edge
    /// agree within 0.1°; the patch joins the sheet into one surface body.
    #[test]
    fn g1_meets_the_sheet_tangent() {
        let base = sheet();
        let edge = |g| BoundaryCurve {
            label: "edge".into(),
            source: CurveSource::Edges { body: &base, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
            continuity: g,
            strength: 1.0,
        };
        let far = || line3("far", Vec3::new(0.0, 10.0, 5.0), Vec3::new(10.0, 10.0, 5.0));
        let loft = boundary_surface(&[edge(Continuity::G1), far()], &[]).unwrap();
        let plain = boundary_surface(&[edge(Continuity::G0), far()], &[]).unwrap();
        let (sb, sl, sp) = (face_surface(&base), face_surface(&loft), face_surface(&plain));
        for k in 0..=10 {
            let p = Vec3::new(k as f64, 0.0, 0.0);
            let a = normal_angle(&sb, &sl, p);
            assert!(a < 0.1, "G1 at x = {k}: {a}°");
        }
        assert!(normal_angle(&sb, &sp, Vec3::new(5.0, 0.0, 0.0)) > 10.0, "G0 has a crease");
        // Arcs in x = 0 and x = 10 from the edge, tangent to the sheet, up to the far line.
        let arc_plane = |x: f64| Plane::new(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let arc = Seg2::Arc { center: Vec2::new(0.0, 12.5), radius: 12.5, start: -std::f64::consts::FRAC_PI_2, sweep: 0.927_295_218_001_612_2 };
        let patch = boundary_surface(
            &[edge(Continuity::G1), far()],
            &[sketch("left", arc_plane(0.0), vec![arc]), sketch("right", arc_plane(10.0), vec![arc])],
        )
        .unwrap();
        let spa = face_surface(&patch);
        for k in 0..=10 {
            let a = normal_angle(&sb, &spa, Vec3::new(k as f64, 0.0, 0.0));
            assert!(a < 0.1, "G1 patch at x = {k}: {a}°");
        }
        let joined = boundary_join(&base, &patch).unwrap();
        assert_eq!(joined.face_count(), 2);
        assert!(
            boundary_join(&base, &boundary_surface(&[far(), line3("other", Vec3::new(0.0, 20.0, 5.0), Vec3::new(10.0, 20.0, 5.0))], &[]).unwrap())
                .is_err()
        );
    }

    /// #23840: Tangent on a curve and a cross curve that meet at a corner. An L-shaped flat sheet
    /// with a square notch, the notch's two edges G1 (one a curve, one a cross curve) and two
    /// lines closing it: the patch is the flat square z = 0 from (20, 20) to (40, 40), tangent to
    /// the sheet along both edges. It was refused: "continuity conditions on curves of both
    /// directions".
    #[test]
    fn tangent_on_a_curve_and_a_cross_curve_that_meet_at_a_corner() {
        let l = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(40.0, 0.0),
            Vec2::new(40.0, 20.0),
            Vec2::new(20.0, 20.0),
            Vec2::new(20.0, 40.0),
            Vec2::new(0.0, 40.0),
        ]);
        let sheet = patch_region(&Plane::XY, &Region2 { outer: l, holes: vec![] }).unwrap();
        let edge = |at: Vec3| BoundaryCurve {
            label: "notch".into(),
            source: CurveSource::Edges { body: &sheet, at: vec![at] },
            continuity: Continuity::G1,
            strength: 1.0,
        };
        let body = boundary_surface(
            &[edge(Vec3::new(30.0, 20.0, 0.0)), line3("top", Vec3::new(20.0, 40.0, 0.0), Vec3::new(40.0, 40.0, 0.0))],
            &[edge(Vec3::new(20.0, 30.0, 0.0)), line3("side", Vec3::new(40.0, 20.0, 0.0), Vec3::new(40.0, 40.0, 0.0))],
        )
        .unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let s = face_surface(&body);
        let [[u0, u1], [v0, v1]] = body.record().faces[0].domain;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for i in 0..=10 {
            for j in 0..=10 {
                let q = s.point([u0 + (u1 - u0) * i as f64 / 10.0, v0 + (v1 - v0) * j as f64 / 10.0]).unwrap();
                assert!(q.z.abs() < 1e-9, "{q:?} off the sheet's plane");
                assert!((20.0 - 1e-6..=40.0 + 1e-6).contains(&q.x) && (20.0 - 1e-6..=40.0 + 1e-6).contains(&q.y), "{q:?} outside the notch");
                lo = [lo[0].min(q.x), lo[1].min(q.y)];
                hi = [hi[0].max(q.x), hi[1].max(q.y)];
            }
        }
        // The grid includes the domain's corners, which are the square's corners: the patch
        // fills the whole notch, not a smaller square inside it.
        assert!(lo.iter().all(|c| (c - 20.0).abs() < 1e-6) && hi.iter().all(|c| (c - 40.0).abs() < 1e-6), "sampled extent {lo:?} to {hi:?}");
        let base = face_surface(&sheet);
        for k in 0..=10 {
            let t = 20.0 + 2.0 * k as f64;
            for p in [Vec3::new(t, 20.0, 0.0), Vec3::new(20.0, t, 0.0)] {
                let a = normal_angle(&base, &s, p);
                assert!(a < 0.01, "{a}° off the sheet at {p:?}");
            }
        }
    }

    /// Normal curvature of `s` at the point nearest `p` in the direction `w` (projected into the
    /// tangent plane), signed against the unit normal `n`.
    fn normal_curvature(s: &ExactSurface, p: Vec3, w: Vec3, n: Vec3) -> f64 {
        let [u, v] = s.project(p, None, f64::INFINITY).unwrap();
        let (_, su, sv) = s.derivs(u, v).unwrap();
        let (suu, suv, svv) = s.second(u, v).unwrap();
        let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let (l, m, nn) = (suu.dot(n), suv.dot(n), svv.dot(n));
        let (p1, q1) = (w.dot(su), w.dot(sv));
        let det = e * g - f * f;
        let (a, b) = ((p1 * g - q1 * f) / det, (q1 * e - p1 * f) / det);
        (l * a * a + 2.0 * m * a * b + nn * b * b) / (e * a * a + 2.0 * f * a * b + g * b * b)
    }

    /// G2 against a real cylinder's open edge (R = 10, the face below the edge): across the edge
    /// the surface's normal curvature is the cylinder's, −1/R about its outward normal, within
    /// 0.1 % — also when the far curve is sheared along the edge, so that the surface's own
    /// cross direction leans. With G1 alone it is not.
    #[test]
    fn g2_matches_a_cylinder_across_its_edge() {
        let r = 10.0;
        let pl = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 };
        let cyl = crate::extrude_sheet(&pl, &[vec![arc]], 0.0, 10.0).unwrap();
        let sc = face_surface(&cyl);
        let made = |g, shear: f64| {
            let edge = BoundaryCurve {
                label: "rim".into(),
                source: CurveSource::Edges { body: &cyl, at: vec![Vec3::new(5.0, r, 0.0)] },
                continuity: g,
                strength: 1.0,
            };
            let top = line3("top", Vec3::new(shear, 3.0, 12.0), Vec3::new(10.0 + shear, 3.0, 12.0));
            face_surface(&boundary_surface(&[edge, top], &[]).unwrap())
        };
        for shear in [0.0, 5.0] {
            let sm = made(Continuity::G2, shear);
            for k in 1..=9 {
                let p = Vec3::new(k as f64, r, 0.0);
                let kc = normal_curvature(&sc, p, Vec3::Z, Vec3::Y);
                assert!((kc + 1.0 / r).abs() < 1e-9, "the cylinder's own curvature: {kc}");
                let km = normal_curvature(&sm, p, Vec3::Z, Vec3::Y);
                assert!((km - kc).abs() < 1e-3 / r, "shear {shear}, x = {k}: {km} across the edge where the cylinder has {kc}");
                // Along the edge both are straight.
                assert!(normal_curvature(&sm, p, Vec3::X, Vec3::Y).abs() < 1e-6);
                assert!(normal_angle(&sc, &sm, p) < 0.1);
            }
        }
        let g1 = made(Continuity::G1, 0.0);
        let k1 = normal_curvature(&g1, Vec3::new(5.0, r, 0.0), Vec3::Z, Vec3::Y);
        assert!((k1 + 1.0 / r).abs() > 0.1 / r, "G1 alone does not carry the curvature: {k1}");
    }

    /// G3 and G4 are more than a network holds: refused, naming the curve, never a panic.
    #[test]
    fn g3_is_not_supported() {
        let base = sheet();
        for g in [Continuity::G3, Continuity::G4] {
            let edge = BoundaryCurve {
                label: "edge".into(),
                source: CurveSource::Edges { body: &base, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
                continuity: g,
                strength: 1.0,
            };
            let e = boundary_surface(&[edge, line3("far", Vec3::new(0.0, 10.0, 5.0), Vec3::new(10.0, 10.0, 5.0))], &[]).unwrap_err();
            assert!(e.to_string().contains("not supported yet") && e.to_string().contains("edge") && e.to_string().contains(g.as_str()), "{e}");
        }
    }

    /// Refusals: G1 on a sketch curve, on an edge between two faces, curves that miss.
    #[test]
    fn bad_boundaries_are_refused() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let edge = BoundaryCurve {
            label: "edge".into(),
            source: CurveSource::Edges { body: &cube, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
            continuity: Continuity::G1,
            strength: 1.0,
        };
        let far = line3("far", Vec3::new(0.0, 10.0, 15.0), Vec3::new(10.0, 10.0, 15.0));
        let e = boundary_surface(&[edge, far], &[]).unwrap_err();
        assert!(e.to_string().contains("open edge"), "{e}");
        let mut tangent = line3("t", Vec3::ZERO, Vec3::X);
        tangent.continuity = Continuity::G1;
        assert!(boundary_surface(&[tangent, line3("b", Vec3::Y, Vec3::new(1.0, 1.0, 0.0))], &[]).is_err());
        let miss = boundary_surface(
            &[line3("a", Vec3::ZERO, Vec3::X * 10.0), line3("b", Vec3::Y * 10.0, Vec3::new(10.0, 10.0, 0.0))],
            &[line3("c", Vec3::ZERO, Vec3::Y * 10.0), line3("d", Vec3::new(10.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 2.0))],
        )
        .unwrap_err();
        assert!(miss.to_string().contains("don't meet"), "{miss}");
        let pts = BoundaryCurve { label: "p".into(), source: CurveSource::Points(vec![Vec3::ZERO; 3]), continuity: Continuity::G0, strength: 1.0 };
        assert!(boundary_surface(&[pts, line3("b", Vec3::Y, Vec3::new(1.0, 1.0, 0.0))], &[]).is_err());
        let nan = BoundaryCurve {
            label: "n".into(),
            source: CurveSource::Points(vec![Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)]),
            continuity: Continuity::G0,
            strength: 1.0,
        };
        assert!(boundary_surface(&[nan, line3("b", Vec3::Y, Vec3::new(1.0, 1.0, 0.0))], &[]).is_err());
    }

    /// Sketch segments of no length (one between two others, one at the end) in a curve inside
    /// the network are left out of their chain, as the chain measured by length always passed
    /// over them: the loft is the one without them. A side's curves are proved against the face
    /// without them too: the square with one is the square without it (#24162). A chain of
    /// nothing but such segments has no length. A segment the curve maker refuses (an arc
    /// turning more than once) is refused naming its curve.
    #[test]
    fn sketch_segments_of_no_length_are_left_out() {
        let seg = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let far = || line3("far", Vec3::new(0.0, 10.0, 5.0), Vec3::new(10.0, 10.0, 5.0));
        let dotted = vec![seg([0.0, 0.0], [5.0, 0.0]), seg([5.0, 0.0], [5.0, 0.0]), seg([5.0, 0.0], [10.0, 0.0]), seg([10.0, 0.0], [10.0, 0.0])];
        let near = || line3("near", Vec3::new(0.0, -10.0, -5.0), Vec3::new(10.0, -10.0, -5.0));
        let with = boundary_surface(&[near(), sketch("dotted", Plane::XY, dotted), far()], &[]).unwrap();
        let plain = vec![seg([0.0, 0.0], [5.0, 0.0]), seg([5.0, 0.0], [10.0, 0.0])];
        let without = boundary_surface(&[near(), sketch("plain", Plane::XY, plain), far()], &[]).unwrap();
        assert_eq!(with.record().faces[0].surface, without.record().faces[0].surface);
        // A side's curve: the square (0,0)–(10,0)–(10,10)–(0,10) with a line of no length at
        // the end of its first side is the flat square, as without it (#24162).
        let square = |first: Vec<Seg2>| {
            let u = [sketch("u1", Plane::XY, first), sketch("u2", Plane::XY, vec![seg([0.0, 10.0], [10.0, 10.0])])];
            let v = [sketch("v1", Plane::XY, vec![seg([0.0, 0.0], [0.0, 10.0])]), sketch("v2", Plane::XY, vec![seg([10.0, 0.0], [10.0, 10.0])])];
            boundary_surface(&u, &v)
        };
        let with = square(vec![seg([0.0, 0.0], [10.0, 0.0]), seg([10.0, 0.0], [10.0, 0.0])]).unwrap();
        let without = square(vec![seg([0.0, 0.0], [10.0, 0.0])]).unwrap();
        assert_eq!(with.record(), without.record());
        let e = boundary_surface(&[sketch("dot", Plane::XY, vec![seg([1.0, 1.0], [1.0, 1.0])]), far()], &[]).unwrap_err();
        assert_eq!(e.to_string(), KernelError::Invalid("dot has no length".into()).to_string());
        let spin = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 3.0 * std::f64::consts::PI };
        let e = boundary_surface(&[sketch("spin", Plane::XY, vec![spin]), far()], &[]).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.starts_with("spin: ")), "{e:?}");
    }

    /// The refusals of a curve's source in the words the boundary surface has always used:
    /// a sketch curve that cannot be evaluated is that curve, an edge chain's is one of its edges;
    /// a curve the kernel cannot make names the curve and why, as do a face beside it and 3D
    /// points no smooth curve follows.
    #[test]
    fn source_refusals_name_the_curve() {
        let base = sheet();
        let seg = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) };
        let u = [
            sketch("s", Plane::XY, vec![seg]),
            BoundaryCurve {
                label: "e".into(),
                source: CurveSource::Edges { body: &base, at: vec![Vec3::new(5.0, 0.0, 0.0)] },
                continuity: Continuity::G1,
                strength: 1.0,
            },
            line3("p", Vec3::ZERO, Vec3::X),
        ];
        let text = |index: usize, problem: SourceRefusal| {
            let e = describe_source(CurveId { family: Family::U, index }, problem, &u, &[]);
            (matches!(e, KernelError::Invalid(_)), e.to_string())
        };
        let invalid = |m: &str| (true, KernelError::Invalid(m.into()).to_string());
        assert_eq!(text(0, SourceRefusal::NotEvaluated), invalid("s can't be evaluated"));
        assert_eq!(text(1, SourceRefusal::NotEvaluated), invalid("e: an edge can't be evaluated"));
        assert_eq!(text(1, SourceRefusal::Refused("why")), invalid("e: why"));
        assert_eq!(text(2, SourceRefusal::NotFollowed("why")), invalid("p can't be followed smoothly: why"));
        let (is_invalid, face) = text(1, SourceRefusal::FaceRefused("why"));
        assert!(!is_invalid && face.contains("e") && face.contains("why"), "{face}");
        // A panic the ops session caught stays internal, as in the other kernel wrappers.
        let e = ops_error(solidcore_ops::Error::Internal("network::boundary_surface: boom".into()), &u, &[]);
        assert!(matches!(&e, KernelError::Internal(m) if m == "boundary surface: network::boundary_surface: boom"), "{e:?}");
    }

    /// Sketch arcs past a quarter turn are rational quadratics of two (180°) and three (270°)
    /// spans, run by a fraction of their parameter, which is not their angle. Of radius 300 mm:
    /// a loft between them, a four-sided patch on each (the arc at two heights and the lines
    /// between their ends: a piece of the cylinder), and a loft between the two arc edges of a
    /// sheet extruded from the 270° arc build. Every point of each arc lies on its face within
    /// ten times the fit tolerance (which the fit meets at the points it checks), and the
    /// patches and the edge loft lie on the cylinder within that too.
    #[test]
    fn arcs_past_a_quarter_turn_build_on_their_circle() {
        use std::f64::consts::PI;
        let r = 300.0;
        let arc = |sweep: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: 0.0, sweep };
        let (low, high) = (Plane::XY, Plane::XY.offset(200.0));
        let on_face = |body: &Body, sweep: f64, z: f64| {
            let s = face_surface(body);
            for k in 0..=90 {
                let a = sweep * k as f64 / 90.0;
                let p = Vec3::new(r * a.det_cos(), r * a.det_sin(), z);
                let [u, w] = s.project(p, None, f64::INFINITY).unwrap();
                let d = s.point([u, w]).unwrap().dist(p);
                assert!(d < 10.0 * FIT_TOLERANCE, "sweep {sweep}: {p:?} is {d} mm from the face");
            }
        };
        let on_cylinder = |body: &Body| {
            let s = face_surface(body);
            let [[u0, u1], [v0, v1]] = body.record().faces[0].domain;
            for i in 0..=40 {
                for j in 0..=10 {
                    let q = s.point([u0 + (u1 - u0) * i as f64 / 40.0, v0 + (v1 - v0) * j as f64 / 10.0]).unwrap();
                    let off = (q.x.det_hypot(q.y) - r).abs();
                    assert!(off < 10.0 * FIT_TOLERANCE, "{q:?} is {off} mm off the cylinder");
                }
            }
        };
        let loft = boundary_surface(&[sketch("half", low, vec![arc(PI)]), sketch("three", high, vec![arc(1.5 * PI)])], &[]).unwrap();
        on_face(&loft, PI, 0.0);
        on_face(&loft, 1.5 * PI, 200.0);
        for sweep in [PI, 1.5 * PI] {
            let end = Vec3::new(r * sweep.det_cos(), r * sweep.det_sin(), 0.0);
            let patch = boundary_surface(
                &[sketch("low", low, vec![arc(sweep)]), sketch("high", high, vec![arc(sweep)])],
                &[line3("start", Vec3::new(r, 0.0, 0.0), Vec3::new(r, 0.0, 200.0)), line3("end", end, end + Vec3::new(0.0, 0.0, 200.0))],
            )
            .unwrap();
            on_face(&patch, sweep, 0.0);
            on_face(&patch, sweep, 200.0);
            on_cylinder(&patch);
        }
        let wall = crate::extrude_sheet(&low, &[vec![arc(1.5 * PI)]], 0.0, 200.0).unwrap();
        let at = |z: f64| Vec3::new(r * (0.75 * PI).det_cos(), r * (0.75 * PI).det_sin(), z);
        let rim = |l: &str, z: f64| BoundaryCurve {
            label: l.into(),
            source: CurveSource::Edges { body: &wall, at: vec![at(z)] },
            continuity: Continuity::G0,
            strength: 1.0,
        };
        let edged = boundary_surface(&[rim("bottom", 0.0), rim("top", 200.0)], &[]).unwrap();
        on_face(&edged, 1.5 * PI, 0.0);
        on_face(&edged, 1.5 * PI, 200.0);
        on_cylinder(&edged);
    }

    /// A half cylinder stitched from two quarter walls of one circle is one face to the user, its
    /// two pieces split only by a seam, and each rim one edge the seam cuts in two (#27910). A
    /// pick on either piece of a rim takes the whole rim: the surface between the two rims is
    /// the half cylinder, whichever quarter was picked, not a surface from one quarter of a rim.
    #[test]
    fn a_rim_cut_by_a_seam_is_taken_whole_from_a_pick_on_one_piece() {
        use std::f64::consts::PI;
        let (r, h) = (300.0, 200.0);
        let quarter = |start: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start, sweep: 0.5 * PI };
        let part = |start: f64| crate::extrude_sheet(&Plane::XY, &[vec![quarter(start)]], 0.0, h).unwrap();
        let wall = crate::stitch(&[&part(0.0), &part(0.5 * PI)], 1e-6).unwrap();
        assert_eq!(crate::merged_topology(&wall).unwrap().faces, 1, "one face to the user");
        let at = |a: f64, z: f64| Vec3::new(r * a.det_cos(), r * a.det_sin(), z);
        assert_ne!(
            crate::surfaces::edge_near(&wall, at(0.25 * PI, 0.0)),
            crate::surfaces::edge_near(&wall, at(0.75 * PI, 0.0)),
            "the seam cuts the rim in two"
        );
        for picked in [0.25 * PI, 0.75 * PI] {
            let rim = |l: &str, z: f64| BoundaryCurve {
                label: l.into(),
                source: CurveSource::Edges { body: &wall, at: vec![at(picked, z)] },
                continuity: Continuity::G0,
                strength: 1.0,
            };
            let made = boundary_surface(&[rim("bottom", 0.0), rim("top", h)], &[]).unwrap();
            // Half a turn of the cylinder: π r h.
            let area: f64 = made.faces(0.01).unwrap().iter().map(|f| f.area).sum();
            assert!((area - PI * r * h).abs() < 1e-3 * PI * r * h, "picked at {picked}: area {area}");
            let faces: Vec<ExactSurface> = made.record().faces.iter().map(|f| ExactSurface::new(&f.surface).unwrap()).collect();
            for z in [0.0, h] {
                for k in 0..=90 {
                    let p = at(PI * k as f64 / 90.0, z);
                    let d = faces
                        .iter()
                        .filter_map(|s| s.project(p, None, f64::INFINITY).and_then(|uv| s.point(uv)).map(|q| q.dist(p)))
                        .fold(f64::INFINITY, f64::min);
                    assert!(d < 10.0 * FIT_TOLERANCE, "picked at {picked}: {p:?} is {d} mm from the surface");
                }
            }
        }
    }

    /// The surface of `b`'s one face at `k × k` points of its domain, and the face's edge and
    /// vertex counts.
    fn tube_points(b: &Body, k: usize) -> (Vec<Vec3>, usize, usize) {
        let r = b.record();
        assert_eq!(r.faces.len(), 1);
        let s = face_surface(b);
        let [[u0, u1], [v0, v1]] = r.faces[0].domain;
        let mut out = Vec::new();
        for i in 0..=k {
            for j in 0..=k {
                let (x, y) = (i as f64 / k as f64, j as f64 / k as f64);
                out.push(s.point([u0 + (u1 - u0) * x, v0 + (v1 - v0) * y]).unwrap());
            }
        }
        (out, r.edges.len(), r.vertices.len())
    }

    /// #34061: the issue's tube. Two sketch circles of radius 10 on XY at z = 0 and z = 20, and
    /// four 3D lines on the cylinder joining them at 0°, 90°, 180° and 270°: the Gordon surface
    /// is the skin of the two rings, the cylinder itself to the fit (the kernel's test derives
    /// it), so every point of the face is 10 from the z-axis within the fit's 1e-4, at a height
    /// in [0, 20]. The face closes round on one seam edge (the first line), with a ring edge
    /// from each of the two seam vertices back to itself: three edges, two vertices, and the
    /// kernel's check passes it. Its area is 2π · 10 · 20 = 1256.637 mm²; measured on its
    /// facets at a chord of 0.001 mm, which are inscribed in the circle, it reads low by at
    /// most the polygon's share δ / (3r) (with `δ` the sag, the side of a facet subtends
    /// `θ` with `r θ² / 8 = δ`, and its width over the arc is `1 − θ² / 24`): 0.042 mm².
    #[test]
    fn a_tube_of_two_circles_and_four_lines_is_the_cylinder() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
        let lines: Vec<BoundaryCurve> =
            [0.0, 90.0, 180.0, 270.0].iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, 20.0))).collect();
        let body = boundary_surface(&[sketch("R0", Plane::XY, vec![circle]), sketch("R1", Plane::XY.offset(20.0), vec![circle])], &lines).unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE && p.z > -FIT_TOLERANCE && p.z < 20.0 + FIT_TOLERANCE, "{p:?}");
        }
        let want = 2.0 * PI * 10.0 * 20.0;
        let area: f64 = body.faces(0.001).unwrap().iter().map(|f| f.area).sum();
        assert!(area <= want + 1e-3 && want - area <= 0.042 + 1e-3, "area {area}");
        // the seam is the first line: its edge runs from (10, 0, 0) to (10, 0, 20)
        let seam = body.record().edges.iter().any(|e| {
            let ends = e.vertices.map(|v| body.record().vertices[v as usize].point);
            let near = |p: [f64; 3], q: Vec3| Vec3::new(p[0], p[1], p[2]).dist(q) < CROSS_TOLERANCE;
            (near(ends[0], at(0.0, 0.0)) && near(ends[1], at(0.0, 20.0))) || (near(ends[1], at(0.0, 0.0)) && near(ends[0], at(0.0, 20.0)))
        });
        assert!(seam, "{:?}", body.record().vertices);
    }

    /// #40425: a tube's lines across that run past its end rings by `past`, at one end or both, give
    /// the tube they give when they end on the rings. The rings have radius 8 at z = 0 and 9.5 at
    /// z = 15 and the lines lie on the cone through both, so every point of the face is
    /// 8 + z / 10 from the z-axis within the fit's 1e-4 (times cos of the cone's slope, under 1), at
    /// a height in [0, 15]: the parts past the rings make no surface. The area is the cone's,
    /// π (8 + 9.5) √(15² + 1.5²) = 828.785 mm². The seam's edge says how far the line is from it.
    /// A line 0.5 mm off the cone at both rings meets neither and is still refused.
    #[test]
    fn a_tube_stops_at_its_end_rings_where_a_line_runs_past_them() {
        use std::f64::consts::PI;
        let circle = |radius: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: 0.0, sweep: 2.0 * PI };
        let rings = || [sketch("R0", Plane::XY, vec![circle(8.0)]), sketch("R1", Plane::XY.offset(15.0), vec![circle(9.5)])];
        let at = |angle: f64, z: f64| Vec3::new((8.0 + 0.1 * z) * angle.det_cos(), (8.0 + 0.1 * z) * angle.det_sin(), z);
        let want = PI * 17.5 * (15.0_f64 * 15.0 + 1.5 * 1.5).sqrt();
        for n in 1..=3 {
            for (below, above) in [(0.0, 0.0), (0.3, 0.3), (0.6, 0.6), (3.0, 3.0), (0.0, 8.0), (8.0, 0.0)] {
                let case = format!("{n} lines, {below} below and {above} above");
                let lines: Vec<BoundaryCurve> = (0..n)
                    .map(|i| {
                        let angle = 0.3 + 2.0 * PI * f64::from(i) / f64::from(n);
                        line3(&format!("w{}", i + 1), at(angle, -below), at(angle, 15.0 + above))
                    })
                    .collect();
                let body = boundary_surface(&rings(), &lines).unwrap_or_else(|e| panic!("{case}: {e}"));
                let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
                assert!(check.is_valid(), "{case}: {check}");
                let (points, edges, vertices) = tube_points(&body, 48);
                assert_eq!((edges, vertices), (3, 2), "{case}: two rings and a seam");
                for p in points {
                    let off = p.x.det_hypot(p.y) - (8.0 + 0.1 * p.z);
                    assert!(off.abs() < 2.0 * FIT_TOLERANCE && p.z > -FIT_TOLERANCE && p.z < 15.0 + FIT_TOLERANCE, "{case}: {p:?}");
                }
                let area: f64 = body.faces(0.001).unwrap().iter().map(|f| f.area).sum();
                assert!((area - want).abs() < 0.05, "{case}: area {area}, not {want}");
                assert!(widest(&body) <= 2.0 * CROSS_TOLERANCE, "{case}: a tolerance of {}", widest(&body));
            }
        }
        let off = |z: f64| at(0.3, z) + Vec3::new(0.5, 0.0, 0.0);
        assert!(boundary_surface(&rings(), &[line3("w1", off(-3.0), off(18.0))]).is_err(), "a line that misses the rings");
    }

    /// Two pipes of radius 10, z in [−10, 0] and [20, 30]: the tube between the top rim of one and
    /// the bottom rim of the other, each a closed chain of one edge, is the cylinder between
    /// them (a loft of two rings, as the kernel's test derives), area 2π · 10 · 20, read on facets
    /// as above. Tangent continuity on a rim is not built yet: refused by name.
    #[test]
    fn a_tube_between_two_pipe_rims_is_the_cylinder() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let low = crate::extrude_sheet(&Plane::XY, &[vec![circle]], -10.0, 0.0).unwrap();
        let high = crate::extrude_sheet(&Plane::XY, &[vec![circle]], 20.0, 30.0).unwrap();
        fn rim<'a>(l: &str, body: &'a Body, z: f64, continuity: Continuity) -> BoundaryCurve<'a> {
            BoundaryCurve { label: l.into(), source: CurveSource::Edges { body, at: vec![Vec3::new(0.0, 10.0, z)] }, continuity, strength: 1.0 }
        }
        let (low, high) = (&low, &high);
        let body = boundary_surface(&[rim("low", low, 0.0, Continuity::G0), rim("high", high, 20.0, Continuity::G0)], &[]).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, ..) = tube_points(&body, 48);
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE, "{p:?}");
        }
        let want = 2.0 * PI * 10.0 * 20.0;
        let area: f64 = body.faces(0.001).unwrap().iter().map(|f| f.area).sum();
        assert!(area <= want + 1e-3 && want - area <= 0.042 + 1e-3, "area {area}");
        let err = boundary_surface(&[rim("low", low, 0.0, Continuity::G1), rim("high", high, 20.0, Continuity::G0)], &[]).unwrap_err();
        assert_eq!(
            err,
            KernelError::Invalid("not supported yet: low is closed: Tangent or Curvature continuity on a closed curve; set it to Position".into())
        );
    }

    /// A tube joined to a pipe. The pipe: a sketch circle of radius 10 extruded over z in
    /// [−10, 0], one face with its two rims (closed edges, each one vertex at the arc's start
    /// (10, 0, z)) and its seam: three edges. The tube: from the pipe's top rim (a closed chain of
    /// one edge, G0) to a sketch circle at z = 20, with one line across at 90°, (0, 10, 0) to
    /// (0, 10, 20), so its seam is that line, a quarter turn from the rim's vertex. Its bottom ring
    /// is split at the rim's vertex (a join shares the body's edges one for one): two edges there,
    /// one top ring, one seam, four edges on three vertices. Sewn, the pipe's rim is split at the
    /// tube's seam vertex in turn (3 + 1 edges), and the two halves are shared: 4 + 4 − 2 = 6
    /// edges, two faces, open only at the pipe's bottom rim and the tube's top ring. The whole is
    /// the cylinder r = 10 over z in [−10, 20], area 2π · 10 · 30 = 1884.956 mm², read on facets
    /// as above: low by at most δ / (3r) of it, 0.063 mm².
    #[test]
    fn a_tube_on_a_pipe_rim_joins_the_pipe() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let pipe = crate::extrude_sheet(&Plane::XY, &[vec![circle]], -10.0, 0.0).unwrap();
        assert_eq!(pipe.edge_count(), 3, "two rims and a seam");
        let rim = BoundaryCurve {
            label: "rim".into(),
            source: CurveSource::Edges { body: &pipe, at: vec![Vec3::new(-10.0, 0.0, 0.0)] },
            continuity: Continuity::G0,
            strength: 1.0,
        };
        let tube = boundary_surface(
            &[rim, sketch("top", Plane::XY.offset(20.0), vec![circle])],
            &[line3("across", Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 20.0))],
        )
        .unwrap();
        assert_eq!((tube.edge_count(), tube.record().vertices.len()), (4, 3), "a bottom ring in two, a top ring, a seam");
        let joined = boundary_join(&pipe, &tube).unwrap();
        let check = joined.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        assert_eq!(joined.face_count(), 2);
        assert_eq!(joined.edge_count(), 6, "the rim's two halves shared");
        assert_eq!(joined.open_edge_count().unwrap(), 2, "open at the pipe's bottom and the tube's top");
        let want = 2.0 * PI * 10.0 * 30.0;
        let area: f64 = joined.faces(0.001).unwrap().iter().map(|f| f.area).sum();
        assert!(area <= want + 1e-3 && want - area <= 0.063 + 1e-3, "area {area}");
    }

    /// A tube on a pipe's rim, as above, with its one line across `d` degrees round from the
    /// rim's vertex, either way (#35147 review), and the rim's vertex at 0° and at 37°. The tube's
    /// seam is the line, so the rim's vertex lies on the tube's bottom ring `d` from the ring's
    /// ends, nearer them than any of the samples between ([`cuts_on`]: 256 a turn, 1.4° apart).
    /// The ring is split there all the same: a bottom ring in two, a top ring and a seam, four
    /// edges on three vertices, one of them the rim's own point. Only at 0.001° (1.7e-4 mm of
    /// arc) may that piece be within the ring's tolerance, a few times the fit's 1e-4: the ring is
    /// then left whole ([`long_enough`]), three edges on two vertices. (From 0.7° down
    /// the search began at the wrong end of the ring for one side or both: three edges on two
    /// vertices, and the join was refused as sharing no edge.)
    ///
    /// Sewn, the rim is in two pieces both sheets share, six edges as above, open only at the
    /// pipe's bottom and the tube's top, and the kernel's check passes it. Where the line is
    /// nearer the vertex than the join tells points apart (`10 d < 0.01`, `d` in radians: 0.057°)
    /// the two are one vertex and the rim one edge: five edges.
    #[test]
    fn a_tube_whose_seam_is_a_hair_from_a_rims_vertex_joins_the_pipe() {
        use std::f64::consts::PI;
        for start in [0.0, 37.0] {
            for d in [0.001, 0.01, 0.07, 0.18, 0.5, 0.7, 2.0].into_iter().flat_map(|d| [d, -d]) {
                let case = format!("rim from {start}°, line {d}° on");
                let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
                let circle = |start: f64| Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: start.to_radians(), sweep: 2.0 * PI };
                let pipe = crate::extrude_sheet(&Plane::XY, &[vec![circle(start)]], -10.0, 0.0).unwrap();
                let rim = BoundaryCurve {
                    label: "rim".into(),
                    source: CurveSource::Edges { body: &pipe, at: vec![at(start + 180.0, 0.0)] },
                    continuity: Continuity::G0,
                    strength: 1.0,
                };
                let across = line3("across", at(start + d, 0.0), at(start + d, 20.0));
                let tube = boundary_surface(&[rim, sketch("top", Plane::XY.offset(20.0), vec![circle(0.0)])], &[across])
                    .unwrap_or_else(|e| panic!("{case}: {e}"));
                let split = 10.0 * d.abs().to_radians() > widest(&tube);
                assert!(split || d.abs() < 0.002, "{case}: a tolerance of {}", widest(&tube));
                let made = (tube.edge_count(), tube.record().vertices.len());
                assert_eq!(made, if split { (4, 3) } else { (3, 2) }, "{case}: a bottom ring in two where that is long enough, a top ring, a seam");
                for want in [at(start, 0.0), at(start + d, 0.0), at(start + d, 20.0)].into_iter().skip(usize::from(!split)) {
                    let near = |v: &solidcore_record::brep::Vertex| Vec3::new(v.point[0], v.point[1], v.point[2]).dist(want);
                    let nearest = tube.record().vertices.iter().map(near).fold(f64::INFINITY, f64::min);
                    assert!(nearest <= 2.0 * FIT_TOLERANCE, "{case}: no vertex at {want:?}, the nearest {nearest} away");
                }
                let joined = boundary_join(&pipe, &tube).unwrap_or_else(|e| panic!("{case}: {e}"));
                let check = joined.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
                assert!(check.is_valid(), "{case}: {check}");
                assert_eq!(joined.face_count(), 2, "{case}");
                assert_eq!(joined.edge_count(), if d.abs() < 0.05 { 5 } else { 6 }, "{case}: the rim shared");
                assert_eq!(joined.open_edge_count().unwrap(), 2, "{case}: open at the pipe's bottom and the tube's top");
            }
        }
    }

    /// A tube on a tiny pipe's rim (#35147 review): radius 0.05, its line across 0.001° round from
    /// the rim's vertex, either way. The arc between the two is `0.05 · 0.001 · π/180` = 8.7e-7 mm,
    /// shorter than any edge's tolerance (1e-5 mm at least, [`default_tolerance`]; 2e-5 on a tube
    /// 20 long), so the two are one point to the body: an edge there would lie wholly inside its
    /// own vertices. The bottom ring is not split: two rings and a seam, three edges on two
    /// vertices. Joined, the rim is one edge both sheets share: 3 + 3 - 1 = 5 edges, open at the
    /// pipe's bottom and the tube's top. At 0.5 mm the arc is 8.7e-6 mm, the same. No edge of
    /// either body is shorter than its tolerance, and the kernel's check passes both.
    ///
    /// Every case is run and what is wrong with each listed together, so that a failure says
    /// whether a short edge also fails the check.
    #[test]
    fn a_tiny_tube_on_a_pipe_rim_has_no_edge_shorter_than_its_tolerance() {
        use std::f64::consts::PI;
        let mut wrong: Vec<String> = Vec::new();
        for (radius, d) in [(0.05, 0.001), (0.05, -0.001), (0.5, 0.001), (0.5, -0.001)] {
            let at = |deg: f64, z: f64| Vec3::new(radius * deg.to_radians().det_cos(), radius * deg.to_radians().det_sin(), z);
            let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start: 0.0, sweep: 2.0 * PI };
            let pipe = crate::extrude_sheet(&Plane::XY, &[vec![circle]], -10.0, 0.0).unwrap();
            let rim = BoundaryCurve {
                label: "rim".into(),
                source: CurveSource::Edges { body: &pipe, at: vec![at(180.0, 0.0)] },
                continuity: Continuity::G0,
                strength: 1.0,
            };
            let across = line3("across", at(d, 0.0), at(d, 20.0));
            let tube = boundary_surface(&[rim, sketch("top", Plane::XY.offset(20.0), vec![circle])], &[across])
                .unwrap_or_else(|e| panic!("radius {radius}, line {d}° on: {e}"));
            let joined = boundary_join(&pipe, &tube);
            let mut look = |name: &str, body: &Body, edges: usize| {
                let case = format!("radius {radius}, line {d}° on, {name}");
                if body.edge_count() != edges {
                    wrong.push(format!("{case}: {} edges, not {edges}", body.edge_count()));
                }
                for e in &body.record().edges {
                    let length = solidcore_ops::curve::arc_length(e.parameters(), Some(e.interval)).unwrap();
                    if length <= e.tolerance {
                        wrong.push(format!("{case}: an edge {length:e} long, tolerance {:e}", e.tolerance));
                    }
                }
                match body.smlib().map(|b| b.check(solidcraft_smlib::CheckLevel::All)) {
                    Ok(Ok(check)) if check.is_valid() => {}
                    Ok(Ok(check)) => wrong.push(format!("{case}: the check refuses it: {check}")),
                    Ok(Err(e)) => wrong.push(format!("{case}: not checked: {e}")),
                    Err(e) => wrong.push(format!("{case}: not loaded: {e}")),
                }
            };
            look("the tube", &tube, 3);
            match &joined {
                Ok(joined) => look("joined", joined, 5),
                Err(e) => wrong.push(format!("radius {radius}, line {d}° on: not joined: {e}")),
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Rings given out of order: circles of radius 10 at z = 0, 20 and 10, with the issue's four
    /// lines from z = 0 to 20. The kernel orders the rings along the lines, so the tube's end
    /// rings are the first and second given, and each is proved as a side: the face is the
    /// cylinder between z = 0 and 20 (every point 10 from the axis within the fit, its height
    /// in [0, 20]), three edges on two vertices, area 2π · 10 · 20 read on facets as above, and
    /// the kernel's check passes it.
    #[test]
    fn rings_given_out_of_order_are_the_cylinder() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
        let lines: Vec<BoundaryCurve> =
            [0.0, 90.0, 180.0, 270.0].iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, 20.0))).collect();
        let rings = [0.0, 20.0, 10.0].map(|z| sketch(&format!("R{z}"), Plane::XY.offset(z), vec![circle]));
        let body = boundary_surface(&rings, &lines).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE && p.z > -FIT_TOLERANCE && p.z < 20.0 + FIT_TOLERANCE, "{p:?}");
        }
        let want = 2.0 * PI * 10.0 * 20.0;
        let area: f64 = body.faces(0.001).unwrap().iter().map(|f| f.area).sum();
        assert!(area <= want + 1e-3 && want - area <= 0.042 + 1e-3, "area {area}");
    }

    /// The lines across at 45°, 135°, 225° and 315°, rings at z = 0, 20 and 10: the seam is the
    /// 45° line, which crosses no ring where the ring starts (a sketch circle starts at 0°). The
    /// tube's sides are its two end rings as the kernel ordered them (z = 0 and 20) and the
    /// seam; the ring at z = 10 lies inside the face and is not one of them, so it is not
    /// proved as a side (#35147 review: proved as one, it was cut only at the face's vertices,
    /// none of which lies on it, and its piece across the seam had no bound). The face is the
    /// cylinder between z = 0 and 20, three edges on two vertices, the kernel's check passes
    /// it, and its edges' tolerance is the one the same rings given in order make, which is
    /// below twice ten times the fit (a record's tolerance is twice the proved distance, and
    /// the rings lie on the face within ten times the fit, as the tests above measure).
    #[test]
    fn a_tube_whose_seam_misses_the_ring_starts_is_the_cylinder() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
        let lines: Vec<BoundaryCurve> =
            [45.0, 135.0, 225.0, 315.0].iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, 20.0))).collect();
        let rings = |zs: [f64; 3]| zs.map(|z| sketch(&format!("R{z}"), Plane::XY.offset(z), vec![circle]));
        let body = boundary_surface(&rings([0.0, 20.0, 10.0]), &lines).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE && p.z > -FIT_TOLERANCE && p.z < 20.0 + FIT_TOLERANCE, "{p:?}");
        }
        let in_order = boundary_surface(&rings([0.0, 10.0, 20.0]), &lines).unwrap();
        assert_eq!(widest(&body), widest(&in_order));
        assert!(widest(&body) <= 20.0 * FIT_TOLERANCE, "{}", widest(&body));
    }

    /// A seam a hair from the rings' starts: the first line at 1e-4° (1.7e-5 mm round the rings
    /// from their start at 0°, about 3e-7 of the circle's parameter), the others at 90°, 180° and
    /// 270°. The seam vertex on each ring is closer to the ring's start than a side's corner
    /// may be and split it ([`SIDE_CUT_MARGIN`]), but the ring's proof is still cut there
    /// ([`RING_PROOF_MARGIN`]): proved as one piece across the seam, its bound left an edge
    /// tolerance over 1 mm, which SMLib refuses. It is the cylinder r = 10, h = 20 to the fit,
    /// three edges on two vertices, the kernel's check passes it, and its edges' tolerance stays
    /// below twice ten times the fit, as above (#35147 review).
    #[test]
    fn a_seam_a_hair_from_the_ring_starts_is_the_cylinder() {
        use std::f64::consts::PI;
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI };
        let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
        let lines: Vec<BoundaryCurve> =
            [1e-4, 90.0, 180.0, 270.0].iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, 20.0))).collect();
        let rings = [0.0, 20.0].map(|z| sketch(&format!("R{z}"), Plane::XY.offset(z), vec![circle]));
        let body = boundary_surface(&rings, &lines).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE, "{p:?}");
        }
        assert!(widest(&body) <= 20.0 * FIT_TOLERANCE, "{}", widest(&body));
    }

    /// Rings whose starts are a hair apart (#35147 kernel review): two circles r = 10 at z = 0
    /// and 20, the second's start moved round from the first's by `d` mm of arc (`d / 10` rad),
    /// `d` from 1e-9 to 1 mm (the review's seven failing offsets among them), with no lines
    /// across, one at 0° (the seam) and four at 0°, 90°, 180° and 270°. Each is the cylinder
    /// r = 10, h = 20 to the fit, a valid body that loads again from its record in SMLib, and
    /// its widest edge tolerance is the fit's: a record's tolerance is twice the proved
    /// distance, and the rings lie on the face within the fit, so twice [`FIT_TOLERANCE`], held
    /// here to three times for what a bound is over the distance it bounds. (No cut was found at
    /// the seam for some of the offsets, and the second ring, proved as one piece across it, came
    /// back as its width: an edge tolerance of 40 mm. With lines across, offsets from 9e-5 to
    /// 1e-2 were refused: the first line was read as crossing the second ring at both its ends.)
    #[test]
    fn rings_whose_starts_are_a_hair_apart_build_a_valid_tight_cylinder() {
        use std::f64::consts::PI;
        let at = |deg: f64, z: f64| Vec3::new(10.0 * deg.to_radians().det_cos(), 10.0 * deg.to_radians().det_sin(), z);
        let offsets = [1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 3e-5, 9e-5, 1e-4, 1.5e-4, 2.1e-4, 6e-4, 1e-3, 6e-3, 1e-2, 2.1e-2, 0.1, 1.0];
        for across in [&[][..], &[0.0][..], &[0.0, 90.0, 180.0, 270.0][..]] {
            let lines: Vec<BoundaryCurve> =
                across.iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, 20.0))).collect();
            for d in offsets {
                let ring = |z: f64, start: f64| {
                    sketch(
                        &format!("R{z}"),
                        Plane::XY.offset(z),
                        vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep: 2.0 * PI }],
                    )
                };
                let case = format!("{} across, offset {d:e}", lines.len());
                let body = boundary_surface(&[ring(0.0, 0.0), ring(20.0, d / 10.0)], &lines).unwrap_or_else(|e| panic!("{case}: {e}"));
                let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
                assert!(check.is_valid(), "{case}: {check}");
                let loaded = Body::from_record(body.record().clone()).unwrap_or_else(|e| panic!("{case}: {e}"));
                loaded.smlib().unwrap_or_else(|e| panic!("{case}: {e}"));
                let (points, _, _) = tube_points(&body, 24);
                for p in points {
                    assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE, "{case}: {p:?}");
                }
                assert!(widest(&body) <= 3.0 * FIT_TOLERANCE, "{case}: {}", widest(&body));
            }
        }
    }

    /// The tube of two sketch circles of radius `r` at z = 0 and `h`, with straight lines on the
    /// cylinder across at the angles `across`, checked (#35147 review of large rings):
    /// - a valid body, three edges on two vertices, that loads again from its record in SMLib;
    /// - every point `r` from the axis within the fit;
    /// - area 2πrh. Its radius is within the fit of `r`, so the area is within `FIT / r` of that,
    ///   relative, for the radius, and no more again for the slope of the fit's ripple, which
    ///   counts squared: `2 · 2πh · FIT`, and the measure's own 1e-8;
    /// - its widest edge tolerance at most three times the fit, as for the rings a hair apart
    ///   above, or the default of a face with sides that long (a millionth of `h`).
    fn assert_tube(r: f64, h: f64, across: &[f64]) {
        use std::f64::consts::PI;
        let case = format!("r {r}, h {h}, {} across", across.len());
        let circle = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: 0.0, sweep: 2.0 * PI };
        let at = |deg: f64, z: f64| Vec3::new(r * deg.to_radians().det_cos(), r * deg.to_radians().det_sin(), z);
        let lines: Vec<BoundaryCurve> = across.iter().enumerate().map(|(k, d)| line3(&format!("w{}", k + 1), at(*d, 0.0), at(*d, h))).collect();
        let rings = [0.0, h].map(|z| sketch(&format!("R{z}"), Plane::XY.offset(z), vec![circle]));
        let body = boundary_surface(&rings, &lines).unwrap_or_else(|e| panic!("{case}: {e}"));
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{case}: {check}");
        let loaded = Body::from_record(body.record().clone()).unwrap_or_else(|e| panic!("{case}: {e}"));
        loaded.smlib().unwrap_or_else(|e| panic!("{case}: {e}"));
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "{case}: two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - r).abs() < FIT_TOLERANCE, "{case}: {p:?}");
        }
        let want = 2.0 * PI * r * h;
        let area = body.smlib().unwrap().area(1e-8).unwrap();
        assert!((area - want).abs() <= 4.0 * PI * h * FIT_TOLERANCE + 1e-8 * want, "{case}: area {area}, not {want}");
        assert!(widest(&body) <= (3.0 * FIT_TOLERANCE).max(1.000_001e-6 * h), "{case}: {}", widest(&body));
    }

    /// #35147 review: short tubes of large rings. The proof of a ring stopped at a scale read from
    /// the seam's length alone, and ran out of pieces on a ring much wider than that
    /// ([`NurbsSurface::reach`]): refused from a radius of about 950 for rings 20 apart. With no lines
    /// across, the two circles' quarter points were also two breaks each, closer than a surface
    /// tells knots apart: refused as not enclosed at 1000 and as no valid spline ("knot
    /// multiplicity") at 2000.
    #[test]
    fn short_tubes_of_large_rings_are_the_cylinder() {
        for r in [1000.0, 2000.0] {
            for across in [&[][..], &[0.0][..], &[0.0, 90.0, 180.0, 270.0][..]] {
                assert_tube(r, 20.0, across);
            }
        }
        // the review's other sizes, and rings far wider than the tube is long
        for (r, h) in [(950.0, 20.0), (1250.0, 20.0), (500.0, 5.0), (5000.0, 20.0)] {
            assert_tube(r, h, &[]);
        }
    }

    /// #35147 review: tall tubes of large rings, twice as long as the radius. A whole circle was
    /// proved through one cubic, which cuts the corner its parameter's pace has at each quarter
    /// point by 1e-5 of the radius: 0.0099 at 1000, 0.020 at 2000 and 0.0496 at 5000, against
    /// the 0.01 a tube's side is allowed.
    #[test]
    fn tall_tubes_of_large_rings_are_the_cylinder() {
        for r in [1000.0, 2000.0] {
            for across in [&[][..], &[0.0][..], &[0.0, 90.0, 180.0, 270.0][..]] {
                assert_tube(r, 2.0 * r, across);
            }
        }
        assert_tube(5000.0, 10000.0, &[]);
    }

    /// The sizes that built before the two tests above were written still do, to the same checks.
    #[test]
    fn small_and_middling_tubes_are_the_cylinder() {
        for r in [0.05, 10.0, 900.0] {
            assert_tube(r, 20.0, &[]);
            assert_tube(r, 20.0, &[0.0, 90.0, 180.0, 270.0]);
        }
    }

    /// Rounded rectangles 30 × 20, two of them 20 apart (#35147 review). Their curvature jumps by
    /// one over the corner radius at eight joints, which the fit takes only on short spans.
    ///
    /// Corners of radius 5 build with no lines across and with two, halfway along the long sides.
    /// Radius 3 was refused both ways ("turns very sharply"); with no lines that was the second
    /// ring's joints, breaks a hair from the first's, and it builds now. With the two lines it is
    /// still refused in those words, and so is radius 0.5 without: the two
    /// lines are two more breaks, so the level to which the fit halves spans freely
    /// (`fit_direction` in the kernel) comes one halving sooner.
    ///
    /// What builds is a valid tube with area 20 times the perimeter `100 − 8r + 2πr`. The fit is
    /// checked at three points a span, so it is within 1.8601 of its tolerance between them
    /// (`fit_direction` derives it). That far off the curve all round, its length is
    /// off by `2π` times as much, and the area by 0.0234; twice that leaves room for the slope of
    /// the ripple. An edge's tolerance is twice its proved gap: at most 4 times the fit's.
    #[test]
    fn a_rounded_rectangle_builds_until_its_corners_turn_too_sharply() {
        use std::f64::consts::PI;
        let rounded = |r: f64| -> Vec<Seg2> {
            let (x, y) = (15.0 - r, 10.0 - r);
            let centres = [Vec2::new(x, -y), Vec2::new(x, y), Vec2::new(-x, y), Vec2::new(-x, -y)];
            let mut segs = Vec::new();
            let mut from = Vec2::new(-x, -10.0);
            for (k, center) in centres.into_iter().enumerate() {
                let arc = Seg2::Arc { center, radius: r, start: PI / 2.0 * (k as f64 - 1.0), sweep: PI / 2.0 };
                segs.push(Seg2::Line { a: from, b: arc.start() });
                segs.push(arc);
                from = arc.end();
            }
            segs
        };
        let lines = [
            line3("w1", Vec3::new(0.0, -10.0, 0.0), Vec3::new(0.0, -10.0, 20.0)),
            line3("w2", Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 20.0)),
        ];
        let rings = |r: f64| [0.0, 20.0].map(|z| sketch(&format!("R{z}"), Plane::XY.offset(z), rounded(r)));
        for (r, across) in [(5.0, &lines[..0]), (5.0, &lines[..]), (3.0, &lines[..0])] {
            let case = format!("corners {r}, {} across", across.len());
            let body = boundary_surface(&rings(r), across).unwrap_or_else(|e| panic!("{case}: {e}"));
            let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{case}: {check}");
            let want = 20.0 * (100.0 - 8.0 * r + 2.0 * PI * r);
            let area = body.smlib().unwrap().area(1e-8).unwrap();
            assert!((area - want).abs() < 0.047, "{case}: area {area}, not {want}");
            assert!(widest(&body) <= 4.0 * FIT_TOLERANCE, "{case}: {}", widest(&body));
        }
        for (r, across) in [(3.0, &lines[..]), (0.5, &lines[..0])] {
            let refused = boundary_surface(&rings(r), across).unwrap_err().to_string();
            assert!(refused.contains("can't be fitted closely enough: a curve that turns very sharply"), "{r}: {refused}");
        }
    }

    /// A chain of edges whose ends are distinct vertices closer than the crossing tolerance is a
    /// ring here exactly where the kernel takes it as one: whether a curve is a ring is the
    /// kernel's word ([`ops_net::NetworkSides`]), not read again from the chain's topology. The
    /// case: a sheet extruded over z in [0, 20] from an arc of radius 10 that turns 2π − 2e-6, so
    /// its rims are open edges whose ends are 2e-5 apart (`2r sin(δ/2)` ≈ `r δ`), with distinct
    /// vertices. The loft between its rims is a tube (a ring each), the cylinder to the fit:
    /// one face, its rings each one edge from the seam vertex back to itself (three edges, two
    /// vertices), every point 10 from the axis within the fit; the kernel's check passes it, and
    /// its rims, proved as rings, leave each edge's tolerance below twice ten times the fit, as
    /// above.
    #[test]
    fn a_rim_whose_ends_nearly_meet_is_a_ring() {
        use std::f64::consts::PI;
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI - 2e-6 };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap();
        assert_eq!((wall.edge_count(), wall.record().vertices.len()), (4, 4), "open rims, their ends distinct vertices");
        let rim = |l: &str, z: f64| BoundaryCurve {
            label: l.into(),
            source: CurveSource::Edges { body: &wall, at: vec![Vec3::new(-10.0, 0.0, z)] },
            continuity: Continuity::G0,
            strength: 1.0,
        };
        let body = boundary_surface(&[rim("bottom", 0.0), rim("top", 20.0)], &[]).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        let (points, edges, vertices) = tube_points(&body, 48);
        assert_eq!((edges, vertices), (3, 2), "two rings and a seam");
        for p in points {
            assert!((p.x.det_hypot(p.y) - 10.0).abs() < FIT_TOLERANCE, "{p:?}");
        }
        assert!(widest(&body) <= 20.0 * FIT_TOLERANCE, "{}", widest(&body));
    }

    /// #35149: the issue's network round a ring, its scale `k`: sketch circles of radius 5 `k` whose
    /// middles are 20 `k` from the z-axis, at 0°, 90°, 180° and 270° round it, and the four circles
    /// round the axis that run along the tube's outside, top, inside and bottom. The face is closed
    /// both ways: two seam edges, each used twice, both from the one vertex where the two first
    /// curves cross, (25, 0, 0) `k`. The kernel's check passes it and no edge is open.
    /// Every point is within 0.00196 `k` of the torus of those radii, the most the closed form of
    /// the periodic cubics through the quarters leaves (solidcore's
    /// `closed_curves_both_ways_build_the_ring_through_them`), and the fit's 1e-4.
    ///
    /// The ring's four corners are one point, which says nothing of its size: each edge's tolerance
    /// is at least the one a face that large has, a millionth of the 25 `k` it reaches.
    #[test]
    fn a_ring_of_circles_both_ways_is_closed_on_two_seams() {
        use std::f64::consts::PI;
        for k in [1.0, 100.0] {
            let circle = |x: f64, r: f64| vec![Seg2::Arc { center: Vec2::new(x * k, 0.0), radius: r * k, start: 0.0, sweep: 2.0 * PI }];
            let round = [(Plane::XZ, 20.0), (Plane::YZ, 20.0), (Plane::XZ, -20.0), (Plane::YZ, -20.0)];
            let u: Vec<BoundaryCurve> = round.iter().enumerate().map(|(i, (p, x))| sketch(&format!("M{}", i + 1), *p, circle(*x, 5.0))).collect();
            let v: Vec<BoundaryCurve> = [(0.0, 25.0), (5.0, 20.0), (0.0, 15.0), (-5.0, 20.0)]
                .iter()
                .enumerate()
                .map(|(i, (z, r))| sketch(&format!("P{}", i + 1), Plane::XY.offset(z * k), circle(0.0, *r)))
                .collect();
            let body = boundary_surface(&u, &v).unwrap_or_else(|e| panic!("{k}: {e}"));
            let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{k}: {check}");
            let (points, edges, vertices) = tube_points(&body, 48);
            assert_eq!((edges, vertices), (2, 1), "{k}: two seams from one corner");
            assert_eq!(body.open_edge_count().unwrap(), 0, "{k}");
            let corner = body.record().vertices[0].point;
            assert!(Vec3::new(corner[0], corner[1], corner[2]).dist(Vec3::new(25.0 * k, 0.0, 0.0)) < CROSS_TOLERANCE, "{k}: {corner:?}");
            for p in points {
                let off = ((p.x.det_hypot(p.y) - 20.0 * k).det_hypot(p.z) - 5.0 * k).abs();
                assert!(off < 0.00196 * k + FIT_TOLERANCE, "{k}: {off} at {p:?}");
            }
            for e in &body.record().edges {
                assert!(e.tolerance >= 25e-6 * k, "{k}: a tolerance of {}", e.tolerance);
            }
        }
    }

    /// A ring's face points out of it, and Stitch makes the solid, whichever curve of each
    /// direction comes first, whichever way each direction's circles are drawn (a sketch on XZ and
    /// one on YZ turn opposite ways round the axis already) and whichever is given as U. At the
    /// point of the outside circle at 45°, `25 (1, 1, 0)/√2` to 0.002, the normal is along
    /// `(1, 1, 0)`, and the solid's volume is the closed form's 9867.539 (the torus's 2π² · 20 · 25
    /// less 2.065), within the fit's 1e-4 times the area.
    #[test]
    fn a_ring_faces_out_and_stitches_however_its_curves_are_given() {
        use std::f64::consts::PI;
        let circle = |x: f64, r: f64, turn: f64| vec![Seg2::Arc { center: Vec2::new(x, 0.0), radius: r, start: 0.4, sweep: 2.0 * PI * turn }];
        for (k, (round, along)) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].into_iter().enumerate() {
            for exchanged in [false, true] {
                let mut u: Vec<BoundaryCurve> = [(Plane::XZ, 20.0), (Plane::YZ, 20.0), (Plane::XZ, -20.0), (Plane::YZ, -20.0)]
                    .into_iter()
                    .map(|(p, x)| sketch("section", p, circle(x, 5.0, round)))
                    .collect();
                let mut v: Vec<BoundaryCurve> = [(0.0, 25.0), (5.0, 20.0), (0.0, 15.0), (-5.0, 20.0)]
                    .into_iter()
                    .map(|(z, r)| sketch("along", Plane::XY.offset(z), circle(0.0, r, along)))
                    .collect();
                u.rotate_left(k);
                v.rotate_left(if exchanged { 3 - k } else { k });
                if exchanged {
                    std::mem::swap(&mut u, &mut v);
                }
                let case = format!("{k} {exchanged}");
                let made = boundary_surface_noted(&u, &v).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert!(made.closed_both_ways && made.notes.is_empty(), "{case}");
                let body = made.body;
                assert_eq!(crate::surfaces::face_sides(body.record()), [true], "{case}");
                let s = face_surface(&body);
                let at = Vec3::new(1.0, 1.0, 0.0) * (25.0 / 2f64.sqrt());
                let uv = s.project(at, None, 0.01).unwrap();
                let (_, du, dv) = s.derivs(uv[0], uv[1]).unwrap();
                let n = du.cross(dv);
                assert!(n.dot(at) > 0.9999 * n.length() * 25.0, "{case}: {n:?}");
                let solid = crate::surfaces::stitch(&[&body], 0.0).unwrap();
                let volume = crate::measure(&solid).unwrap().volume;
                assert!(!solid.is_surface() && (volume - 9867.539).abs() < 0.4, "{case}: {volume}");
            }
        }
    }

    /// Sections that cross themselves: an 8 of two lines that cross at a right angle 20 from the axis,
    /// each end joined to the other's by an arc of radius 3 tangent to both, its middle `3 √2` from the
    /// crossing. The ring through four of them has a normal everywhere and passes through itself
    /// along the circle of radius 20 about the axis, and is refused there.
    #[test]
    fn a_ring_that_passes_through_itself_is_refused_saying_where() {
        use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};
        let (end, mid) = (3.0 * FRAC_1_SQRT_2, 3.0 * SQRT_2);
        let eight = |x: f64| {
            let line = |up: f64| Seg2::Line { a: Vec2::new(x + end, end * up), b: Vec2::new(x - end, -end * up) };
            let back = |up: f64| Seg2::Line { a: Vec2::new(x - end, end * up), b: Vec2::new(x + end, -end * up) };
            let arc = |c: f64, start: f64, sweep: f64| Seg2::Arc { center: Vec2::new(x + c, 0.0), radius: 3.0, start, sweep };
            vec![line(1.0), arc(-mid, -PI / 4.0, -1.5 * PI), back(1.0), arc(mid, -0.75 * PI, 1.5 * PI)]
        };
        let u = [(Plane::XZ, 20.0), (Plane::YZ, 20.0), (Plane::XZ, -20.0), (Plane::YZ, -20.0)].map(|(p, x)| sketch("section", p, eight(x)));
        let v = [(0.0, 23.0 + mid), (3.0, 20.0 + mid), (3.0, 20.0 - mid), (0.0, 17.0 - mid), (-3.0, 20.0 - mid), (-3.0, 20.0 + mid)]
            .map(|(z, r)| sketch("along", Plane::XY.offset(z), vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: 2.0 * PI }]));
        let e = boundary_surface(&u, &v).unwrap_err().to_string();
        assert!(e.contains("passes through itself near"), "{e}");
    }

    /// The refusal of a ring that its curves don't hold open, in words: the sections at 0° and 180°
    /// with the circles along the top and the bottom (solidcore's
    /// `a_ring_pinched_or_turned_over_between_its_curves_is_refused`).
    #[test]
    fn a_pinched_ring_is_refused_naming_the_widest_gap() {
        let circle = |x: f64, r: f64| vec![Seg2::Arc { center: Vec2::new(x, 0.0), radius: r, start: 0.0, sweep: 2.0 * std::f64::consts::PI }];
        let u = [("M1", 20.0), ("M3", -20.0)].map(|(name, x)| sketch(name, Plane::XZ, circle(x, 5.0)));
        let v = [("Top", 5.0), ("Bottom", -5.0)].map(|(name, z)| sketch(name, Plane::XY.offset(z), circle(0.0, 20.0)));
        let e = boundary_surface(&u, &v).unwrap_err().to_string();
        assert!(e.contains("pinches or turns over on itself near") && e.contains("add a curve between M1 and M3"), "{e}");
    }

    /// Two long circles that meet on a section: one along the ring's outside, and one whose diameter
    /// runs from (15, 0, 0), inside the section at 0°, to (-25, 0, 0), where the outside circle
    /// crosses the one at 180°, in the plane through the x-axis tilted by 30°. No curve between the
    /// sections would part them: they are named, with the place.
    #[test]
    fn a_ring_whose_long_curves_meet_is_refused_naming_them() {
        let circle = |x: f64, r: f64| vec![Seg2::Arc { center: Vec2::new(x, 0.0), radius: r, start: 0.3, sweep: 2.0 * std::f64::consts::PI }];
        let u = [("M1", 20.0), ("M3", -20.0)].map(|(name, x)| sketch(name, Plane::XZ, circle(x, 5.0)));
        let tilted = Plane::new(Vec3::ZERO, Vec3::X, Vec3::new(0.0, 3f64.sqrt() / 2.0, 0.5)).unwrap();
        let v = [sketch("Outer", Plane::XY, circle(0.0, 25.0)), sketch("Tilted", tilted, circle(-5.0, 20.0))];
        let e = boundary_surface(&u, &v).unwrap_err().to_string();
        assert!(e.contains("Outer and Tilted meet near (-25, 0, 0)"), "{e}");
    }

    /// A ring whose first section is the rim of a sheet that starts 37° round it from where the
    /// first long curve crosses: the seam there is split at the rim's vertex, as a tube's end ring
    /// is, so there are three edges on two vertices.
    #[test]
    fn a_rings_seam_on_a_rim_is_split_at_the_rims_vertex() {
        use std::f64::consts::PI;
        let arc = |x: f64, r: f64, start: f64| vec![Seg2::Arc { center: Vec2::new(x, 0.0), radius: r, start, sweep: 2.0 * PI }];
        let stub = crate::extrude_sheet(&Plane::XZ, &[arc(20.0, 5.0, 37f64.to_radians())], 3.0, 0.0).unwrap();
        let rim = BoundaryCurve {
            label: "rim".into(),
            source: CurveSource::Edges { body: &stub, at: vec![Vec3::new(15.0, 0.0, 0.0)] },
            continuity: Continuity::G0,
            strength: 1.0,
        };
        let u = [
            rim,
            sketch("M2", Plane::YZ, arc(20.0, 5.0, 0.0)),
            sketch("M3", Plane::XZ, arc(-20.0, 5.0, 0.0)),
            sketch("M4", Plane::YZ, arc(-20.0, 5.0, 0.0)),
        ];
        let v = [(0.0, 25.0), (5.0, 20.0), (0.0, 15.0), (-5.0, 20.0)].map(|(z, r)| sketch("along", Plane::XY.offset(z), arc(0.0, r, 0.0)));
        let body = boundary_surface(&u, &v).unwrap();
        let check = body.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{check}");
        assert_eq!((body.record().edges.len(), body.record().vertices.len()), (3, 2));
        assert_eq!(body.open_edge_count().unwrap(), 0);
    }

    /// The refusals of closed curves name them.
    #[test]
    fn closed_curve_refusals_are_described() {
        let u = [line3("R1", Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)), line3("U2", Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0))];
        let v = [line3("M1", Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0))];
        let id = |family: Family, index: usize| CurveId { family, index };
        let words = |r: NetworkSurfaceRefusal| match describe(r, &u, &v) {
            KernelError::Invalid(m) => m,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            words(NetworkSurfaceRefusal::PointOnRing { curve: id(Family::U, 1) }),
            "U2 is a point: every curve of a surface closed both ways round, as a torus is, runs round it"
        );
        assert_eq!(
            words(NetworkSurfaceRefusal::ClosedBothWaysOneCurve { curve: id(Family::V, 0) }),
            "M1 is the only curve in its direction: a surface closed both ways round, as a torus is, needs two closed curves or more in each"
        );
        let (r1, u2) = (id(Family::U, 0), id(Family::U, 1));
        assert_eq!(
            words(NetworkSurfaceRefusal::RingUndecided { between: [r1, u2] }),
            "whether the surface closed both ways round these curves holds open everywhere couldn't be decided: checking it took more work than is allowed. A curve between R1 and U2, where the gap between curves is widest, may help"
        );
        assert_eq!(
            words(NetworkSurfaceRefusal::RingEitherWay { curve: u2 }),
            "the curves don't tell which way round U2 runs beside the others of its direction, and the surface closed both ways differs with it: add a third closed curve across them"
        );
        assert_eq!(
            words(NetworkSurfaceRefusal::ClosedAndOpen { closed: id(Family::U, 0), open: id(Family::U, 1) }),
            "R1 is closed and U2 is open: the curves of one direction are all closed (rings round a tube) or all open"
        );
    }

    /// The 3D sketch path of one drawn spline through `fit`.
    fn drawn(fit: Vec<Vec3>) -> PointPath {
        PointPath { pieces: vec![crate::PointPiece::Spline { fit, reversed: false }] }
    }

    fn on_path<'a>(label: &str, path: &'a PointPath) -> BoundaryCurve<'a> {
        BoundaryCurve { label: label.into(), source: CurveSource::Path(path), continuity: Continuity::G0, strength: 1.0 }
    }

    /// The points of `path` alone: the curve as the surface is fitted to it, and as a side was
    /// proved before #26358.
    fn on_points(label: &str, path: &PointPath) -> BoundaryCurve<'static> {
        BoundaryCurve { label: label.into(), source: CurveSource::Points(crate::point_path_points(path)), continuity: Continuity::G0, strength: 1.0 }
    }

    /// The widest tolerance of the edges of `b`.
    fn widest(b: &Body) -> f64 {
        b.record().edges.iter().map(|e| e.tolerance).fold(0.0, f64::max)
    }

    /// #26358: a drawn 3D spline that is a side of the face is proved on the spline itself, one
    /// curve a span. It was proved on each line between two of its points, 24 a span and one
    /// kernel proof each, which was 32.3 s of the 32.4 s a network of 13 × 7 such curves took.
    ///
    /// The case: a loft between two splines of five fit points on an arch of height 12 over 100
    /// (`y = 12 sin(πx/100)`), 40 apart. The surface is fitted to the splines' points either
    /// way, so it is the same surface. What its sides state differs. A line between two points
    /// sags from the arch by up to `c²κ/8` = 1.6e-3 mm, with `c` the line's length (at least
    /// 25/24 mm, its run along x) and `κ = 12 (π/100)²` the arch's curvature at its top. An
    /// edge's tolerance is twice the distance proved, so the lines made it about two sags (over
    /// 1.8 here). The spline is not a sag away from the surface: its side's tolerance is under
    /// one.
    #[test]
    fn a_drawn_spline_side_is_proved_once_a_span() {
        use std::f64::consts::PI;
        let arch = |z: f64| {
            drawn(
                (0..5)
                    .map(|i| {
                        let x = 25.0 * f64::from(i);
                        Vec3::new(x, 12.0 * (PI * x / 100.0).det_sin(), z)
                    })
                    .collect(),
            )
        };
        let (near, far) = (arch(0.0), arch(40.0));
        let pieces = |c: &BoundaryCurve| input_curves(c).unwrap().unwrap().len();
        assert_eq!(pieces(&on_path("U1", &near)), 4, "one curve a span");
        assert_eq!(pieces(&on_points("U1", &near)), 4 * solidcraft_geom::catmull_rom::SPAN_SAMPLES, "points alone: a line between each two");

        let by_path = boundary_surface(&[on_path("U1", &near), on_path("U2", &far)], &[]).unwrap();
        let by_points = boundary_surface(&[on_points("U1", &near), on_points("U2", &far)], &[]).unwrap();
        assert_eq!((by_path.face_count(), by_path.edge_count()), (1, 4));
        assert_eq!(by_path.record().faces[0].surface, by_points.record().faces[0].surface, "the surface is fitted to the same points");
        let sag = (25.0_f64 / 24.0).det_powi(2) * 12.0 * (PI / 100.0).det_powi(2) / 8.0;
        assert!(widest(&by_points) > 1.8 * sag, "the lines: {} vs a sag of {sag}", widest(&by_points));
        assert!(widest(&by_path) < sag, "the spline: {} vs a sag of {sag}", widest(&by_path));
    }

    /// A 3D sketch path of an arc, a line and a drawn spline end to end is proved as those three
    /// kinds of curve: the arc as its circle, the line as itself, the spline as its spans. The
    /// case is a loft from that path (a quarter circle of radius 10, a line 10 long on from its
    /// end along its tangent, a spline of three fit points on from there) to its copy 30 above.
    #[test]
    fn a_path_of_an_arc_a_line_and_a_spline_is_proved_on_each() {
        use std::f64::consts::FRAC_PI_2;
        let side = |z: f64| {
            let frame = solidcore_record::brep::Frame { origin: [0.0, 0.0, z], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
            let circle = solidcore_record::brep::Curve::Circle { frame, radius: 10.0 };
            PointPath {
                pieces: vec![
                    crate::PointPiece::Spans(crate::curve_path(&circle, [0.0, FRAC_PI_2]).unwrap()),
                    crate::PointPiece::Polyline(vec![Vec3::new(0.0, 10.0, z), Vec3::new(-10.0, 10.0, z)]),
                    crate::PointPiece::Spline {
                        fit: vec![Vec3::new(-10.0, 10.0, z), Vec3::new(-20.0, 8.0, z), Vec3::new(-30.0, 2.0, z)],
                        reversed: false,
                    },
                ],
            }
        };
        let (low, high) = (side(0.0), side(30.0));
        let pieces = input_curves(&on_path("U1", &low)).unwrap().unwrap();
        let kinds: Vec<&str> = pieces
            .iter()
            .map(|(c, _)| match c {
                solidcore_record::brep::Curve::Circle { .. } => "circle",
                solidcore_record::brep::Curve::Spline { points, .. } if points.len() == 2 => "line",
                _ => "span",
            })
            .collect();
        assert_eq!(kinds, ["circle", "line", "span", "span"]);
        // the pieces run from the path's first point to its last
        let ends = free_ends("U1", &pieces).unwrap();
        let has = |p: Vec3| ends.iter().any(|e| e.dist(p) < 1e-9);
        assert!(ends.len() == 2 && has(Vec3::new(10.0, 0.0, 0.0)) && has(Vec3::new(-30.0, 2.0, 0.0)), "{ends:?}");
        // an arc that turns nothing has no length: it is no curve to prove
        let still = PathSeg::Arc { a: Vec3::new(10.0, 0.0, 0.0), center: Vec3::ZERO, axis: Vec3::new(0.0, 0.0, 1.0), angle: 0.0 };
        let mut with_still = low.clone();
        with_still.pieces.insert(0, crate::PointPiece::Spans(vec![still]));
        assert_eq!(path_pieces(&with_still).unwrap().len(), pieces.len());
        let body = boundary_surface(&[on_path("U1", &low), on_path("U2", &high)], &[]).unwrap();
        assert_eq!((body.face_count(), body.edge_count()), (1, 4));
    }

    /// #39729: the part of a chain between the first and the last vertex on it, whichever way
    /// round each piece is drawn. The chain runs along x from 0 to 30 in three lines of 10,
    /// some drawn backwards; the vertices at x = 4 and 26 cut its first and last
    /// piece, one off the chain cuts nothing, and one on a joint leaves no sliver of the piece
    /// before it.
    #[test]
    fn a_chain_is_cut_at_the_vertices_on_it() {
        let line = |a: f64, b: f64| {
            let c = solidcore_record::brep::Curve::Line { start: [a, 0.0, 0.0], end: [b, 0.0, 0.0] };
            (as_spline(c, [0.0, 1.0]).unwrap(), [0.0, 1.0])
        };
        let on = |x: f64| Vec3::new(x, 0.0, 0.0);
        let spans = |chain: &[(solidcore_record::brep::Curve, [f64; 2])], vertices: &[Vec3]| {
            between_vertices("U1", chain, vertices).unwrap().map(|part| {
                part.iter()
                    .map(|(c, [a, z])| {
                        let c = ExactCurve::read(c).unwrap();
                        let (a, z) = (c.point(*a).unwrap().x, c.point(*z).unwrap().x);
                        [a.min(z), a.max(z)]
                    })
                    .collect::<Vec<_>>()
            })
        };
        let near = |got: Option<Vec<[f64; 2]>>, want: &[[f64; 2]]| {
            let got = got.unwrap();
            assert!(
                got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g[0] - w[0]).abs() < 1e-6 && (g[1] - w[1]).abs() < 1e-6),
                "{got:?} vs {want:?}"
            );
        };
        for chain in [
            [line(0.0, 10.0), line(10.0, 20.0), line(20.0, 30.0)],
            [line(0.0, 10.0), line(20.0, 10.0), line(20.0, 30.0)],
            [line(10.0, 0.0), line(10.0, 20.0), line(30.0, 20.0)],
        ] {
            near(spans(&chain, &[on(26.0), Vec3::new(12.0, 5.0, 0.0), on(4.0)]), &[[4.0, 10.0], [10.0, 20.0], [20.0, 26.0]]);
            near(spans(&chain, &[on(10.0), on(26.0)]), &[[10.0, 20.0], [20.0, 26.0]]);
            near(spans(&chain, &[on(12.0), on(17.0)]), &[[12.0, 17.0]]);
            assert!(spans(&chain, &[on(4.0)]).is_none(), "one place on it bounds no part");
        }
        near(spans(&[line(0.0, 30.0)], &[on(4.0), on(26.0)]), &[[4.0, 26.0]]);
    }

    /// A small drawn spline keeps its ends as a side. Where the lines between a spline's points
    /// are shorter than the distance at which two curve ends are one point ([`CROSS_TOLERANCE`]),
    /// the ends of a chain of those lines can't be told from its joints, and such a side was
    /// refused ("its distance from the surface can't be proved (its ends)"). Its spans are 24
    /// times as long.
    ///
    /// The case: a loft between two splines of 12 fit points, 1.2 mm apart and 2 mm long. A
    /// span covers 2/11 mm along x and bulges by no more than 0.16 mm in all, so a line between
    /// two of its 24 points is well under the 0.01 mm, and a span (at least 2/11 mm from end to
    /// end) is well over it.
    #[test]
    fn a_small_drawn_spline_side_keeps_its_ends() {
        use std::f64::consts::PI;
        let side = |y: f64| {
            drawn(
                (0..12)
                    .map(|k| {
                        let x = 100.0 * f64::from(k) / 11.0;
                        let z = 8.0 * (PI * x / 100.0).det_sin() * (PI * y / 160.0).det_cos() + 0.05 * x;
                        Vec3::new(0.02 * x, 0.02 * y, 0.02 * z)
                    })
                    .collect(),
            )
        };
        let (near, far) = (side(0.0), side(60.0));
        let points = crate::point_path_points(&near);
        assert!(points.windows(2).all(|w| w[0].dist(w[1]) < CROSS_TOLERANCE), "the lines are shorter than the tolerance");
        // the lines alone: no end is told from a joint
        let lines = input_curves(&on_points("U1", &near)).unwrap().unwrap();
        assert_ne!(free_ends("U1", &lines).unwrap().len(), 2);
        // the spans: the path's two ends
        let spans = input_curves(&on_path("U1", &near)).unwrap().unwrap();
        let ends = free_ends("U1", &spans).unwrap();
        let has = |p: Vec3| ends.iter().any(|e| e.dist(p) < 1e-9);
        assert!(ends.len() == 2 && has(points[0]) && has(points[points.len() - 1]), "{ends:?}");
        let body = boundary_surface(&[on_path("U1", &near), on_path("U2", &far)], &[]).unwrap();
        assert_eq!((body.face_count(), body.edge_count()), (1, 4));
    }

    /// The time of a network of drawn 3D splines, each side proved on its spans (as built) and on
    /// the lines between its points (as before #26358), with the number of kernel proofs of each.
    /// `NETWORK_BENCH` lists the networks as `NUxNV` (default `5x4,13x7`): NU splines across and NV
    /// along a canopy 1.1 m by 1.78 m, every fit point a crossing. Run by hand, without other
    /// builds running:
    /// `cargo test -p solidcraft-kernel --profile profiling --lib benchmark_network_of_drawn_splines -- --ignored --nocapture`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "benchmark: run by hand"]
    fn benchmark_network_of_drawn_splines() {
        /// The curves of one direction, on their paths (`spans`) or on the paths' points.
        fn curves<'a>(paths: &'a [PointPath], dir: &str, spans: bool) -> Vec<BoundaryCurve<'a>> {
            let curve = |(k, p): (usize, &'a PointPath)| if spans { on_path(&format!("{dir}{k}"), p) } else { on_points(&format!("{dir}{k}"), p) };
            paths.iter().enumerate().map(curve).collect()
        }
        let cases = std::env::var("NETWORK_BENCH").unwrap_or_else(|_| "5x4,13x7".into());
        let at = |s: f64, t: f64| Vec3::new(550.0 * s * (1.0 - 0.05 * t), 1780.0 * t, 1200.0 - 70.0 * s * s - 20.0 * t - 390.0 * t.det_powi(5));
        for case in cases.split(',') {
            let Some((nu, nv)) = case.split_once('x').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))) else {
                panic!("NETWORK_BENCH: `{case}` is not NUxNV");
            };
            let ts: Vec<f64> = (0..nu).map(|i| 1.0 - (1.0 - f64::from(i) / f64::from(nu - 1)).det_powf(1.6)).collect();
            let ss: Vec<f64> = (0..nv).map(|j| -1.0 + 2.0 * f64::from(j) / f64::from(nv - 1)).collect();
            let across: Vec<PointPath> = ts.iter().map(|&t| drawn(ss.iter().map(|&s| at(s, t)).collect())).collect();
            let along: Vec<PointPath> = ss.iter().map(|&s| drawn(ts.iter().map(|&t| at(s, t)).collect())).collect();
            for run in 0..3 {
                let order: [bool; 2] = if run % 2 == 0 { [true, false] } else { [false, true] };
                for spans in order {
                    let (u, v) = (curves(&across, "U", spans), curves(&along, "V", spans));
                    solidcraft_profile::reset();
                    solidcraft_profile::set_enabled(true);
                    let t = std::time::Instant::now();
                    let body = boundary_surface(&u, &v).unwrap();
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    solidcraft_profile::set_enabled(false);
                    // the span is entered twice a proof (the curve's form, then the proof)
                    let proofs = solidcraft_profile::report().rows.iter().find(|r| r.name == "curve_face_gap_bound").map_or(0, |r| r.count / 2);
                    println!(
                        "NETWORK_BENCH {nu}x{nv} run={run} sides_proved_on={} ms={ms:.0} proofs={proofs} faces={} widest_tolerance={:.2e}",
                        if spans { "spans" } else { "lines" },
                        body.face_count(),
                        widest(&body)
                    );
                }
            }
        }
    }

    /// A side whose distance from the surface cannot be enclosed is refused by name; a proved
    /// distance passes through.
    #[test]
    fn an_unproved_side_is_refused_by_name() {
        let e = proved_or_refused("rim", None).unwrap_err();
        assert!(e.to_string().contains("rim") && e.to_string().contains("can't be proved"), "{e}");
        assert_eq!(proved_or_refused("rim", Some(0.25)).unwrap(), 0.25);
    }

    /// A tube's side whose bound is past the crossing tolerance is refused by name (#35147
    /// review: a ring's bound of 20 mm was written as its edges' tolerance, 40 mm); one up to it
    /// passes.
    #[test]
    fn a_tubes_side_past_the_crossing_tolerance_is_refused_by_name() {
        for past in [20.0, CROSS_TOLERANCE * (1.0 + 1e-9), f64::NAN, f64::INFINITY] {
            let e = within_crossing("rim", past).unwrap_err();
            assert!(e.to_string().contains("rim") && e.to_string().contains("past the 0.01 mm"), "{past}: {e}");
        }
        within_crossing("rim", 0.0025).unwrap();
        within_crossing("rim", CROSS_TOLERANCE).unwrap();
    }

    /// The flat sheet with the corners `corners` in z = 0.
    fn flat_sheet(corners: &[[f64; 2]]) -> Body {
        let corners: Vec<Vec2> = corners.iter().map(|[x, y]| Vec2::new(*x, *y)).collect();
        patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
    }

    /// `joined` has two faces of `area` together and one edge between them, its middle at `middle`.
    fn joined_along_one_edge(joined: &Body, area: f64, middle: Vec3) {
        let got = crate::measure_mass(joined).unwrap().area;
        assert_eq!(joined.face_count(), 2);
        assert!((got - area).abs() < 1e-9 * area, "{got}, by hand {area}");
        let topology = joined.topology();
        let shared: Vec<usize> = (0..topology.edge_count()).filter(|e| topology.edge_faces(*e).len() == 2).collect();
        assert_eq!(shared.len(), 1, "{shared:?}");
        let at = crate::edge_middle(joined, shared[0]).unwrap().unwrap();
        assert!((at - middle).length() < 1e-9, "{at:?}, by hand {middle:?}");
    }

    /// A strip on half of a square's side, in either order (#44508): 1 + 0.5 of area. The square's
    /// side is split in two (5 edges), and one of its halves is an edge of the strip's 4 as well: 8
    /// edges, as many as the two had apart, 7 of them open.
    #[test]
    fn a_strip_on_half_of_a_squares_side_is_joined_in_either_order() {
        let square = flat_sheet(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        let strip = flat_sheet(&[[0.0, -1.0], [0.5, -1.0], [0.5, 0.0], [0.0, 0.0]]);
        for (target, made) in [(&square, &strip), (&strip, &square)] {
            let joined = boundary_join(target, made).unwrap();
            joined_along_one_edge(&joined, 1.5, Vec3::new(0.25, 0.0, 0.0));
            assert_eq!((joined.edge_count(), target.edge_count() + made.edge_count()), (8, 8));
        }
    }

    /// An arch on one edge of a flat L with a corner on another (#44508): half a cylinder of radius
    /// 5 from the L's edge y = 20 (x from 20 to 40) to the line y = 30, its corner (20, 30) on the
    /// L's edge x = 20. The L has 40·20 + 20·20 = 1200, the arch π·5·20 = 100π.
    #[test]
    fn an_arch_with_a_corner_on_another_edge_is_joined() {
        use std::f64::consts::PI;
        let l = flat_sheet(&[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [20.0, 20.0], [20.0, 40.0], [0.0, 40.0]]);
        let across = Plane::new(Vec3::new(20.0, 25.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let half = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI };
        let arch = crate::extrude_sheet(&across, &[vec![half]], 0.0, 20.0).unwrap();
        joined_along_one_edge(&boundary_join(&l, &arch).unwrap(), 1200.0 + 100.0 * PI, Vec3::new(30.0, 20.0, 0.0));
    }

    /// A kernel whose stitch keeps no history: two sheets with one whole edge in common still join,
    /// and two apart are still refused, by the numbers of their edges.
    #[test]
    fn a_stitch_without_history_still_joins() {
        let silent = |bodies: &[&Body], tolerance: f64| crate::surfaces::stitch(bodies, tolerance).map(Body::without_history);
        let square = flat_sheet(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        let beside = flat_sheet(&[[0.0, -1.0], [1.0, -1.0], [1.0, 0.0], [0.0, 0.0]]);
        let joined = boundary_join_with(&square, &beside, silent).unwrap();
        assert!(joined.history().is_none());
        joined_along_one_edge(&joined, 2.0, Vec3::new(0.5, 0.0, 0.0));
        let apart = flat_sheet(&[[0.0, -3.0], [1.0, -3.0], [1.0, -2.0], [0.0, -2.0]]);
        let e = boundary_join_with(&square, &apart, silent).unwrap_err();
        assert!(e.to_string().contains("shares no edge"), "{e}");
    }
}
