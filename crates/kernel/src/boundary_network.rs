//! Boundary surfaces (Surface › Boundary): one B-spline face through curves in one or two
//! directions (a loft between curves, a Coons patch inside four, a Gordon surface through a
//! network), made from sketch curves, 3D sketch curves or a body's edges. A boundary curve that
//! is a chain of open edges of a surface may carry a continuity condition with the face beside
//! it: G1 (tangent) or G2 (curvature).
//!
//! The surface is scx's (`scx_surfacing::bridge::boundary_surface`): this module passes it the
//! curves (sketch chains as one side, `scx_make::chain_side`; edge chains by their ids) and
//! words its refusals with the curves' labels.
//!
//! The two-curve bridge with G0–G3 against a sketch's plane is [`crate::boundary`]; this is the
//! general case: three or four sides, interior curves, 3D curves and edges.

use scx_make::{EndOrder, PatchSide};
use scx_num::extent1d::Extent1d;
use scx_num::vector3d::Point3;
use scx_surfacing::bridge::{BoundaryCurve as ScxCurve, BridgeError, CurveSource as ScxSource};
use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec3};

use crate::body::Body;
use crate::continuity_order::{Construction, Continuity};
use crate::scx::ScxBody;
use crate::{KernelError, Result};

/// Most points picking the edges of one curve.
pub const MAX_EDGE_PICKS: usize = 10_000;
/// Most sketch curves one curve of a boundary surface chains.
pub const MAX_CHAIN_CURVES: usize = 1000;
/// Most curves in one direction of a network (scx's Gordon patch).
pub const MAX_NETWORK_CURVES: usize = scx_make::MAX_CURVES;
/// The smallest tangent strength of a G1 or G2 curve (scx's, `scx_make::MIN_STRENGTH`).
pub const MIN_TANGENT_STRENGTH: f64 = scx_make::MIN_STRENGTH;
/// The largest tangent strength of a G1 or G2 curve (scx's, `scx_make::MAX_STRENGTH`).
pub const MAX_TANGENT_STRENGTH: f64 = scx_make::MAX_STRENGTH;

/// scx's end order for a curve's continuity, refused past what a network builds
/// ([`Construction::Network`]).
fn net_order(c: &BoundaryCurve) -> Result<EndOrder> {
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("{}: {why}", c.label)),
        other => other,
    };
    match c.continuity.built_by(Construction::Network).map_err(named)? {
        Continuity::G0 => Ok(EndOrder::G0),
        Continuity::G1 => Ok(EndOrder::G1),
        Continuity::G2 => Ok(EndOrder::G2),
        higher => Err(KernelError::Failed(format!("a curve network has no {} condition yet", higher.code()))),
    }
}

/// Where a curve of a boundary surface comes from.
pub enum CurveSource<'a> {
    /// Sketch segments on a plane, each starting where the one before it ends.
    Sketch { plane: Plane, segs: Vec<Seg2> },
    /// A 3D sketch curve's points: followed smoothly through them (a cubic spline).
    Points(Vec<Vec3>),
    /// A 3D sketch path: followed smoothly through its points ([`crate::PointPath::points`]), and
    /// held to the straight lines drawn in it ([`near_its_lines`]).
    Path(&'a crate::PointPath),
    /// A chain of a body's edges, each picked by a point on it.
    Edges { body: &'a Body, at: Vec<Vec3> },
    /// A side collapsed to a point: the apex of a three-sided patch, where the sides beside it
    /// meet.
    Point(Vec3),
}

/// A curve of a boundary surface: a name for messages, where it comes from, and (for edges of a
/// surface) its continuity with the face beside it and, with G1 or G2, its tangent strength: a
/// factor on the length of the surface's tangent across the curve (1 for the kernel's own,
/// [`MIN_TANGENT_STRENGTH`] to [`MAX_TANGENT_STRENGTH`]).
pub struct BoundaryCurve<'a> {
    pub label: String,
    pub source: CurveSource<'a>,
    pub continuity: Continuity,
    pub strength: f64,
}

