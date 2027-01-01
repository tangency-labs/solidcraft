//! What a chamfer wider than the floor it runs on does at the walls that stand there, as solidcore has it.
//!
//! scx builds it both ways: ending at a wall's foot, a boss's wall then growing down to the chamfer
//! ([`WallFoot::Stop`]), or cutting on under the wall ([`WallFoot::CutUnder`]). solidcore has no such choice.
//! It was measured on blocks, bosses, lips and steps, with [`right_of`] as the outcome. Where the walls are
//! none of those measured, nothing is chosen.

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
/// one solidcore makes. `None` where it can't be told.
///
/// - Of one edge alone at one distance, with its edges kept, it ends at the foot of a wall that stands along
///   the whole floor, where that foot is straight or closed. Under half a shaft's shoulder it cuts on.
/// - Otherwise it cuts on under flat walls, a cone and a lying rod, and under
///   any wall along the whole floor.
/// - The wall of a round boss in the middle of the floor grows down to it. Solidcore refuses one that stands at
///   the floor's rim, so that isn't chosen here either.
pub(super) fn right_of(body: &Brep, asks: &[BlendAsk], asked: Asked, stopped: &Blended, under: &Blended) -> Option<WallFoot> {
    let picks = picks(asks);
    let ends_at = |&(at, foot): &(EdgeId, EdgeId)| picks.contains(&at) && straight_or_closed(body, foot);
    if asked.keeps && !asked.two_sizes && picks.len() == 1 && feet(stopped).difference(&feet(under)).any(ends_at) {
        return Some(WallFoot::Stop);
    }
    let ends = made_corners(under);
    let (stopped, under) = (Places::of(&stopped.done.body), Places::of(&under.done.body));
    let kept = |e: EdgeId| places(body, e).is_some_and(|p| stopped.has(&p) && under.has(&p));
    let beside_picks: BTreeSet<VertexId> = picks.iter().filter_map(|&e| body.edge(e)).flat_map(|e| e.ends()).collect();
    let (mut flat, mut round) = (false, false);
    for face in body.faces() {
        let floor = face.uses().any(|u| picks.contains(&u.edge().id()));
        let alone = face.loops().len() == 1;
        for ring in face.loops() {
            let edges: Vec<EdgeId> = ring.uses().map(|u| u.edge().id()).collect();
            let outline = alone || ring.record().is_outer(face.surface())?;
            if edges.iter().any(|e| picks.contains(e)) && !outline {
                return None;
            }
            if outline {
                // Of a round wall at a rim nothing is known from solidcore, but where it runs along the whole floor.
                let along = |e: EdgeId| floor && from_side_to_side(body, e, &edges, &beside_picks);
                if edges.iter().any(|&e| !kept(e) && !along(e) && stands_round(body, face, e)) {
                    return None;
                }
                // A floor's outline always changes at the picked edge. Farther on, it does where a wall stands.
                let far = |e: EdgeId| !body.edge(e).is_some_and(|e| e.ends().into_iter().any(|v| beside_picks.contains(&v)));
                flat |= floor && edges.iter().any(|&e| far(e) && !kept(e));
            } else if !edges.iter().all(|&e| kept(e)) {
                if !floor {
                    return None;
                }
                match walls(body, face, &edges)? {
                    // A hole's wall goes down from the floor, and the chamfer cuts into it either way.
                    Walls::Down => {}
                    Walls::Round => round = true,
                    Walls::Flat => {
                        // Where the chamfer ends right at a corner of the walls, solidcore goes by either.
                        let corners = edges.iter().filter_map(|&e| places(body, e)).flat_map(|[a, b, _]| [a, b]);
                        if corners.into_iter().any(|c| ends.iter().any(|&p| super::near(c, p))) {
                            return None;
                        }
                        flat = true;
                    }
                }
            }
        }
    }
    match (flat, round) {
        (true, true) => None,
        (false, true) => Some(WallFoot::Stop),
        (_, false) => Some(WallFoot::CutUnder),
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

/// Whether `made`, a round or a chamfer of the edges of `asks` on `body`, took the whole foot of something that stands on
/// the floor and is held elsewhere too, and left the rest of it hanging over the cut: its underside is bare, and
/// the blend doesn't end in it. scx does that with either [`WallFoot`], without a warning.
pub(super) fn leaves_hanging(body: &Brep, asks: &[BlendAsk], made: &Blended) -> bool {
    let picks = picks(asks);
    let after = &made.done.body;
    let (Some(region), before) = (body.bounding_box(), Places::of(body)) else { return false };
    let up = |body: &Brep, f: Face<'_>| outward_normal(body, f.id(), Point2::new(0.0, 0.0)).ok().flatten();
    let is_flat = |f: &Face<'_>| matches!(f.surface(), Surface::Plane(_));
    let cut: BTreeSet<EdgeId> = made.made.iter().filter_map(|m| after.face(m.face())).flat_map(|f| f.uses()).map(|u| u.edge().id()).collect();
    body.faces().filter(|f| is_flat(f) && f.uses().any(|u| picks.contains(&u.edge().id()))).any(|floor| {
        let rim = Places(floor.uses().filter_map(|u| places(body, u.edge().id())).collect());
        after.faces().filter(is_flat).any(|f| {
            let at = |e: EdgeId, all: &Places| places(after, e).is_some_and(|p| all.has(&p));
            same_surface(floor.surface(), f.surface(), &region, body.resolution())
                && matches!((up(body, floor), up(after, f)), (Some(a), Some(b)) if a.dot(b) < 0.0)
                && f.uses().any(|u| at(u.edge().id(), &rim))
                && !f.uses().any(|u| cut.contains(&u.edge().id()) && !at(u.edge().id(), &before))
        })
    })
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

enum Walls {
    /// Of a hole or a pocket.
    Down,
    /// Flat, a cone's or a lying rod's: cut under.
    Flat,
    /// A round rod's or a ball's: grows down to the chamfer.
    Round,
}

/// Whether a wall that is neither flat nor a cone stands on the flat face `floor` along `e`, or may.
fn stands_round(body: &Brep, floor: Face<'_>, e: EdgeId) -> bool {
    let mut others = body.edge(e).into_iter().flat_map(|e| e.fins()).filter(|fin| fin.face != floor.id()).filter_map(|fin| body.face(fin.face));
    matches!(floor.surface(), Surface::Plane(_))
        && others.any(|wall| !matches!(wall.surface(), Surface::Plane(_) | Surface::Cone(_)))
        && !matches!(convex_mid(body, e, SMOOTH), Ok(Convexity::Convex | Convexity::Tangent))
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

/// The corners of the faces a blend made.
fn made_corners(made: &Blended) -> Vec<Point3> {
    let body = &made.done.body;
    let faces = made.made.iter().filter_map(|m| body.face(m.face()));
    faces.flat_map(|f| f.uses()).flat_map(|u| u.edge().ends()).filter_map(|v| body.vertex(v)).map(|v| v.point()).collect()
}

/// The walls along `ring`, a loop inside the flat face `floor`, where they all go down from it, or all stand on
/// it and are of one kind.
fn walls(body: &Brep, floor: Face<'_>, ring: &[EdgeId]) -> Option<Walls> {
    if !matches!(floor.surface(), Surface::Plane(_)) {
        return None;
    }
    let (mut down, mut flat, mut round) = (false, false, false);
    for &e in ring {
        if matches!(convex_mid(body, e, SMOOTH).ok()?, Convexity::Convex) {
            down = true;
            continue;
        }
        let edge = body.edge(e)?;
        let EdgeShape::Curve { curve, .. } = edge.shape() else { return None };
        for wall in edge.fins().map(|fin| fin.face).filter(|&f| f != floor.id()) {
            match (curve, body.face(wall)?.surface()) {
                (Curve::Line(_), Surface::Plane(_)) => flat = true,
                (Curve::Line(_), Surface::Cylinder(_)) | (Curve::Circle(_), Surface::Cone(_)) => flat = true,
                (_, Surface::Cylinder(_) | Surface::Sphere(_)) => round = true,
                _ => return None,
            }
        }
    }
    match (down, flat, round) {
        (true, false, false) => Some(Walls::Down),
        (false, true, false) => Some(Walls::Flat),
        (false, false, true) => Some(Walls::Round),
        _ => None,
    }
}

/// The ends and the middle of edge `e`.
fn places(body: &Brep, e: EdgeId) -> Option<[Point3; 3]> {
    let [a, b] = body.edge(e)?.ends().map(|v| body.vertex(v).map(|v| v.point()));
    Some([a?, b?, edge_middle(body, e)?])
}

/// Where the edges of a body are.
struct Places(Vec<[Point3; 3]>);

impl Places {
    fn of(body: &Brep) -> Places {
        Places(body.edges().filter_map(|e| places(body, e.id())).collect())
    }

    /// Whether an edge runs as `p` does, either way round.
    fn has(&self, &[a, b, middle]: &[Point3; 3]) -> bool {
        self.0.iter().any(|&[c, d, m]| super::near(middle, m) && (super::near(a, c) && super::near(b, d) || super::near(a, d) && super::near(b, c)))
    }
}
