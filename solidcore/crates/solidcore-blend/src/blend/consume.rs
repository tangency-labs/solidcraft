//! The plan of a convex blend whose bands swallow small faces whole: for an application that
//! builds it as the blend of the part with those faces taken out and their neighbours extended
//! to meet (solidcore-ops `blend::consume`).
//!
//! Not upstream (solidcore's). Where a round or chamfer is asked on two or more edges of one face
//! (a narrow strip between two picked edges, a small corner cut whose top and both uprights are
//! picked) and is wider than that face, the face lies wholly in what the blend takes off: the
//! ball rolls off it onto the faces beyond. [`plan`] names those faces, the faces across their
//! picked edges (whose new edges the application blends once the faces are taken out), a point on
//! each other picked edge (to find it again), and the tolerances the application tests the
//! result to: within the part as it was, up to what a boolean of coincident faces leaves.

use std::collections::BTreeSet;

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{bars, RunOut, RunOutKind};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p5::remove_topological_edges_and_vertices;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result};

/// A swallowed-faces plan ([`plan`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Consume {
    /// The faces with two or more picked edges: taken out.
    pub swallowed: Vec<FaceId>,
    /// Whether every edge of every one of those is picked. All are convex, so taking the faces out
    /// only adds material over them.
    pub rimmed: bool,
    /// The faces across picked edges of those: their new edges are blended.
    pub beyond: Vec<FaceId>,
    /// Those of `beyond` across a picked edge that no other picked edge runs on from, on that face,
    /// at both its ends: such a pick is answered only by a new edge of the face. One that others
    /// run on from (the top of a corner cut between two picked rims) is answered by their meeting.
    /// With each such pick, what its own round takes over its own length, where that is known: a
    /// pick the blend leaves nothing of there is gone with its face, and needs no answer.
    pub answer: Vec<(FaceId, Option<RunOut>)>,
    /// A point on each picked edge not on a swallowed face, its middle: found again on the part
    /// with the faces taken out.
    pub kept: Vec<Point3>,
    /// The middles of the edges nobody picked that lie on the line of a picked edge of a swallowed
    /// face, past an opening that cuts that line: the healed part's edge has no edge on its own
    /// line there to stop its round, so these must still be edges of the result.
    pub sharp: Vec<Point3>,
    /// The distance points are found within: a billionth of the part's size.
    pub tolerance: f64,
    /// The volume of the blend outside the part as it was below which it lies within it: a
    /// trillionth of the cube of the part's size.
    pub outside: f64,
}

/// The plan for the convex blend of size `size` (radius or distance) of `picked` of `b`: `None`
/// where an edge is concave (a blend that adds material is no heal's fill taken off) or no face
/// is swallowed. A face is taken as swallowed (a candidate the application's test of the result
/// settles) where two or more of its edges are picked, every vertex of it ends a picked edge of
/// it, and each of its other edges is no longer than [`ACROSS`] sizes: a strip between two
/// picked edges, or a small cut whose sides are picked, not a face the blend runs round.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], size: f64) -> Result<Option<Consume>> {
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let swallowed = swallowed_faces(b, picked, size)?;
    if swallowed.is_empty() {
        return Ok(None);
    }
    let mut rimmed = true;
    for &f in &swallowed {
        rimmed &= face_edges(b, f)?.iter().all(|e| picked.contains(e));
    }
    let mut beyond = BTreeSet::new();
    let mut answer = Vec::new();
    let mut kept = Vec::new();
    let mut lines = Vec::new();
    for &e in picked {
        let faces = edge::faces(b, e, None)?;
        if faces.iter().any(|f| swallowed.contains(f)) {
            lines.extend(points_on(k, b, e)?);
            for f in faces.into_iter().filter(|f| !swallowed.contains(f)) {
                beyond.insert(f);
                if !runs_on(b, e, f, picked, &swallowed)? {
                    answer.push((f, own_round(k, b, e, size)?));
                }
            }
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let interval = edge::interval(b, e)?;
        kept.push(curve.evaluate_point(k, interval.evaluate(0.5))?);
    }
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    let tolerance = (part * 1e-9).max(1e-9);
    let mut sharp = Vec::new();
    for e in b.edge_list().to_vec() {
        if picked.contains(&e) || lines.is_empty() {
            continue;
        }
        let Some(on) = points_on(k, b, e)? else {
            continue;
        };
        let along = |&[start, _, end]: &[Point3; 3]| {
            (end - start).length_and_unit().is_some_and(|(_, u)| {
                on.iter()
                    .all(|&p| (p - start).cross(u).length() <= tolerance)
            })
        };
        if lines.iter().any(along) {
            sharp.push(on[1]);
        }
    }
    Ok(Some(Consume {
        swallowed: swallowed.into_iter().collect(),
        rimmed,
        beyond: beyond.into_iter().collect(),
        answer,
        kept,
        sharp,
        tolerance,
        outside: part * part * part * 1e-12,
    }))
}