fn point3(p: Vec3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

/// scx's refusal in the boundary surface's words, naming curve `k` (over `u` then `v`) by label.
fn describe(e: BridgeError, u: &[BoundaryCurve], v: &[BoundaryCurve]) -> KernelError {
    let label = |k: usize| u.iter().chain(v).nth(k).map_or_else(|| "a curve".to_owned(), |c| c.label.clone());
    let invalid = KernelError::Invalid;
    match e {
        BridgeError::Points { curve } => invalid(format!("{} has a point that is not a finite number, or fewer than two distinct points", label(curve))),
        BridgeError::NoFace { curve } => invalid(format!("{}: G1 and G2 apply only to a body's edges", label(curve))),
        BridgeError::InnerHeld { curve } => invalid(format!("{} lies inside the network: continuity applies only to a boundary curve", label(curve))),
        BridgeError::StrengthUnheld { curve } => invalid(format!("{}: a tangent strength applies only to a curve with G1 or G2", label(curve))),
        BridgeError::Curves { .. } => invalid("a boundary surface needs two curves in one direction, or crossing curves".into()),
        BridgeError::NoSharedEdge => invalid("the surface shares no edge with the body it joins".into()),
        BridgeError::Unsupported(why) => invalid(format!("not supported yet: {why:?}")),
        // PF3068: the surface's boundaries are certified within the document's resolution of its
        // curves before it is joined; past it, it is not sewn on.
        BridgeError::GapPastZone { gap, stations } => invalid(format!(
            "the surface's edges stray {} to {} mm from its curves (read at {stations} stations), more than the model's resolution, \
             so it is not joined to them; curves that meet the faces they join and change direction smoothly fit closer",
            crate::blend::trimmed_mm(gap.lower()),
            crate::blend::trimmed_mm(gap.upper())
        )),
        // PF4615: the pin's `NotFitted` naming the curve's sharpest joint
        BridgeError::Corner { curve, at, turn } => invalid(format!(
                "not supported yet: {} can't be fitted closely enough; its curves meet at {} turning by {:.1}°: a curve with a sharp corner, or one that turns very sharply, can't be part of a boundary surface",
                label(curve),
                crate::text::point_text(Vec3::new(at.x, at.y, at.z)),
                turn.to_degrees()
            )).at(crate::failure::location::Site::at([at.x, at.y, at.z])),
        BridgeError::PointInside { curve } => invalid(format!("{} lies inside the network: a point can only stand for a side", label(curve))),
        BridgeError::Miss { a, b, gap } => {
            invalid(format!("{} and {} don't meet: their ends are {} mm apart", label(a), label(b), crate::blend::trimmed_mm(gap.mm())))
        }
        BridgeError::Patch(scx_make::PatchError::Refused(scx_make::PatchRefusal::NotOpen { curve })) => {
            invalid(format!("{}: G1 and G2 need an open edge of a surface (an edge with a face on one side only)", label(curve)))
        }
        BridgeError::Patch(scx_make::PatchError::Refused(scx_make::PatchRefusal::StrengthFolds { curve, strength, largest })) => invalid(format!(
            "{}: a tangent strength of {strength} would fold the surface; try a lower strength, about {}",
            label(curve),
            below_in_tenths(largest)
        )),
        BridgeError::Patch(scx_make::PatchError::Unsupported(scx_make::PatchUnsupported::StrengthNotProved { curve, strength, largest })) => invalid(format!(
            "{}: a tangent strength of {strength} could not be shown to keep the surface from folding; try a lower strength, about {}",
            label(curve),
            at_most_in_tenths(largest)
        )),
        other => invalid(format!("boundary surface: {other}")),
    }
}

/// The largest number of tenths below `bound`: a strength that fits where `bound` folds.
fn below_in_tenths(bound: f64) -> f64 {
    ((bound * 10.0).ceil() - 1.0) / 10.0
}

/// The largest number of tenths at most `shown`: a strength that fits where `shown` was shown to fit.
fn at_most_in_tenths(shown: f64) -> f64 {
    (shown * 10.0).floor() / 10.0
}

/// The side of the sketch segments `segs` of the curve `label` on `plane`, chained into one
/// (`scx_make::chain_side`). A segment of no length adds nothing to the chain.
fn sketch_side(label: &str, plane: &Plane, segs: &[Seg2], doc: &scx_brep::Document) -> Result<PatchSide> {
    let named = |e: KernelError| match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("{label}: {why}")),
        other => other,
    };
    let interval = Extent1d::new(crate::freeform::INTERVAL[0], crate::freeform::INTERVAL[1]).ok_or_else(|| KernelError::Failed("interval".into()))?;
    let sides = segs
        .iter()
        .filter(|s| s.length() != 0.0)
        .map(|s| crate::freeform::segment(plane, s).map(|(curve, _)| PatchSide::new(curve, interval)).map_err(named))
        .collect::<Result<Vec<_>>>()?;
    match sides.as_slice() {
        [] => Err(KernelError::Invalid(format!("{label} has no length"))),
        [one] => Ok(one.clone()),
        _ => scx_make::chain_side(&sides, doc).map_err(|e| KernelError::Invalid(format!("{label}: its curves don't meet end to end: {e}"))),
    }
}

