//! What a chamfer wider than the floor it runs on does at what stands there, as solidcore has it since
//! <https://github.com/tangency-labs/solidcraft/pull/43601>.
//!
//! scx builds it both ways: ending at a wall's foot, a boss's wall then growing down to the chamfer
//! ([`WallFoot::Stop`]), or cutting on under the wall ([`WallFoot::CutUnder`]). Either can leave the underside of
//! something that stands on the floor bare over the cut. solidcore does that only under a straight wall along
//! the whole floor, a step's; of anything else it keeps the material underneath.

use std::collections::BTreeSet;

use scx_blend::{BlendAsk, Blended, WallFoot};
use scx_bodyq::{Convexity, convex_mid, edge_distance, edge_middle, face_uv, outward_normal_near};
use scx_brep::op::{Cx, NotHonoured, Warning, WarningKind};
use scx_brep::{Brep, Document, EdgeId, EdgeShape, Entity, Face, FaceId, Origin, UvSide, VertexId};
use scx_curve::Curve;
use scx_num::vector3d::{Point3, Vec3};
use scx_surface::{Surface, same_surface};
use solidcraft_kernel_api::BackendError;

use crate::call::with_cx;
use crate::history::ALONG;
use crate::picks::SMOOTH;

/// What the user asked of a chamfer, as far as it bears on walls.
#[derive(Clone, Copy)]
pub(super) struct Asked {
    /// The edges beyond are to be kept.
    pub(super) keeps: bool,
    /// Two distances, or a distance and an angle.
    pub(super) two_sizes: bool,
}

/// Which of `stopped` and `under`, two chamfers of the edges of `asks` on `body` that differ in shape, is the
/// one solidcore makes. `None` where neither is.
///
/// - Of one edge alone at one distance, with its edges kept, it ends at the foot of a wall that stands along
///   the whole floor, where that foot is straight or closed.
/// - Otherwise it cuts on under a straight wall that stands along the whole floor, and keeps the material
///   under anything else. scx does one or the other for the whole chamfer, so where it reaches both, neither
///   is right.
pub(super) fn right_of(body: &Brep, asks: &[BlendAsk], asked: Asked, stopped: &Blended, under: &Blended) -> Result<Option<WallFoot>, BackendError> {
    let picks = picks(asks);
    let gone_past = feet(under);
    let ends_at: Vec<EdgeId> = feet(stopped).difference(&gone_past).filter(|(at, _)| picks.contains(at)).map(|&(_, foot)| foot).collect();
    if asked.keeps && !asked.two_sizes && picks.len() == 1 && ends_at.iter().any(|&foot| straight_or_closed(body, foot)) {
        return Ok(Some(WallFoot::Stop));
    }
    Ok(match undersides(body, asks, under)? {
        Undersides { others: false, .. } => Some(WallFoot::CutUnder),
        Undersides { whole_walls: true, .. } => None,
        _ => (ends_at.is_empty() && !undersides(body, asks, stopped)?.others).then_some(WallFoot::Stop),
    })
}

/// Whether `stopped`, a chamfer of one edge that scx can't build cutting on under the wall, ends at the foot
/// of a wall along the whole floor: nothing of the floor beside the edge is left.
pub(super) fn takes_the_floor(body: &Brep, asks: &[BlendAsk], asked: Asked, stopped: &Blended) -> bool {
    let picks = picks(asks);
    if !asked.keeps || asked.two_sizes || picks.len() != 1 {
        return false;
    }
    let faces = |e: EdgeId| body.edge(e).into_iter().flat_map(|e| e.fins()).map(|fin| fin.face).collect::<BTreeSet<FaceId>>();
    let changes = &stopped.done.changes.faces;
    let left = |floor: FaceId| {
        stopped.done.body.faces().any(|f| changes.origins(f.id()).map_or(f.id() == floor, |from| from.iter().any(|o| *o == Origin::Face(floor))))
    };
    feet(stopped).iter().filter(|&&(at, foot)| picks.contains(&at) && straight_or_closed(body, foot)).any(|&(at, foot)| {
        let mut floors = faces(at).intersection(&faces(foot)).copied().collect::<Vec<_>>().into_iter();
        floors.next().is_some_and(|floor| floors.next().is_none() && !left(floor))
    })
}

