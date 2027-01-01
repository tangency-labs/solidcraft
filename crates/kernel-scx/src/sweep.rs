//! Sweeps along a path of lines and arcs, and along a helix.
//!
//! Each wall is named by the segments of the profile it was swept from, and the caps by their end,
//! as scx's record of the sweep tells them. scx 0.10.0 also sweeps along free-form paths, and with a
//! twist, a size or rails round corners, but doesn't say there which face came from what: those are
//! not asked of it, so that no body comes back without its history.

mod words;

use std::sync::Arc;

use cad_geom::numbered::{NumberedLoop, NumberedRegion};
use cad_geom::plane_geom::normal_towards;
use cad_geom::prelude::*;
use cad_geom::profile::ArcMap;
use cad_geom::sketch::outline_turns;
use scx_brep::op::Outcome as _;
use scx_brep::{Brep, Document, FaceId, Region};
use scx_make::{LawPoint, Made, Orientation, PathFrame, Piece, Rail, Rails, Screw, ScrewAxis, Shape, SweepFaces};
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::{
    BackendError, Helix, PathSpan, Plane, PointPath, PointPiece, RailFit, Region2, Seg2, SweepOptions, SweepOrientation, Vec2, Vec3,
};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::drawn::{Profile, invalid, numbered};
use crate::frame::{direction, frame, point, vector};
use crate::loft::rail_curve;
use crate::primitive::cap;
use crate::refusal::{fault, not_asked, sorted};
use crate::warned;

const WHAT: &str = "sweep";
/// The least angle between a path and the plane of a profile kept upright along it (5°), and the least
/// sine between the path and the direction a profile is kept to: solidcore's.
const LEAST_CROSSING: f64 = 5.0 * std::f64::consts::PI / 180.0;
const LEAST_SINE: f64 = 1e-3;
/// How far apart the directions of two pieces of a path may be where it runs on smoothly: a path has a
/// corner too rather than none.
pub(crate) const SMOOTH: f64 = 1e-6;

/// `region` on `plane` swept along `path` as `options` say.
///
/// # Errors
/// scx refuses the sweep or can't name its faces, or the work was cancelled.
pub(crate) fn along(plane: &Plane, region: &Region2, path: &[PathSpan], options: &SweepOptions) -> Result<ScxBody, BackendError> {
    options.check().map_err(|e| invalid(e.to_string()))?;
    let pieces = path.iter().map(piece).collect::<Result<Vec<_>, _>>()?;
    let law = path_frame(options)?;
    let first = path.first().ok_or_else(|| invalid("the path has no segment"))?;
    let (ahead, _) = first.tangents().ok_or_else(|| invalid("the path has no direction at its start"))?;
    let upright = options.orientation == SweepOrientation::Parallel;
    // A profile faces along the path, or as it was drawn where it is kept upright.
    let (_, back) = normal_towards(plane.normal(), ahead, 0.0, false);
    let (on, profile) = seen_from(plane, &numbered(region)?, first.start(), back && !upright);
    let profile = Profile::read(WHAT, &profile)?;
    let joins = profile.joins(&[]);
    let frame = frame(on.origin, on.normal(), on.x)?;
    if curves_in_pieces(region) {
        return Err(not_asked(WHAT, "scx isn't told which pieces of the profile are one curve, and would make a wall of each"));
    }
    if long_arc_and_corner(path, &pieces) {
        return Err(not_asked(WHAT, "scx can cut a corner wrong, or sweep through the start, where the path also turns more than half a circle"));
    }
    if tapers_flat_walls(region, &pieces, options) {
        return Err(not_asked(WHAT, "scx holds the flat walls of a straight sweep that changes size as nets, and not as planes"));
    }
    let made = with_cx(WHAT, &Document::default(), |cx| {
        let (region, res) = (profile.drawn.region(), cx.doc.resolution());
        // scx reads the path for this profile: what is a smooth joint depends on how far it reaches.
        let route = scx_make::sweep_path(&pieces, region, res).map_err(scx_make::MakeError::from).map_err(|e| sorted(WHAT, e.kind(), e))?;
        if !scx_make::has_walls(&route, &law, res) {
            return Err(not_asked(
                WHAT,
                "scx doesn't name the faces of a sweep that turns or changes size along a path with corners or a closed path",
            ));
        }
        scx_make::sweep_joined(region, &joins, &frame, &route, &law, cx).map_err(|e| words::refused(&e, path, &options.rails))
    })?;
    // scx gives back an empty body for a closed path listed from the corner before the profile's (scx issue 4373).
    let closed = path.last().is_some_and(|last| last.end().dist(first.start()) <= Document::default().resolution().zone().mm());
    if closed && !has_solid(&made.body) {
        return Err(not_asked(WHAT, "scx makes an empty body of this closed path"));
    }
    named(made, &profile)
}