/// The chain of `body`'s edges picked by the points `at`, and whether it closes: each pick takes
/// the whole edge the user sees ([`crate::surfaces::picked_whole_chain`]), so a rim that a
/// face's seam cuts in two is one curve from a pick on either piece (#27910). Where the whole
/// edges close on themselves (a full rim, picked for a part of it) or do not chain, the pieces
/// as picked ([`crate::surfaces::picked_chain`]).
fn edge_chain(body: &Body, at: &[Vec3]) -> Result<(crate::surfaces::Chain, bool)> {
    match crate::surfaces::picked_whole_chain(body, at) {
        Ok((chain, false)) => Ok((chain, false)),
        _ => crate::surfaces::picked_chain(body, at),
    }
}

/// The furthest a surface may stray from a straight line drawn in one of its curves, mm (main's
/// limit: half the largest edge tolerance a body takes).
const MAX_STRAY: f64 = 0.5;

/// Refuses the curve `c` where `made` strays more than [`MAX_STRAY`] from a straight line drawn in
/// it (main's #39729). A drawn path is followed as the smooth curve through its points; a line has
/// only its two ends, so beside a curve that smooth curve can bow off it by millimetres. The
/// line's ends are on the surface, so a line no longer than twice the limit cannot stray past it.
/// The message says what helps: with a condition on a curve of the network (`conditioned`) another
/// one, else a point between the line's ends.
fn near_its_lines(c: &BoundaryCurve, made: &Body, conditioned: bool) -> Result<()> {
    let CurveSource::Path(path) = &c.source else { return Ok(()) };
    let mut stray = 0.0_f64;
    for seg in path.segs()? {
        let crate::PathSeg::Line { a, b } = seg else { continue };
        let length = a.dist(b);
        if length <= 2.0 * MAX_STRAY {
            continue;
        }
        for share in [0.25, 0.5, 0.75] {
            let p = a + (b - a) * share;
            if !made.faces_within(p, MAX_STRAY)?.is_empty() {
                continue;
            }
            // An end of the line is on the surface, so the surface is within the line's length.
            let away = made.faces_within(p, length)?.into_iter().map(|(_, d)| d).fold(length, f64::min);
            stray = stray.max(away);
        }
    }
    if stray <= MAX_STRAY {
        return Ok(());
    }
    let advice = if conditioned {
        "Try another continuity on a side (Position, Tangent or Curvature)"
    } else {
        "Where a straight line in it runs into a curve, draw the line as a spline with a point between its ends"
    };
    Err(KernelError::Invalid(format!(
        "boundary surface: {}: the surface can't be built closely enough along it (it would miss the curve by {stray:.3} mm, past the kernel's limit of {MAX_STRAY} mm). {advice}",
        c.label
    )))
}

/// What a caller may want to say about a boundary surface that built ([`boundary_surface_noted`]),
/// of a curve with G1 or G2, by its label.
#[derive(Clone, Debug, PartialEq)]
pub enum BoundaryNote {
    /// At its full length the tangent across this curve turns the surface back over itself beside
    /// it, so that Stitch would refuse it: the surface was built with this tangent strength there.
    Eased { label: String, strength: f64 },
    /// The surface turns back over itself beside this curve, and Stitch refuses it: no shorter
    /// tangent tried cured it, or the tangent strength was the user's own.
    TurnsBack { label: String },
}

