//! What a chamfer wider than the floor it runs on does at what stands there, as solidcore has it since
//! <https://github.com/tangency-labs/solidcraft/pull/43601>.
//!
//! scx builds it both ways: ending at a wall's foot, a boss's wall then growing down to the chamfer
//! ([`WallFoot::Stop`]), or cutting on under the wall ([`WallFoot::CutUnder`]). Either can leave the underside of
//! something that stands on the floor bare over the cut. solidcore does that only under a straight wall along
//! the whole floor, a step's; of anything else it keeps the material underneath.

use std::collections::BTreeSet;

use scx_blend::{BlendAsk, Blended, WallFoot};
use scx_bodyq::{Convexity, convex_mid, edge_middle, outward_normal};
use scx_brep::op::{NotHonoured, Warning, WarningKind};
use scx_brep::{Brep, EdgeId, EdgeShape, Entity, Face, FaceId, Origin, VertexId};
use scx_curve::Curve;
use scx_num::vector2d::Point2;
use scx_num::vector3d::Point3;
use scx_surface::{Surface, same_surface};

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
pub(super) fn right_of(body: &Brep, asks: &[BlendAsk], asked: Asked, stopped: &Blended, under: &Blended) -> Option<WallFoot> {
    let picks = picks(asks);
    let gone_past = feet(under);
    let ends_at: Vec<EdgeId> = feet(stopped).difference(&gone_past).filter(|(at, _)| picks.contains(at)).map(|&(_, foot)| foot).collect();
    if asked.keeps && !asked.two_sizes && picks.len() == 1 && ends_at.iter().any(|&foot| straight_or_closed(body, foot)) {
        return Some(WallFoot::Stop);
    }
    match undersides(body, asks, under) {
        Undersides { others: false, .. } => Some(WallFoot::CutUnder),
        Undersides { whole_walls: true, .. } => None,
        _ => (ends_at.is_empty() && !undersides(body, asks, stopped).others).then_some(WallFoot::Stop),
    }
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

/// What `made`, a round or a chamfer of the edges of `asks` on `body`, reached under.
pub(super) fn undersides(body: &Brep, asks: &[BlendAsk], made: &Blended) -> Undersides {
    let picks = picks(asks);
    let after = &made.done.body;
    let mut found = Undersides { whole_walls: false, others: false };
    let Some(region) = body.bounding_box() else { return found };
    let out = |of: &Brep, f: Face<'_>| outward_normal(of, f.id(), Point2::new(0.0, 0.0)).ok().flatten();
    let edges = |of: &Brep, f: Face<'_>| Places(f.uses().filter_map(|u| places(of, u.edge().id())).collect());
    let floors: Vec<Face<'_>> = body.faces().filter(|f| is_flat(f) && f.uses().any(|u| picks.contains(&u.edge().id()))).collect();
    let beside_picks: BTreeSet<VertexId> = picks.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).collect();
    let walls: Vec<_> = floors.iter().flat_map(|&f| whole_straight_walls(body, f, &picks, &beside_picks)).filter_map(|e| places(body, e)).collect();
    let left = Places(after.edges().filter_map(|e| places(after, e.id())).collect());
    for &floor in &floors {
        // The faces of a body on the floor's plane that look the other way.
        let other_way = |of: &Brep| {
            let turned = |f: &Face<'_>| matches!((out(body, floor), out(of, *f)), (Some(a), Some(b)) if a.dot(b) < 0.0);
            let on_it = |f: &Face<'_>| is_flat(f) && same_surface(floor.surface(), f.surface(), &region, body.resolution());
            of.faces().filter(|f| on_it(f) && turned(f)).map(|f| edges(of, f)).collect::<Vec<Places>>()
        };
        let before = other_way(body);
        for bare in other_way(after).iter().filter(|bare| !before.iter().any(|b| b.same(bare))) {
            if walls.iter().any(|wall| bare.has(wall)) {
                found.whole_walls = true;
            } else {
                found.others = true;
            }
        }
        found.others |=
            floor.uses().map(|u| u.edge().id()).any(|e| stands_as_a_cone(body, floor, e) && places(body, e).is_some_and(|p| !left.has(&p)));
    }
    found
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
    /// Whether the edges are the same as `other`'s.
    fn same(&self, other: &Places) -> bool {
        self.0.len() == other.0.len() && self.0.iter().all(|p| other.has(p))
    }

    /// Whether an edge runs as `p` does, either way round.
    fn has(&self, &[a, b, middle]: &[Point3; 3]) -> bool {
        self.0.iter().any(|&[c, d, m]| super::near(middle, m) && (super::near(a, c) && super::near(b, d) || super::near(a, d) && super::near(b, c)))
    }
}