/// Whether a curve of `region` is drawn in pieces that run smoothly on into each other, as a spline through
/// several points, an ellipse or a line drawn on is. solidcore may make one wall of them, as it is told which
/// are one curve.
fn curves_in_pieces(region: &Region2) -> bool {
    std::iter::once(&region.outer).chain(&region.holes).any(|l| {
        let smooth = outline_turns(&l.segs).into_iter().map(|(turn, _)| turn.abs() <= SMOOTH);
        let before = l.segs.iter().cycle().skip(l.segs.len().saturating_sub(1));
        l.segs.len() > 1 && before.zip(&l.segs).zip(smooth).any(|((a, b), smooth)| smooth && goes_on(a, b))
    })
}

/// Whether `b` can be a piece of the curve that `a` is one of.
fn goes_on(a: &Seg2, b: &Seg2) -> bool {
    use Seg2::{Bezier, Conic, Cubic, Line};
    matches!((a, b), (Line { .. }, Line { .. }) | (Conic { .. }, Conic { .. }) | (Cubic { .. } | Bezier { .. }, Cubic { .. } | Bezier { .. }))
}

/// Whether `path` has a corner and its arcs, about whatever centres, turn by more than half a circle
/// together, so that what is swept at the corner can reach back to where the path has been.
fn long_arc_and_corner(path: &[PathSpan], pieces: &[Piece]) -> bool {
    let turned: f64 = pieces
        .iter()
        .map(|p| match *p {
            Piece::Arc { angle, .. } => angle,
            _ => 0.0,
        })
        .sum();
    turned > std::f64::consts::PI && corner(path, SMOOTH)
}

/// Whether the unit directions of two neighbours in `path` are more than `apart` from each other where
/// they meet.
pub(crate) fn corner(path: &[PathSpan], apart: f64) -> bool {
    path.windows(2).any(|w| match w {
        [a, b] => matches!((a.tangents(), b.tangents()), (Some((_, out)), Some((into, _))) if out.dist(into) > apart),
        _ => false,
    })
}

/// Whether a straight side of `region` sweeps a flat wall that leans: a profile that only changes size
/// along lines, which run straight on, since with a size scx takes no corners.
fn tapers_flat_walls(region: &Region2, path: &[Piece], options: &SweepOptions) -> bool {
    let mut sides = std::iter::once(&region.outer).chain(&region.holes).flat_map(|l| &l.segs);
    options.rails.is_empty()
        && options.twist == 0.0
        && options.scale != 1.0
        && path.iter().all(|p| matches!(p, Piece::Line { .. }))
        && sides.any(|s| matches!(s, Seg2::Line { .. }))
}

/// `region` on `plane` swept along `path`, whose polylines are lines and whose splines scx doesn't
/// name the faces of.
///
/// # Errors
/// As [`along`].
pub(crate) fn along_points(plane: &Plane, region: &Region2, path: &PointPath, options: &SweepOptions) -> Result<ScxBody, BackendError> {
    let mut spans = Vec::new();
    for piece in &path.pieces {
        match piece {
            PointPiece::Polyline(points) => spans.extend(points.windows(2).filter_map(|w| match w {
                [a, b] if a != b => Some(PathSpan::Line { a: *a, b: *b }),
                _ => None,
            })),
            PointPiece::Spans(given) => spans.extend_from_slice(given),
            PointPiece::Spline { .. } => return Err(free_form()),
        }
    }
    along(plane, region, &spans, options)
}