/// [`boundary_surface`], with what a caller may want to say of the surface. scx does not tell yet
/// where a boundary surface turns back over itself, nor ease a tangent to cure it (PF9964), so there
/// are no notes.
pub fn boundary_surface_noted(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<(Body, Vec<BoundaryNote>)> {
    Ok((boundary_surface(u, v)?, Vec::new()))
}

/// One B-spline face through curves `u` (two or more; or one with a continuity condition, crossed
/// by `v`) and `v` (none: a loft through `u`; two each way: a Coons patch; more: a Gordon surface
/// through the network). A surface body; its history has no operands (the face and its edges are
/// new). Refused, naming the curves, as scx refuses them.
pub fn boundary_surface(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<Body> {
    for c in u.iter().chain(v) {
        if let CurveSource::Edges { body, .. } = &c.source {
            body.require_brep("boundary surface")?;
        }
    }
    if u.len() > MAX_NETWORK_CURVES || v.len() > MAX_NETWORK_CURVES {
        return Err(KernelError::TooLarge(format!("more than {MAX_NETWORK_CURVES} curves in one direction").into()));
    }
    let to_net = |c: &BoundaryCurve, doc: &scx_brep::Document| -> Result<ScxCurve> {
        let order = net_order(c)?;
        if order != EndOrder::G0 && !matches!(c.source, CurveSource::Edges { .. }) {
            return Err(KernelError::Invalid(format!("{}: G1 and G2 apply only to a body's edges", c.label)));
        }
        if c.strength != 1.0 && order == EndOrder::G0 {
            return Err(KernelError::Invalid(format!("{}: a tangent strength applies only to a curve with G1 or G2", c.label)));
        }
        if !(c.strength.is_finite() && (MIN_TANGENT_STRENGTH..=MAX_TANGENT_STRENGTH).contains(&c.strength)) {
            return Err(KernelError::Invalid(format!(
                "{}: the tangent strength must be a number from {MIN_TANGENT_STRENGTH} to {MAX_TANGENT_STRENGTH}, not {}",
                c.label, c.strength
            )));
        }
        let source = match &c.source {
            CurveSource::Sketch { plane, segs } => {
                if segs.is_empty() || segs.len() > MAX_CHAIN_CURVES {
                    return Err(KernelError::Invalid(format!("{} has no curves, or too many", c.label)));
                }
                ScxSource::Side(sketch_side(&c.label, plane, segs, doc)?)
            }
            CurveSource::Points(pts) => ScxSource::Points(pts.iter().map(|p| point3(*p)).collect()),
            CurveSource::Path(path) => ScxSource::Points(path.points().into_iter().map(point3).collect()),
            CurveSource::Point(p) => {
                if !p.is_finite() {
                    return Err(KernelError::Invalid(format!("{} is not a finite point", c.label)));
                }
                ScxSource::Point(point3(*p))
            }
            CurveSource::Edges { body, at } => {
                if at.is_empty() || at.len() > MAX_EDGE_PICKS || at.iter().any(|p| !p.is_finite()) {
                    return Err(KernelError::Invalid(format!("{}: pick 1 to {MAX_EDGE_PICKS} points on its edges", c.label)));
                }
                let (chain, closed) = edge_chain(body, at)?;
                if closed {
                    return Err(KernelError::Invalid(format!("not supported yet: {} is a closed chain of edges", c.label)));
                }
                let edges = chain.iter().map(|(e, _)| body.edge_id(*e)).collect::<Result<Vec<_>>>()?;
                let brep = body.scx()?.clone();
                match edges.as_slice() {
                    [edge] => ScxSource::Edge { body: brep, edge: *edge },
                    _ => ScxSource::Chain { body: brep, edges },
                }
            }
        };
        Ok(ScxCurve { source, order, strength: c.strength })
    };
    let made = crate::scx::with_cx(|cx| -> Result<_> {
        let doc = *cx.doc;
        let nu: Vec<ScxCurve> = u.iter().map(|c| to_net(c, &doc)).collect::<Result<_>>()?;
        let nv: Vec<ScxCurve> = v.iter().map(|c| to_net(c, &doc)).collect::<Result<_>>()?;
        scx_surfacing::bridge::boundary_surface(&nu, &nv, cx).map_err(|e| describe(e, u, v))
    })?;
    let made = Body::of_scx(ScxBody::hold(made.body));
    let conditioned = u.iter().chain(v).any(|c| c.continuity != Continuity::G0);
    for c in u.iter().chain(v) {
        near_its_lines(c, &made, conditioned)?;
    }
    Ok(made)
}

/// `made` (a boundary surface) sewn into `target` along the edges they share: one body, a solid
/// when it closes the gap (`scx_surfacing::bridge::boundary_join`). Refused when they share no
/// edge.
pub fn boundary_join(target: &Body, made: &Body) -> Result<Body> {
    target.require_brep("join")?;
    let (t, m) = (target.scx_held()?, made.scx_held()?);
    let joined = crate::scx::with_cx(|cx| scx_surfacing::bridge::boundary_join(t.brep(), m.brep(), cx)).map_err(|e| describe(e, &[], &[]))?;
    Ok(Body::of_scx(ScxBody::hold(joined)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch_region;
    use solidcraft_values::{Loop2, Region2, Seg2, Vec2};

    fn line3(label: &str, a: Vec3, b: Vec3) -> BoundaryCurve<'static> {
        BoundaryCurve { label: label.into(), source: CurveSource::Points(vec![a, b]), continuity: Continuity::G0, strength: 1.0 }
    }

    /// The flat sheet y ∈ [−10, 0], x ∈ [0, 10] in z = 0, its edge along y = 0 open.
    fn sheet() -> Body {
        let sq = Loop2::polygon(&[Vec2::new(0.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0)]);
        patch_region(&Plane::XY, &Region2 { outer: sq, holes: vec![] }).unwrap()
    }

    /// A Coons patch through four lines is the hyperbolic paraboloid they bound: one face, the
    /// face's surface on it.
    #[test]
    fn coons_patch_of_lines_is_a_hyperbolic_paraboloid() {
        let p = |x: f64, y: f64| Vec3::new(x, y, x * y / 10.0);
        let body = boundary_surface(
            &[line3("u0", p(0.0, 0.0), p(10.0, 0.0)), line3("u1", p(0.0, 10.0), p(10.0, 10.0))],
            &[line3("v0", p(0.0, 0.0), p(0.0, 10.0)), line3("v1", p(10.0, 0.0), p(10.0, 10.0))],
        )
        .unwrap();
        assert!(body.is_surface() && body.face_count() == 1);
        let brep = body.scx().unwrap();
        let face = brep.faces().next().unwrap();
        assert!(matches!(face.surface(), scx_surface::Surface::Nurbs(_)), "a B-spline face");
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
            assert!(e.to_string().contains("edge"), "{e}");
        }
    }

    /// Refusals: G1 on a 3D curve, a strength on a G0 curve, points that are not a curve.
    #[test]
    fn bad_boundaries_are_refused() {
        let mut tangent = line3("t", Vec3::ZERO, Vec3::X);
        tangent.continuity = Continuity::G1;
        assert!(boundary_surface(&[tangent, line3("b", Vec3::Y, Vec3::new(1.0, 1.0, 0.0))], &[]).is_err());
        let mut strong = line3("s", Vec3::ZERO, Vec3::X);
        strong.strength = 2.0;
        assert!(boundary_surface(&[strong, line3("b", Vec3::Y, Vec3::new(1.0, 1.0, 0.0))], &[]).is_err());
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

    /// A half cylinder stitched from two quarter walls of one circle is one face to the user, its
    /// two pieces split only by a seam, and each rim one edge the seam cuts in two (#27910). A
    /// pick on either piece of a rim takes the whole rim: the surface between the two rims is
    /// the half cylinder, whichever quarter was picked, not a surface from one quarter of a rim.
    #[test]
    fn a_rim_cut_by_a_seam_is_taken_whole_from_a_pick_on_one_piece() {
        use solidcraft_math::det::DetMath;
        use std::f64::consts::PI;
        /// Main's fit tolerance, mm.
        const FIT_TOLERANCE: f64 = 1e-4;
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
            let faces: Vec<crate::bridge::SurfaceEval> =
                (0..made.face_count()).map(|f| crate::bridge::SurfaceEval::of(&made, f).unwrap().0).collect();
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
}