/// The faces the blend of size `size` of `picked` is taken to swallow ([`plan`]).
fn swallowed_faces(b: &Brep, picked: &[EdgeId], size: f64) -> Result<BTreeSet<FaceId>> {
    let mut swallowed = BTreeSet::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if !swallowed.contains(&f) && is_swallowed(b, f, picked, size)? {
                swallowed.insert(f);
            }
        }
    }
    Ok(swallowed)
}

/// Whether the faces [`plan`] would take out of `b` are one set joined edge to edge: the heal
/// takes no other (`FeatureExecutive::add_feature` collects its faces from the first across their
/// edges), so there is nothing to plan for the lands of a grooved shaft. `false` too where none
/// is swallowed. It reads the topology and the vertices only, so it is asked of the part itself.
///
/// # Errors
/// Those of the topology walks.
pub fn swallows_one_set(b: &Brep, picked: &[EdgeId], size: f64) -> Result<bool> {
    let swallowed = swallowed_faces(b, picked, size)?;
    let Some(&first) = swallowed.first() else {
        return Ok(false);
    };
    let mut joined = BTreeSet::from([first]);
    let mut next = vec![first];
    while let Some(f) = next.pop() {
        for e in face_edges(b, f)? {
            for g in edge::faces(b, e, None)? {
                if swallowed.contains(&g) && joined.insert(g) {
                    next.push(g);
                }
            }
        }
    }
    Ok(joined.len() == swallowed.len())
}

/// Takes the slits out of the flat faces of `b`: the lines with one face on both sides that end within
/// it. The heal leaves one of a line that split a neighbour of a swallowed face: the neighbour runs
/// on past where the line stopped, at the edge that is gone, and its two pieces are one face.
///
/// # Errors
/// The kernel's, reading the edges and taking them out.
pub fn take_slits_out(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    let mut keep = Vec::new();
    let mut slits = false;
    for e in b.edge_list().to_vec() {
        if is_slit(b, e)? {
            slits = true;
        } else {
            keep.push(e);
        }
    }
    if !slits {
        return Ok(());
    }
    let mut ends = Vec::new();
    for &e in &keep {
        ends.extend(edge::start_vertex(b, e)?);
        ends.extend(edge::end_vertex(b, e)?);
    }
    remove_topological_edges_and_vertices(k, b, Some(&keep), Some(&ends))?;
    b.refresh_cached_topology();
    Ok(())
}