fn free_form() -> BackendError {
    not_asked(WHAT, "scx doesn't name the faces of a sweep along a free-form curve")
}

/// A span of the path as scx's piece of one. An arc turned backwards is the same arc about the axis
/// reversed.
fn piece(span: &PathSpan) -> Result<Piece, BackendError> {
    match *span {
        PathSpan::Line { a, b } => Ok(Piece::Line { from: point(a), to: point(b) }),
        PathSpan::Arc { a, center, axis, angle } => {
            let axis = direction(if angle < 0.0 { -axis } else { axis }).ok_or_else(|| invalid("an arc of the path has no axis"))?;
            Ok(Piece::Arc { centre: point(center), axis, start: point(a), angle: angle.abs() })
        }
        PathSpan::Curve { ref plane, ref seg } => match PathSpan::of_sketch(plane, seg) {
            PathSpan::Curve { .. } => Err(free_form()),
            span => piece(&span),
        },
        PathSpan::Bezier(_) => Err(free_form()),
    }
}

/// `region` on `plane` as it is on the same plane with its origin at the foot of `start`, seen from
/// behind where `back`.
fn seen_from(plane: &Plane, region: &NumberedRegion, start: Vec3, back: bool) -> (Plane, NumberedRegion) {
    let foot = plane.to_local(start);
    let side = if back { plane.flipped(false) } else { *plane };
    let to = |p: Vec2| {
        let p = p - foot;
        if back { Vec2::new(p.x, -p.y) } else { p }
    };
    let moved = region.map_loops(|l: &NumberedLoop| l.map_segs(|s| s.mapped(to, ArcMap::turn(0.0, back))));
    (Plane { origin: plane.to_world(foot), ..side }, moved)
}

/// How the profile turns and changes size along the path, as scx takes it.
fn path_frame(options: &SweepOptions) -> Result<PathFrame, BackendError> {
    if options.lean != 0.0 {
        return Err(not_asked(WHAT, "the profile is turned about the path where it starts"));
    }
    let rails = match options.rails.as_slice() {
        [] => None,
        [one] => Some(Rails::One(rail(one)?)),
        [one, two] => Some(Rails::Two(rail(one)?, rail(two)?)),
        _ => return Err(invalid("a sweep takes one or two guide rails")),
    };
    if let Some(rails) = rails {
        return Ok(PathFrame::Railed { rails, fit: fit(options.rail_fit) });
    }
    let orientation = match &options.orientation {
        SweepOrientation::Perpendicular => Orientation::Perpendicular,
        SweepOrientation::Parallel => Orientation::Parallel { least_crossing: LEAST_CROSSING },
        SweepOrientation::Direction(d) => {
            Orientation::Direction { along: direction(*d).ok_or_else(|| invalid("the sweep's direction has no length"))?, least_sine: LEAST_SINE }
        }
        SweepOrientation::Stations(_) => return Err(not_asked(WHAT, "the profile is kept at an angle to the faces the path lies on")),
    };
    Ok(PathFrame::Shaped(Shape { orientation, twist: options.twist, end_scale: options.scale }))
}

/// How rails reshape a section. With one or two of them a loft saved with leaning stations scales it.
pub(crate) fn fit(fit: RailFit) -> scx_make::RailFit {
    match fit {
        RailFit::Scale | RailFit::LeaningWarp => scx_make::RailFit::Scale,
        RailFit::Stretch => scx_make::RailFit::Stretch,
    }
}

fn rail(points: &[Vec3]) -> Result<Rail, BackendError> {
    match *points {
        [a, b] => Ok(Rail::Line { from: point(a), to: point(b) }),
        _ => Ok(Rail::Nurbs(Arc::new(rail_curve(WHAT, points)?))),
    }
}

