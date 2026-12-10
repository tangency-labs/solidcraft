//! A round that ends in the free-form corner patch of a round made after it (an upright round
//! whose foot a later round runs round, from a side across a bottom round and on over the
//! upright's end). The patch was made for the round's own surface: no extension of the
//! neighbours closes the gap, and fillet removal finds no corner for it. So the later round
//! comes off first, the patch with it, then the selection, and the later round goes back on the
//! edges it ran along that are still there: its corner is made anew against the sharp edge, as
//! if the selected round had never been there. Every step is an exact modelling operation (fillet
//! removal, the round), and the result is taken only where the body checks valid.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Loop};

use crate::Result;
use crate::body::Body;
use crate::history::{Change, EdgeOrigin, FaceOrigin, FaceProv, History, faces_of};
use crate::offset::{Surf, surf_of};

/// The later round whose corner patch is face `patch`: its faces (the patch and the faces it
/// runs on into, end to end), and its radius. The patch's ends are sections of the round, arcs
/// of its radius, where it meets the round's next face; the round runs on across every such
/// arc into faces of that radius (a cylinder, torus or sphere of it, or another free-form
/// face), and never into a selected face or a plane. `None` where the patch has no arc, or the
/// round runs on into no face.
fn later_round(body: &Body, rec: &Brep, del: &BTreeSet<usize>, patch: usize) -> Option<(BTreeSet<usize>, f64)> {
    let tol = crate::body::round_edge_tolerance_at(body.size());
    let carries = |g: usize| !del.contains(&g) && !matches!(surf_of(rec, g), Some(Surf::Plane { .. }));
    // The radius of edge `e` where it is an arc (a section of the round where it is the round's).
    let section = |e: usize| crate::surface_kind::edge_circle(body, e).map(|c| c.radius);
    // The patch's rails may be arcs too (along a support), but of larger radii: the round's
    // sections are the patch's smallest arcs, whatever lies across them.
    let radius = across(rec, patch).into_iter().filter_map(|(e, _)| section(e)).reduce(f64::min)?;
    let fits = |g: usize| match surf_of(rec, g) {
        Some(Surf::Cylinder { r, .. } | Surf::Sphere { r, .. } | Surf::Torus { r, .. }) => (r - radius).abs() <= tol,
        Some(Surf::Plane { .. } | Surf::Cone { .. }) => false,
        None => true,
    };
    let mut faces = BTreeSet::from([patch]);
    let mut queue = VecDeque::from([patch]);
    while let Some(f) = queue.pop_front() {
        for (e, g) in across(rec, f) {
            if faces.contains(&g) || !carries(g) || !fits(g) {
                continue;
            }
            if section(e).is_some_and(|r| (r - radius).abs() <= tol) {
                faces.insert(g);
                queue.push_back(g);
            }
        }
    }
    (faces.len() > 1).then_some((faces, radius))
}