/// Whether edge `e` is a straight line or ends where it begins.
fn straight_or_closed(body: &Brep, e: EdgeId) -> bool {
    body.edge(e).is_some_and(|e| {
        let [a, b] = e.ends();
        a == b || matches!(e.shape(), EdgeShape::Curve { curve: Curve::Line(_), .. })
    })
}

/// What a round or a chamfer reached under, of what stands on the floor.
pub(super) struct Undersides {
    /// A straight wall along the whole floor, its underside left bare.
    whole_walls: bool,
    /// Anything else left bare, which scx doesn't warn of; or a cone. scx carries a cone's own wall on down to
    /// the blend, where solidcore keeps a straight column under its foot.
    pub(super) others: bool,
}

/// What `made`, a round or a chamfer of the edges of `asks` on `body`, reached under. Where it cut an old face, a
/// new one on the same surface that looks the other way is the underside of what stood there.
///
/// # Errors
/// That the work it is for was cancelled.
pub(super) fn undersides(body: &Brep, asks: &[BlendAsk], made: &Blended) -> Result<Undersides, BackendError> {
    with_cx("blend", &Document::default(), |cx| Ok(bared(body, asks, made, cx)))
}

/// [`undersides`]. What it finds after a cancel is not used, so it ends early then.
fn bared(body: &Brep, asks: &[BlendAsk], made: &Blended, cx: &Cx<'_>) -> Undersides {
    let picks = picks(asks);
    let (after, changes) = (&made.done.body, &made.done.changes.faces);
    let mut found = Undersides { whole_walls: false, others: false };
    let Some(region) = body.bounding_box() else { return found };
    let edges = |of: &Brep, f: Face<'_>| Places(f.uses().filter_map(|u| places(of, u.edge().id())).collect());
    let beside = |f: Face<'_>| f.uses().any(|u| picks.contains(&u.edge().id()));
    let floors = body.faces().filter(|&f| is_flat(&f) && beside(f));
    let beside_picks: BTreeSet<VertexId> = picks.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).collect();
    let walls: Vec<_> = floors.flat_map(|f| whole_straight_walls(body, f, &picks, &beside_picks)).filter_map(|e| places(body, e)).collect();
    // Whether a face of either body isn't in the other as it is.
    let changed = |f: Face<'_>| after.face(f.id()).is_none() || changes.origins(f.id()).is_some() || changes.touch(f.id()).is_some();
    for new in after.faces().filter(|&f| changed(f)) {
        if cx.stop.is_set() {
            return found;
        }
        let there: Vec<Face<'_>> = body.faces().filter(|old| same_surface(old.surface(), new.surface(), &region, body.resolution())).collect();
        let outline = edges(after, new);
        let at = new.uses().find_map(|u| edge_middle(after, u.edge().id()));
        // Whether an old face looks the same way as the new one. Where that can't be told it may not.
        let alike = |old: Face<'_>| {
            let looks = |of: &Brep, f: Face<'_>| at.and_then(|at| looks(of, f, at, cx));
            matches!((looks(body, old), looks(after, new)), (Some(a), Some(b)) if a.dot(b) > 0.0)
        };
        // A piece of an old face that looked the same way isn't bared. One that grew is, as of a boss that stands
        // out over the floor's side.
        let a_piece = || {
            let before: Vec<Face<'_>> = there.iter().copied().filter(|&old| alike(old)).collect();
            outline.0.iter().flatten().all(|&p| before.iter().any(|old| reaches(body, *old, p, cx)))
        };
        // Away from the picked edges a wall that grew down to the cut can be in one plane with a face that looks
        // the other way. So there a new face counts only where no old one looked its way.
        let stood_on = |old: Face<'_>| changed(old) && !alike(old) && (beside(old) || !there.iter().any(|&f| alike(f)));
        if !there.iter().any(|&old| stood_on(old)) || a_piece() {
            continue;
        }
        if walls.iter().any(|wall| outline.has(wall)) {
            found.whole_walls = true;
        } else {
            found.others = true;
        }
    }
    let left = Places(after.edges().filter_map(|e| places(after, e.id())).collect());
    found.others |= body.faces().filter(is_flat).any(|floor| {
        let mut feet = floor.uses().map(|u| u.edge().id()).filter(|&e| stands_as_a_cone(body, floor, e));
        feet.any(|e| places(body, e).is_some_and(|p| !left.has(&p)))
    });
    found
}