/// The sweep `made` of `profile`, its faces named.
fn named(made: Made<SweepFaces>, profile: &Profile) -> Result<ScxBody, BackendError> {
    let faces = &made.faces;
    let mut roles: Vec<(FaceId, FaceOrigin)> = Vec::new();
    roles.extend(faces.start.iter().map(|&f| cap(f, false)));
    roles.extend(faces.end.iter().map(|&f| cap(f, true)));
    for walls in &faces.walls {
        // A wall on a bend's axis, or buried in the sweep, has no face; one the sweep runs through has several.
        let walls: Vec<Vec<Vec<FaceId>>> = walls.iter().map(|l| l.iter().map(|w| w.faces()).collect()).collect();
        name(profile, &walls, &mut roles)?;
    }
    let mut mitres = Vec::new();
    for corner in &faces.corners {
        name(profile, &corner.leads, &mut roles)?;
        // A face on the plane of a mitre is swept from nothing that was drawn.
        mitres.extend_from_slice(&corner.mitre);
    }
    solid(WHAT, &made.body)?;
    let notes = warned::notes(WHAT, &made.warnings(), &made.body, &[], words::said)?;
    Ok(ScxBody::from_nothing_and(made.body, &roles, &mitres)?.with_notes(notes))
}

fn has_solid(body: &Brep) -> bool {
    body.regions().any(Region::is_solid)
}

/// Nothing if `body` has a solid in it: one without is no result.
pub(crate) fn solid(what: &str, body: &Brep) -> Result<(), BackendError> {
    if has_solid(body) { Ok(()) } else { Err(fault(what, "it made an empty body")) }
}

/// Adds to `roles` the segments that each of `walls`, the faces by loop and segment, was swept from.
fn name(profile: &Profile, walls: &[Vec<Vec<FaceId>>], roles: &mut Vec<(FaceId, FaceOrigin)>) -> Result<(), BackendError> {
    for (l, walls) in walls.iter().enumerate() {
        for (i, faces) in walls.iter().enumerate() {
            for &segment in profile.built_from(l, i)? {
                roles.extend(faces.iter().map(|&f| crate::primitive::side(f, segment)));
            }
        }
    }
    Ok(())
}

/// The outline of `region` on `plane` turned about the axis of `helix` as it rises: a screw sweeps
/// no holes, on solidcore either.
///
/// `continuous_flanks` needs no asking: scx makes one wall a segment however many turns it has, never
/// one split across a cylinder's seam, which is what solidcore makes where it is false.
///
/// # Errors
/// scx refuses the helix, or the work was cancelled.
pub(crate) fn along_helix(plane: &Plane, region: &Region2, helix: &Helix<'_>) -> Result<ScxBody, BackendError> {
    const WHAT: &str = "helical sweep";
    if !(helix.turns.is_finite() && helix.turns > 0.0 && helix.pitch.is_finite()) {
        return Err(invalid("a helix needs more than 0 turns and a pitch that is a number"));
    }
    let outline = NumberedRegion { holes: Vec::new(), ..numbered(region)? };
    let profile = Profile::read(WHAT, &outline)?;
    let law = helix.law.unwrap_or_default().iter().map(|&(turn, offset)| LawPoint { turn, offset }).collect();
    let motion = Screw { pitch: helix.pitch, turns: helix.turns, law };
    let axis = ScrewAxis { origin: point(helix.origin), direction: vector(helix.axis) };
    let frame = frame(plane.origin, plane.normal(), plane.x)?;
    let made = with_cx(WHAT, &Document::default(), |cx| {
        scx_make::screw(profile.drawn.region(), &frame, axis, &motion, cx).map_err(|e| sorted(WHAT, e.kind(), e))
    })?;
    let mut roles: Vec<(FaceId, FaceOrigin)> = Vec::new();
    roles.extend(made.faces.start.iter().map(|&f| cap(f, false)));
    roles.extend(made.faces.end.iter().map(|&f| cap(f, true)));
    name(&profile, &made.faces.walls, &mut roles)?;
    solid(WHAT, &made.body)?;
    let notes = warned::notes(WHAT, &made.warnings(), &made.body, &[], words::said)?;
    Ok(ScxBody::from_nothing(made.body, &roles)?.with_notes(notes))
}
