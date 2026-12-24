//! The bosses standing on a face, by their footprints: what an application closes in a face's
//! outline before it keeps a concave round's material over that outline (tangency-labs/solidcraft
//! #38278). A round that covers a boss runs on above it, over the inner loop the boss leaves in
//! the face. Over a boss with a hole in it that would fill the hole, so such a boss's footprint
//! is not to be closed; it is named apart, since a round that covers it can't be built so.
//!
//! Not upstream (solidcore's). Whether a boss has a hole is read from its whole surface, never
//! from how many loops one of its faces has: a flat ring cut in two is two faces of one loop
//! each, and the shoulder under a narrower step is a ring of two loops round no hole. Two tests,
//! and neither changes when a face is split:
//!
//! - a hole right through (a tube, a pin drilled across): the boss's faces, closed by a cap over
//!   each foot, are a surface with a handle, or run on into the rest of the body
//!   (`Raised::closes_as_a_ball`);
//! - a blind hole, which leaves no handle (a bored pin's surface is a ball's, dented): its bottom
//!   is a place that nothing runs down from. A boss without one runs down to its foot from
//!   everywhere (`runs_down_to_its_foot`).
//!
//! The second also tells a boss from a pocket, whose floor lies below its rim. So a foot need not
//! be a sharp edge: a rounded one meets the face smoothly, as the rounded rim of a pocket does.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_or_smooth_edge;
use crate::geom::extent3d::Extent3d;
use crate::math::Transform;
use crate::query::api_queries::face_reach_tolerance;
use crate::topology::brep::mirror::transform_matrix;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::{p2 as face_p2, p4 as face_p4};
use crate::topology::loopuse::{is_outer_loop, loop_edges, loop_edgeuses};
use crate::topology::{edge, EdgeId, EdgeuseId, FaceId, LoopId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// How far, in degrees, the faces at an edge of a foot may turn away from each other and still
/// meet smoothly (a rounded foot, or the rounded rim of a pocket). It only leaves out early the
/// rims of plain holes, which turn by far more: what passes is judged by its levels.
const SMOOTH: f64 = 1.0;

/// The footprints on a face: a point on each, by whether an application may close it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Footprints {
    /// Of the bosses with no hole in them.
    pub bosses: Vec<Point3>,
    /// Of what else stands on the face: a boss with a hole in it, through or blind, one that
    /// hangs lower at its edge than where it is held, one that runs on into the body round the
    /// face, or one that can't be told from these. Filled in only where `bosses` is not empty.
    pub others: Vec<Point3>,
}

/// An inner loop of the support face with no sharp convex edge, and a point on it.
struct Foot {
    rim: Vec<EdgeId>,
    at: Point3,
}

/// What stands on one foot or more: every face reached from it without crossing the support.
#[derive(Default)]
struct Raised {
    faces: BTreeSet<FaceId>,
    edges: BTreeSet<EdgeId>,
    vertices: BTreeSet<VertexId>,
    /// The faces' loops, all together.
    loops: usize,
    /// The feet it stands on, by index.
    feet: BTreeSet<usize>,
    /// Whether it meets the support anywhere but at a foot: it is then part of the body around
    /// the support, reached through a hole.
    runs_on: bool,
}

impl Raised {
    /// Whether the faces, with a cap over each foot, close as a ball does, with no handle: Euler's
    /// `V - E + F = 2`, where a face of `n` loops counts `2 - n` (a disc with `n - 1` holes) and
    /// a cap 1.
    fn closes_as_a_ball(&self) -> bool {
        !self.runs_on
            && self.vertices.len() + 2 * self.faces.len() + self.feet.len()
                == self.edges.len() + self.loops + 2
    }
}