/// Which way out of its material face `f` looks at `p`.
fn looks(body: &Brep, f: Face<'_>, p: Point3, cx: &Cx<'_>) -> Option<Vec3> {
    outward_normal_near(body, f.id(), p, &mut cx.budget(), cx.stop).ok().flatten()
}

/// Whether `p`, on the surface of `f`, is in the face or on an edge of it. Where that can't be told it isn't.
fn reaches(body: &Brep, f: Face<'_>, p: Point3, cx: &Cx<'_>) -> bool {
    let mut budget = cx.budget();
    face_uv(body, f.id(), p, &mut budget, cx.stop).is_ok_and(|at| matches!(at.side, Some(UvSide::Inside | UvSide::Near)))
        || f.uses().any(|u| edge_distance(body, u.edge().id(), p, &mut budget, cx.stop).is_ok_and(|away| away.mm() <= ALONG))
}

/// Whether a cone stands on `floor` along `e`, or may.
fn stands_as_a_cone(body: &Brep, floor: Face<'_>, e: EdgeId) -> bool {
    let mut others = body.edge(e).into_iter().flat_map(|e| e.fins()).filter(|fin| fin.face != floor.id()).filter_map(|fin| body.face(fin.face));
    others.any(|wall| matches!(wall.surface(), Surface::Cone(_)))
        && !matches!(convex_mid(body, e, SMOOTH), Ok(Convexity::Convex | Convexity::Tangent))
}

fn is_flat(f: &Face<'_>) -> bool {
    matches!(f.surface(), Surface::Plane(_))
}

/// The straight edges that run from one side of `floor` to the other, but for the picked ones.
fn whole_straight_walls(body: &Brep, floor: Face<'_>, picks: &BTreeSet<EdgeId>, beside_picks: &BTreeSet<VertexId>) -> Vec<EdgeId> {
    let rings = floor.loops().map(|ring| ring.uses().map(|u| u.edge()).collect::<Vec<_>>());
    let mut found = Vec::new();
    for ring in rings {
        let ids: Vec<EdgeId> = ring.iter().map(|e| e.id()).collect();
        let whole = ring.iter().filter(|e| matches!(e.shape(), EdgeShape::Curve { curve: Curve::Line(_), .. }) && !picks.contains(&e.id()));
        found.extend(whole.map(|e| e.id()).filter(|&e| from_side_to_side(body, e, &ids, beside_picks)));
    }
    found
}

fn picks(asks: &[BlendAsk]) -> BTreeSet<EdgeId> {
    asks.iter().flat_map(|a| &a.edges).copied().collect()
}

/// The picks whose chamfer ends at a far edge, each with that edge.
fn feet(made: &Blended) -> BTreeSet<(EdgeId, EdgeId)> {
    let at = |w: &Warning| match (w.kind, w.entity) {
        (WarningKind::PickNotHonoured { why: NotHonoured::DistanceStopsAtEdge { edge } }, Entity::Edge(pick)) => Some((pick, edge)),
        _ => None,
    };
    made.done.report.warnings.iter().filter_map(at).collect()
}

/// Whether edge `e` of the floor's `outline` runs from one of its sides to the other: each of its ends is on an
/// edge that comes from a corner of a picked edge, and not both on the same one.
fn from_side_to_side(body: &Brep, e: EdgeId, outline: &[EdgeId], corners: &BTreeSet<VertexId>) -> bool {
    let ends = |e: EdgeId| body.edge(e).map(|e| e.ends());
    let side = |v: VertexId| {
        outline.iter().copied().find(|&s| s != e && ends(s).is_some_and(|at| at.contains(&v) && at.iter().any(|c| corners.contains(c))))
    };
    ends(e).is_some_and(|[a, b]| matches!((side(a), side(b)), (Some(a), Some(b)) if a != b))
}

/// The ends and the middle of edge `e`.
fn places(body: &Brep, e: EdgeId) -> Option<[Point3; 3]> {
    let [a, b] = body.edge(e)?.ends().map(|v| body.vertex(v).map(|v| v.point()));
    Some([a?, b?, edge_middle(body, e)?])
}

/// Where the edges of a body are.
struct Places(Vec<[Point3; 3]>);

impl Places {
    /// Whether an edge runs as `p` does, either way round.
    fn has(&self, &[a, b, middle]: &[Point3; 3]) -> bool {
        self.0.iter().any(|&[c, d, m]| super::near(middle, m) && (super::near(a, c) && super::near(b, d) || super::near(a, d) && super::near(b, c)))
    }
}