/// A free-form face beside a selected face `by`, not selected, that is the corner patch of a
/// round made after `by`'s, as `(patch, by)`: a later round ([`later_round`]) of another radius
/// than `by`'s (a round of the same radius running on from `by` is the next round of its own
/// tangent chain, not a later one). `by` with no one radius (a free-form face itself) takes any
/// later round.
pub(super) fn corner_patch(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Option<(usize, usize)> {
    let tol = crate::body::round_edge_tolerance_at(body.size());
    let mut found = BTreeSet::new();
    for &by in del {
        found.extend(across(rec, by).into_iter().filter(|&(_, f)| !del.contains(&f) && surf_of(rec, f).is_none()).map(|(_, f)| (f, by)));
    }
    found.into_iter().find(|&(f, by)| {
        let Some((_, radius)) = later_round(body, rec, del, f) else { return false };
        match surf_of(rec, by) {
            Some(Surf::Cylinder { r, .. } | Surf::Sphere { r, .. } | Surf::Torus { r, .. }) => (r - radius).abs() > tol,
            _ => true,
        }
    })
}

/// The edges of face `f` with the face across each (a seam's own face is left out).
fn across(rec: &Brep, f: usize) -> Vec<(usize, usize)> {
    let Some(face) = rec.faces.get(f) else { return Vec::new() };
    let mut out = Vec::new();
    for l in &face.loops {
        let Loop::Edges { edges } = l else { continue };
        for oe in edges {
            let e = oe.edge as usize;
            let Some(edge) = rec.edges.get(e) else { continue };
            out.extend(faces_of(edge).into_iter().filter(|&g| g != f).map(|g| (e, g)));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Remove the selection `del` of `body`, rounds one of which ends in face `patch`, the corner
/// patch of a later round: the later round comes off, then the selection, and the later round
/// goes back on the edges it ran along that are still there, at its radius. Face and edge names
/// carry through all three steps; a face the later round makes anew carries the name of the face
/// it replaces, and a face it makes where there was none (a flat end where it now stops at the
/// sharp edge) is new. `None` where the later round cannot be found, a step does not go, or the
/// result does not check valid; a stop is passed on.
pub(super) fn heal_through_later_round(body: &Body, rec: &Brep, del: &BTreeSet<usize>, patch: usize) -> Result<Option<Body>> {
    // Its own steps are Delete Faces: one that meets another later round's patch is refused,
    // never healed this way again (two rounds each ending in the other's patch would not end).
    let Some(_inside) = Inside::enter() else { return Ok(None) };
    let Some((later, radius)) = later_round(body, rec, del, patch) else { return Ok(None) };
    // Where the later round goes back on: where each of its faces that ran along an edge that
    // stays (none of the selected faces under it) lies.
    let borders_selection = |f: usize| across(rec, f).iter().any(|(_, g)| del.contains(g));
    let Some(marks) =
        later.iter().filter(|&&f| !borders_selection(f)).map(|&f| mark(body, rec, &later, f).map(|p| (f, p))).collect::<Option<Vec<(usize, Vec3)>>>()
    else {
        return Ok(None);
    };
    if marks.is_empty() {
        return Ok(None);
    }
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());

    // 1. The later round off (as Delete Face takes off a chain of rounds).
    let whole: Vec<usize> = later.iter().copied().collect();
    let unrounded = match super::heal_selection(body, &whole) {
        Ok(b) => b,
        Err(e) if stopped() => return Err(e),
        // (a later round whose own corner the healer takes for another round's patch: its
        // neighbours extended)
        Err(_) => match super::heal_extending_curved(body, rec, &later) {
            Ok(Some(b)) => b,
            Err(e) if stopped() => return Err(e),
            _ => return Ok(None),
        },
    };
    let Some(h1) = unrounded.history().cloned() else { return Ok(None) };
    // 2. The selection off.
    let picked: Vec<usize> = h1
        .faces
        .iter()
        .enumerate()
        .filter(|(_, p)| p.origins.iter().any(|o| matches!(*o, FaceOrigin::Face { operand: 0, face } if del.contains(&face))))
        .map(|(f, _)| f)
        .collect();
    if picked.len() != del.len() {
        return Ok(None);
    }
    let sharp = match super::heal_selection(&unrounded, &picked) {
        Ok(b) => b,
        Err(e) if stopped() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Some(h2) = sharp.history().cloned() else { return Ok(None) };
    // 3. The later round back on, on the edges nearest where its faces were.
    // Each mark's edge: the crease of the sharp body nearest it, by its exact distance (a
    // smooth edge, a support's rail, may lie nearer but has nothing to round).
    let Ok(creases) = crate::blend::creases(&sharp) else { return Ok(None) };
    let mut edges = BTreeSet::new();
    for &(_, p) in &marks {
        let mut nearest: Option<(usize, f64)> = None;
        for (e, _) in creases.iter().enumerate().filter(|(_, crease)| **crease) {
            if let Ok(Some(d)) = crate::curvature_comb::edge_distance(&sharp, e, p)
                && nearest.is_none_or(|(_, best)| d < best)
            {
                nearest = Some((e, d));
            }
        }
        let Some((e, d)) = nearest else { return Ok(None) };
        // A round's middle lies within its radius of its sharp edge unless the faces meet at
        // less than 60°; well past that, the edge is not this round's.
        if d > 2.0 * radius {
            return Ok(None);
        }
        edges.insert(e);
    }
    let mut picks = Vec::new();
    for &e in &edges {
        let Some(c) = sharp.edge_curve(e) else { return Ok(None) };
        let [t0, t1] = c.interval();
        let Some(p) = c.point(0.5 * (t0 + t1)) else { return Ok(None) };
        picks.push(p);
    }
    let rounded = match crate::fillet(&sharp, &picks, radius) {
        Ok(b) => b,
        Err(e) if stopped() => return Err(e),
        Err(_) => return Ok(None),
    };
    if !matches!(crate::validation::failing_check(&rounded), Ok(None)) {
        return Ok(None);
    }
    let Some(h3) = rounded.history().cloned() else { return Ok(None) };

    // The names: each face of the result followed back through the three steps, a face of the
    // round put back to the face of the later round where it lies.
    let mut remade: BTreeMap<usize, usize> = BTreeMap::new();
    for &(f, p) in &marks {
        if let Some((_, g)) = rounded.nearest_face(p) {
            remade.entry(g).or_insert(f);
        }
    }
    let steps = [&h1, &h2, &h3];
    let faces: Vec<FaceProv> = (0..rounded.face_count())
        .map(|g| match traced_face(&steps, g) {
            Some((origins, kept)) => {
                let change = match origins.len() {
                    1 if kept => Change::Kept,
                    1 => Change::Modified,
                    _ => Change::Merged,
                };
                FaceProv { origins: origins.into_iter().map(|face| FaceOrigin::Face { operand: 0, face }).collect(), change }
            }
            None => match remade.get(&g) {
                Some(&face) => FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Modified },
                None => FaceProv { origins: Vec::new(), change: Change::Generated },
            },
        })
        .collect();
    let edges: Vec<Vec<EdgeOrigin>> =
        (0..rounded.edge_count()).map(|e| traced_edge(&steps, e).into_iter().map(|edge| EdgeOrigin::Edge { operand: 0, edge }).collect()).collect();
    let history = crate::record::of_faces(rounded.record(), 1, faces, &edges);
    Ok(rounded.with_history(history, &[body]).ok())
}

/// A point of face `f` of the later round `later`, to find again where the round lies: a point
/// inside the face, or where none can be found (a free-form face whose trims the untrimmed
/// sampling cannot place), the middle of one of its rails, the edges it runs along a face
/// that is not the round's. Either lies within the round's radius or so of the sharp edge
/// under it. `None` where neither is found.
fn mark(body: &Body, rec: &Brep, later: &BTreeSet<usize>, f: usize) -> Option<Vec3> {
    if let Ok(p) = crate::surface_untrim::face_point(body, f) {
        return Some(p);
    }
    across(rec, f).into_iter().filter(|(_, g)| !later.contains(g)).find_map(|(e, _)| {
        let c = body.edge_curve(e)?;
        let [t0, t1] = c.interval();
        c.point(0.5 * (t0 + t1))
    })
}

thread_local! {
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While held, [`heal_through_later_round`] is running on this thread.
struct Inside;

impl Inside {
    fn enter() -> Option<Inside> {
        (!INSIDE.with(|i| i.replace(true))).then_some(Inside)
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.with(|i| i.set(false));
    }
}

/// Face `face` of the last of `steps` (each over the one before it, the first over the body)
/// followed back to the body: the faces it came from there, and whether every step kept it.
/// `None` where a step made it from no face (a round's face, made in place of an edge).
fn traced_face(steps: &[&History], face: usize) -> Option<(BTreeSet<usize>, bool)> {
    let mut faces = BTreeSet::from([face]);
    let mut kept = true;
    for h in steps.iter().rev() {
        let mut before = BTreeSet::new();
        for f in faces {
            let p = h.faces.get(f)?;
            kept &= p.change == Change::Kept;
            for o in &p.origins {
                match *o {
                    FaceOrigin::Face { operand: 0, face } => before.insert(face),
                    _ => return None,
                };
            }
        }
        if before.is_empty() {
            return None;
        }
        faces = before;
    }
    Some((faces, kept))
}

/// Edge `edge` of the last of `steps` followed back to the body's edges it is (part of); empty
/// where a step made it new (it is then named by the faces it lies between).
fn traced_edge(steps: &[&History], edge: usize) -> BTreeSet<usize> {
    let mut edges = BTreeSet::from([edge]);
    for h in steps.iter().rev() {
        let mut before = BTreeSet::new();
        for e in edges {
            let Some(p) = h.edges.get(e) else { return BTreeSet::new() };
            for o in &p.origins {
                match *o {
                    EdgeOrigin::Edge { operand: 0, edge } => before.insert(edge),
                    _ => return BTreeSet::new(),
                };
            }
        }
        if before.is_empty() {
            return before;
        }
        edges = before;
    }
    edges
}