/// The footprints of what stands on the flat face `support` of `b`, the loop holding edge `but`
/// left out. A boss here stands on inner loops of the face, runs down to them from everywhere and
/// has no hole in it, through or blind; any number of steps on it, and a rounded foot, are part of
/// it. A hole or a pocket in the face is in neither list, whether its rim is sharp or rounded.
///
/// Each face of the body is visited once at most, however many bosses there are, so a boss has
/// no greatest number of faces. A boss a face or edge of which has no box is not known to be
/// without a hole, and is none.
///
/// `b` is left moved rigidly: give a copy.
///
/// # Errors
/// Those of the topology, of the test of the rims and of the move; a cancelled box.
pub fn boss_footprints(
    k: &mut Kernel,
    b: &mut Brep,
    support: FaceId,
    but: EdgeId,
) -> Result<Footprints> {
    let mut feet = Vec::new();
    let mut on_support = None;
    for l in face_p2::loops(b, support, false, None)? {
        if is_outer_loop(b, l)? {
            continue;
        }
        if let Some(foot) = foot(k, b, l, but)? {
            feet.push(foot);
            on_support = on_support.or(loop_edgeuses(b, l)?.first().copied());
        }
    }
    let (Some(first), Some(rim_use)) = (feet.first(), on_support) else {
        return Ok(Footprints::default());
    };
    let origin = first.at;
    let foot_of: BTreeMap<EdgeId, usize> = feet
        .iter()
        .enumerate()
        .flat_map(|(i, foot)| foot.rim.iter().map(move |&e| (e, i)))
        .collect();
    let mut bosses = Vec::new();
    let mut judged: BTreeSet<usize> = BTreeSet::new();
    for (i, foot) in feet.iter().enumerate() {
        if judged.contains(&i) {
            continue;
        }
        let raised = raised_from(b, support, &foot.rim, &foot_of)?;
        judged.extend(&raised.feet);
        if raised.closes_as_a_ball() {
            bosses.push(raised);
        }
    }
    if bosses.is_empty() {
        return Ok(Footprints::default());
    }
    // levels above the support are read as z
    let up = outward_at(k, b, rim_use)?;
    let [_, x, y] = up.make_unit_ortho_vectors(None)?;
    let to_plane = Transform::into_plane_frame(origin, x, y)?;
    transform_matrix(k, b, &to_plane.m, true)?;
    let mut plain: BTreeSet<usize> = BTreeSet::new();
    for boss in &bosses {
        if runs_down_to_its_foot(k, b, boss, &foot_of)? {
            plain.extend(&boss.feet);
        }
    }
    let mut found = Footprints::default();
    if plain.is_empty() {
        return Ok(found);
    }
    for (i, foot) in feet.iter().enumerate() {
        if plain.contains(&i) {
            found.bosses.push(foot.at);
        } else if stands_up_from(k, b, support, &foot.rim)? {
            found.others.push(foot.at);
        }
    }
    Ok(found)
}

/// Loop `l` as a foot: no edge of it sharp and convex, and `but` none of them.
fn foot(k: &Kernel, b: &mut Brep, l: LoopId, but: EdgeId) -> Result<Option<Foot>> {
    let rim: Vec<EdgeId> = loop_edges(b, l)?.into_iter().flatten().collect();
    if rim.contains(&but) {
        return Ok(None);
    }
    for &e in &rim {
        if !is_concave_or_smooth_edge(k, b, e, SMOOTH)? {
            return Ok(None);
        }
    }
    let Some(&e) = rim.first() else {
        return Ok(None);
    };
    let first = b.edge(e)?;
    let Some(curve) = first.curve.as_ref() else {
        return Ok(None);
    };
    let at = curve.evaluate_point(k, first.interval.evaluate(0.5))?;
    Ok(Some(Foot { rim, at }))
}

/// The outward unit normal of the face edge use `u` bounds, at the middle of its edge.
fn outward_at(k: &Kernel, b: &mut Brep, u: EdgeuseId) -> Result<Vec3> {
    let middle = match eu1::edge(b, u)? {
        Some(e) => b.edge(e)?.interval.evaluate(0.5),
        None => 0.0,
    };
    Ok(outward(k, b, u, middle)?.1)
}