/// Whether `e` has one flat face on both sides and an end where no other edge is.
fn is_slit(b: &mut Brep, e: EdgeId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    let Some(&face) = faces.first() else {
        return Ok(false);
    };
    let flat = b
        .face(face)?
        .surface
        .as_ref()
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    if !flat || faces.iter().any(|&f| f != face) {
        return Ok(false);
    }
    for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?] {
        let Some(v) = v else {
            return Ok(false);
        };
        if vertex::edges(b, v, None)?.iter().all(|&x| x == e) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What the round of radius `size` of `e` takes off, from where the edge starts to where it ends;
/// `None` where that is no prism ([`bars`]).
fn own_round(k: &Kernel, b: &mut Brep, e: EdgeId, size: f64) -> Result<Option<RunOut>> {
    let Some([start, _, end]) = points_on(k, b, e)? else {
        return Ok(None);
    };
    let Some(mut p) = bars(k, b, &[e], RunOutKind::Round, &[size])?.and_then(|mut p| p.pop())
    else {
        return Ok(None);
    };
    let along = p.x.cross(p.y);
    let [a, z] = [start, end].map(|q| (q - p.origin).dot(along));
    [p.from, p.to] = [a.min(z), a.max(z)];
    Ok(Some(p))
}

/// How much larger than the round's [`larger_ball`] is, and how much nearer than its radius
/// [`ball_fits`] lets the part be measured to its centre.
const LARGER_BALL: f64 = 1.01;
const MEASURED: f64 = 1e-6;

/// The radius of a ball a little larger than a round's of radius `size`.
#[must_use]
pub fn larger_ball(size: f64) -> f64 {
    LARGER_BALL * size
}

/// The centre of the ball of `radius` that touches a face at `p` from within, `outward` the
/// face's unit normal there.
#[must_use]
pub fn ball_on(p: [f64; 3], outward: [f64; 3], radius: f64) -> [f64; 3] {
    let ([x, y, z], [u, v, w]) = (p, outward);
    [x - radius * u, y - radius * v, z - radius * w]
}

/// Whether a ball of `radius` lies in a part whose boundary is `distance` from its centre, to
/// what that is measured to.
#[must_use]
pub fn ball_fits(distance: f64, radius: f64) -> bool {
    distance >= radius * (1.0 - MEASURED)
}

/// Where `e` starts, its middle and where it ends; `None` without a curve or an end vertex.
fn points_on(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<[Point3; 3]>> {
    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    Ok(Some([vertex::point(b, s)?, middle, vertex::point(b, t)?]))
}

/// Whether at each end of `e` another of `picked`, on no swallowed face, bounds `face` too.
fn runs_on(
    b: &mut Brep,
    e: EdgeId,
    face: FaceId,
    picked: &[EdgeId],
    swallowed: &BTreeSet<FaceId>,
) -> Result<bool> {
    let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
    for v in ends {
        let Some(v) = v else {
            return Ok(false);
        };
        let mut on = false;
        for x in vertex::edges(b, v, None)? {
            if x == e || !picked.contains(&x) {
                continue;
            }
            let faces = edge::faces(b, x, None)?;
            on |= faces.contains(&face) && !faces.iter().any(|f| swallowed.contains(f));
        }
        if !on {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How long, in blend sizes, an edge of a swallowed face that is not picked may be ([`plan`]):
/// the strip's ends, the cut's foot.
pub const ACROSS: f64 = 4.0;

/// Whether face `f` is taken as swallowed by the blend of size `size` of `picked` ([`plan`]).
fn is_swallowed(b: &Brep, f: FaceId, picked: &[EdgeId], size: f64) -> Result<bool> {
    let all = face_edges(b, f)?;
    let on: Vec<EdgeId> = all.iter().copied().filter(|x| picked.contains(x)).collect();
    if on.len() < 2 {
        return Ok(false);
    }
    let mut ends = BTreeSet::new();
    for &e in &on {
        ends.extend(edge::start_vertex(b, e)?);
        ends.extend(edge::end_vertex(b, e)?);
    }
    for &e in all.iter().filter(|x| !on.contains(x)) {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        if !(ends.contains(&s) && ends.contains(&t)) {
            return Ok(false);
        }
        // the chord: a candidate's filter, the result's test settles it
        let across = (vertex::point(b, t)? - vertex::point(b, s)?).length();
        if across > ACROSS * size || across.is_nan() {
            return Ok(false);
        }
    }
    Ok(true)
}