/// What stands on the foot `rim` (a value of `foot_of`, which holds every foot's edges).
fn raised_from(
    b: &Brep,
    support: FaceId,
    rim: &[EdgeId],
    foot_of: &BTreeMap<EdgeId, usize>,
) -> Result<Raised> {
    let mut raised = Raised::default();
    let mut next = Vec::new();
    for &e in rim {
        for f in edge::faces(b, e, None)? {
            if f != support && raised.faces.insert(f) {
                next.push(f);
            }
        }
    }
    while let Some(f) = next.pop() {
        raised.loops += face_p2::loops(b, f, false, None)?.len();
        raised
            .vertices
            .extend(face_p4::vertices(b, f, None, false, None)?);
        for e in face_p4::edges(b, f, None, false, None)? {
            if !raised.edges.insert(e) {
                continue;
            }
            for other in edge::faces(b, e, None)? {
                if other != support {
                    if raised.faces.insert(other) {
                        next.push(other);
                    }
                } else if let Some(&i) = foot_of.get(&e) {
                    raised.feet.insert(i);
                } else {
                    raised.runs_on = true;
                }
            }
        }
    }
    Ok(raised)
}

/// Whether every face of `boss` runs down to a foot, `z` being the level above the support: its
/// lowest point lies on an edge of a foot, or on an edge shared with a face that does. The bottom
/// of a blind hole and the walls round it have their lowest points on each other or inside a face
/// (a dimple's) alone, so nothing leads down from them. The levels are the exact boxes', a face's
/// interior included, compared within the face's tolerance.
fn runs_down_to_its_foot(
    k: &Kernel,
    b: &mut Brep,
    boss: &Raised,
    foot_of: &BTreeMap<EdgeId, usize>,
) -> Result<bool> {
    let mut face_levels = BTreeMap::new();
    for &f in &boss.faces {
        let Some(z) = face_level(k, b, f)? else {
            return Ok(false);
        };
        face_levels.insert(f, z);
    }
    let mut edge_levels = BTreeMap::new();
    for &e in &boss.edges {
        let Some(z) = edge_level(k, b, e)? else {
            return Ok(false);
        };
        edge_levels.insert(e, z);
    }
    let mut down: BTreeSet<FaceId> = BTreeSet::new();
    let mut next: Vec<EdgeId> = boss
        .edges
        .iter()
        .copied()
        .filter(|e| foot_of.contains_key(e))
        .collect();
    while let Some(e) = next.pop() {
        let Some(&at) = edge_levels.get(&e) else {
            continue;
        };
        for f in edge::faces(b, e, None)? {
            if face_levels.get(&f).is_some_and(|&low| at <= low) && down.insert(f) {
                next.extend(face_p4::edges(b, f, None, false, None)?);
            }
        }
    }
    Ok(down.len() == boss.faces.len())
}

/// Whether the faces beside `support` at the foot `rim` rise from it: none reaches lower than the
/// edge it meets the support at, as the wall of a hole or the round at its rim does. `false` where
/// one has no box.
fn stands_up_from(k: &Kernel, b: &mut Brep, support: FaceId, rim: &[EdgeId]) -> Result<bool> {
    for &e in rim {
        let Some(at) = edge_level(k, b, e)? else {
            return Ok(false);
        };
        for f in edge::faces(b, e, None)? {
            if f == support {
                continue;
            }
            match face_level(k, b, f)? {
                Some(low) if at <= low => {}
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// The lowest level of face `f`, its interior included, raised by its tolerance.
fn face_level(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<f64>> {
    let exact = crate::query::face::p3::calculate_tight_bounding_box(k, &mut *b, f);
    let Some(z) = lowest(exact.map(Some))? else {
        return Ok(None);
    };
    Ok(Some(z + face_reach_tolerance(b, f)?))
}

/// The lowest level of edge `e`.
fn edge_level(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    lowest(crate::query::edge::calculate_tight_bounding_box(k, b, e))
}

/// The least `z` of a box; `None` where there is none to read.
///
/// # Errors
/// A cancelled box's.
fn lowest(exact: Result<Option<Extent3d>>) -> Result<Option<f64>> {
    match exact {
        Ok(found) => Ok(found
            .map(|x| (x.min().z, x.max().z))
            .filter(|(low, high)| low.is_finite() && low <= high)
            .map(|(low, _)| low)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}
