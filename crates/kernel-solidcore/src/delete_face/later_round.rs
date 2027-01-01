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
/// face), and never into a selected face or a plane, nor across a crease ([`turns`]): the arcs a
/// bar swept along an arc has between its sides are no sections of a round (#38595). `None`
/// where the patch has no arc, or the round runs on into no face.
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
            if section(e).is_some_and(|r| (r - radius).abs() <= tol) && !turns(body, e, f, g) {
                faces.insert(g);
                queue.push_back(g);
            }
        }
    }
    (faces.len() > 1).then_some((faces, radius))
}

/// Whether faces `f` and `g` meet in a crease at the middle of their edge `e`: their outward
/// normals there are over 45° apart ([`solidcore_ops::measure::angle_between_deg`]). A round runs
/// on smoothly across its sections, also into a fitted corner patch, which is a small part of that
/// off at most. An edge whose normals cannot be read is not taken for a crease.
fn turns(body: &Body, e: usize, f: usize, g: usize) -> bool {
    let Some(form) = body.ops_body() else { return false };
    let (ops, order) = &*form;
    let normal = |face: usize| ops.face_normal_at_edge(order, e, face).ok().map(|n| n.value);
    match (normal(f), normal(g)) {
        (Some(a), Some(b)) => solidcore_ops::measure::angle_between_deg(a, b) > 45.0,
        _ => false,
    }
}

/// A free-form face beside a selected face `by`, not selected, that is the corner patch of a
/// round made after `by`'s, as `(patch, by)`: a later round ([`later_round`]) of another radius
/// than `by`'s (a round of the same radius running on from `by` is the next round of its own
/// tangent chain, not a later one). `by` with no one radius (a free-form face itself) takes any
/// later round.
pub(super) fn corner_patch(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Option<(usize, usize)> {
    corner_patches(body, rec, del).next().map(|(at, _, _)| at)
}

/// Every [`corner_patch`] of the selection, in face order, with the faces of its later round and
/// that round's radius.
fn corner_patches<'a>(body: &'a Body, rec: &'a Brep, del: &'a BTreeSet<usize>) -> impl Iterator<Item = ((usize, usize), BTreeSet<usize>, f64)> + 'a {
    let tol = crate::body::round_edge_tolerance_at(body.size());
    let mut found = BTreeSet::new();
    for &by in del {
        found.extend(across(rec, by).into_iter().filter(|&(_, f)| !del.contains(&f) && surf_of(rec, f).is_none()).map(|(_, f)| (f, by)));
    }
    found.into_iter().filter_map(move |(f, by)| {
        let (faces, radius) = later_round(body, rec, del, f)?;
        let later = match surf_of(rec, by) {
            Some(Surf::Cylinder { r, .. } | Surf::Sphere { r, .. } | Surf::Torus { r, .. }) => (r - radius).abs() > tol,
            _ => true,
        };
        later.then_some(((f, by), faces, radius))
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
/// result does not check valid, and [`Through::PartLeft`] where another later round that stayed on
/// lost a piece; a stop is passed on.
pub(super) fn heal_through_later_round(body: &Body, rec: &Brep, del: &BTreeSet<usize>, patch: usize) -> Result<Option<Through>> {
    // Its own steps are Delete Faces: one that meets another later round's patch is refused,
    // never healed this way again (two rounds each ending in the other's patch would not end).
    let Some(_inside) = Inside::enter() else { return Ok(None) };
    let Some((later, radius)) = later_round(body, rec, del, patch) else { return Ok(None) };
    // Every later round that ends in the selection comes off with it, of any radius: a round along a
    // pocket's floor is two, end to end only at the sharp corners, where two opposite corners are
    // rounded, and the pocket's upper edge can have its own. Left on, its corner has no neighbour to
    // close the gap, and the round would be cut off flat there (#40019).
    let tol = crate::body::round_edge_tolerance_at(body.size());
    let first = Later { faces: later, radius };
    let mut every = vec![first.clone()];
    for (_, faces, r) in corner_patches(body, rec, del) {
        match every.iter_mut().find(|l| (l.radius - r).abs() <= tol) {
            Some(l) => l.faces.extend(faces),
            None => every.push(Later { faces, radius: r }),
        }
    }
    let others = every.len() > 1 || every.first().is_some_and(|l| l.faces != first.faces);
    if others {
        // They go back in the order they were made in, where the timeline knows it.
        every.sort_by_key(|l| made_at(body, &l.faces));
        // One that ends in the selection in a face not told to be its corner stays on, and would be
        // cut off there: then not this way.
        let off = |f: usize| every.iter().any(|l| l.faces.contains(&f));
        let left_on = del
            .iter()
            .flat_map(|&by| across(rec, by))
            .any(|(_, f)| !del.contains(&f) && !off(f) && !matches!(surf_of(rec, f), Some(Surf::Plane { .. })));
        if !left_on
            && let Some(Through::Healed(healed)) = alone(|| heal_with_rounds_off(body, rec, del, &every))?
            && !ends_anew(&healed)
        {
            return Ok(Some(Through::Healed(healed)));
        }
    }
    // This way the others stay on. Where one is then closed off beside a picked corner instead of
    // running on into it, a piece of it is missing in a body that checks valid.
    let healed = heal_with_rounds_off(body, rec, del, &[first])?;
    Ok(match healed {
        Some(Through::Healed(b)) if others && ends_anew(&b) => Some(Through::PartLeft),
        healed => healed,
    })
}

/// Later rounds of one radius that end in the selection: their faces and the radius.
#[derive(Clone)]
struct Later {
    faces: BTreeSet<usize>,
    radius: f64,
}

/// Whether `healed` has a flat or free-form face that comes from none of the body's: the end of a round
/// that stops short of a corner it ran through, cut off flat or closed by a patch.
fn ends_anew(healed: &Body) -> bool {
    let new = |f: usize| healed.history().is_some_and(|h| h.faces.get(f).is_some_and(|p| p.origins.is_empty()));
    (0..healed.face_count()).any(|f| new(f) && matches!(surf_of(healed.record(), f), None | Some(Surf::Plane { .. })))
}

/// The timeline position of the last feature that made one of `faces` of `body`, where
/// [`with_earlier`] gave one.
fn made_at(body: &Body, faces: &BTreeSet<usize>) -> Option<usize> {
    EARLIER.with(|e| {
        let e = e.borrow();
        let e = e.as_ref().filter(|e| e.faces == body.face_count())?;
        faces.iter().filter_map(|&f| e.before.get(f)?.as_ref().map(|b| b.0)).max()
    })
}

/// [`heal_through_later_round`] for the later rounds `rounds`: all of them off at once, then put back
/// one radius after the other.
fn heal_with_rounds_off(body: &Body, rec: &Brep, del: &BTreeSet<usize>, rounds: &[Later]) -> Result<Option<Through>> {
    let later: &BTreeSet<usize> = &rounds.iter().flat_map(|l| l.faces.iter().copied()).collect();
    let largest = rounds.iter().map(|l| l.radius).fold(0.0, f64::max);
    // Where the later round goes back on: where each of its faces that ran along an edge that
    // stays (none of the selected faces under it) lies.
    let borders_selection = |f: usize| across(rec, f).iter().any(|(_, g)| del.contains(g));
    let clear: Vec<usize> = later.iter().copied().filter(|&f| !borders_selection(f)).collect();
    if clear.is_empty() {
        return Ok(None);
    }
    // (the faces of every round asked about at once: each ask saves the state of the whole body)
    let inside = crate::surface_untrim::face_points_of(body, &clear).unwrap_or_else(|_| vec![None; clear.len()]);
    let inside: BTreeMap<usize, Option<Vec3>> = clear.into_iter().zip(inside).collect();
    let mut back: Vec<(Vec<(usize, Vec3)>, f64)> = Vec::new();
    for l in rounds {
        let marks = l.faces.iter().filter_map(|&f| inside.get(&f).map(|&p| mark(body, rec, later, f, p).map(|p| (f, p))));
        match marks.collect::<Option<Vec<_>>>() {
            Some(marks) if !marks.is_empty() => back.push((marks, l.radius)),
            _ => return Ok(None),
        }
    }
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());

    // 1. The later round off (as Delete Face takes off a chain of rounds).
    let whole: Vec<usize> = later.iter().copied().collect();
    let undone = |e: crate::KernelError| -> Result<Option<(Body, Vec<History>)>> {
        if stopped() {
            return Err(e);
        }
        // (a later round whose own corner the healer takes for another round's patch: its
        // neighbours extended; one that thins out or runs from one face onto another, which
        // no extension closes: the round undone, by the body the timeline had before it)
        match super::heal_extending_curved(body, rec, later) {
            Ok(Some(b)) => return Ok(b.history().cloned().map(|h| (b, vec![h]))),
            Err(e) if stopped() => return Err(e),
            _ => {}
        }
        match earlier_for(body, later) {
            Some(earlier) => Ok(undo_near(body, later, 2.0 * largest, &earlier, true, &BTreeSet::new())?.map(|u| (u.body, u.steps))),
            None => Ok(None),
        }
    };
    // (removed as a ring only where the round cannot be undone either: the ring's removal builds
    // the faces along it anew, and the selection may not be found or heal on those)
    let healed = match super::heal_selection_without_ring(body, &whole) {
        Ok(b) => b.history().cloned().map(|h| (b, vec![h])),
        Err(e) => match undone(e)? {
            Some(found) => Some(found),
            None => super::ring_of_rounds_off(body, &whole)?.and_then(|b| b.history().cloned().map(|h| (b, vec![h]))),
        },
    };
    let Some((unrounded, mut steps)) = healed else { return Ok(None) };
    // 2. The selection off.
    let first: Vec<&History> = steps.iter().collect();
    let picked: Vec<usize> =
        (0..unrounded.face_count()).filter(|&g| traced_body_face(&first, g).is_some_and(|origins| origins.iter().any(|o| del.contains(o)))).collect();
    if picked.len() != del.len() {
        return Ok(None);
    }
    let mut part_left = false;
    let sharp = match super::heal_selection_without_ring(&unrounded, &picked) {
        Ok(b) => {
            let Some(h2) = b.history().cloned() else { return Ok(None) };
            steps.push(h2);
            b
        }
        Err(e) if stopped() => return Err(e),
        // (a face of a feature made after the selection beside it, a window cut flush with a
        // round's rail: that feature undone too, the selection off, the feature done again)
        Err(_) => match past_later_neighbour(body, del, &unrounded, &steps, &picked)? {
            Some((b, more, left)) => {
                steps.extend(more);
                part_left = left;
                b
            }
            None => {
                let Some(b) = super::ring_of_rounds_off(&unrounded, &picked)? else { return Ok(None) };
                let Some(h2) = b.history().cloned() else { return Ok(None) };
                steps.push(h2);
                b
            }
        },
    };
    // 3. The later rounds back on, one radius after the other.
    let joins_before = crate::blend::joins(body).or_else(|e| if stopped() { Err(e) } else { Ok(Vec::new()) })?;
    if joins_before.is_empty() {
        return Ok(None);
    }
    let mut rounded = sharp;
    for (marks, radius) in &back {
        let Some(edges) = edges_of_marks(rec, later, marks, *radius, &rounded, &steps, &joins_before)? else { return Ok(None) };
        let mut picks = Vec::new();
        for &e in &edges {
            let Some(p) = middle(&rounded, e, stopped)? else { return Ok(None) };
            picks.push(p);
        }
        rounded = match crate::fillet(&rounded, &picks, *radius) {
            Ok(b) => b,
            Err(e) if stopped() => return Err(e),
            Err(_) => return Ok(None),
        };
        if !passes(&rounded, stopped)? {
            return Ok(None);
        }
        let Some(h3) = rounded.history().cloned() else { return Ok(None) };
        steps.push(h3);
    }

    // The round put back is the later round done again only where, away from the deleted corner,
    // each of its faces is the later round's face it replaces: through the same point and on the
    // same surface. A later round with other options than this one rebuild (its own radii per
    // edge, a varying radius, a swept turn) differs there, and is refused rather than changed.
    // A face whose surface is free-form cannot be told the same exactly: refused too.
    let tol = crate::body::round_edge_tolerance_at(body.size());
    let mut remade: BTreeMap<usize, usize> = BTreeMap::new();
    for &(f, p) in back.iter().flat_map(|(marks, _)| marks) {
        let Some((d, g)) = rounded.nearest_face(p) else { return Ok(None) };
        // an analytic surface (a round's net of an exact class is one: a cylinder, a torus),
        // compared over the old face's box; else the same net or blend definition
        let region = crate::surfaces::face_sheet(body, f).and_then(|s| s.exact_bounds()).ok();
        let same = match (crate::surface_kind::face_surface(&rounded, g), crate::surface_kind::face_surface(body, f), region) {
            (Some(now), Some(was), Some(region)) => crate::surface_kind::same_surface(&now, &was, tol, &region),
            (None, None, _) => match (rounded.record().faces.get(g), rec.faces.get(f)) {
                (Some(now), Some(was)) => same_round(now, was, tol),
                _ => false,
            },
            _ => false,
        };
        if d > tol || !same {
            return Ok(None);
        }
        remade.entry(g).or_insert(f);
    }
    let steps: Vec<&History> = steps.iter().collect();
    // A face a later feature's piece put back (done again after the selection went): the face
    // of the body on its surface that no other face of the result comes from.
    let mut reached: BTreeSet<usize> = (0..rounded.face_count()).filter_map(|g| traced_face(&steps, g)).flat_map(|(o, _)| o).collect();
    reached.extend(remade.values().copied());
    for g in 0..rounded.face_count() {
        if traced_face(&steps, g).is_some() || remade.contains_key(&g) {
            continue;
        }
        let Some(here) = surf_of(rounded.record(), g) else { continue };
        let found = (0..rec.faces.len())
            .find(|f| !reached.contains(f) && !del.contains(f) && !later.contains(f) && surf_of(rec, *f).is_some_and(|s| s.same(&here, tol)));
        if let Some(f) = found {
            reached.insert(f);
            remade.insert(g, f);
        }
    }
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
    Ok(rounded.with_history(history, &[body]).ok().map(|b| if part_left { Through::PartLeft } else { Through::Healed(Box::new(b)) }))
}

/// What [`heal_through_later_round`] made of a selection.
pub(super) enum Through {
    /// The body without it.
    Healed(Box<Body>),
    /// A body that still holds part of it ([`holds_part_of`]) or lost a piece of a later round
    /// ([`ends_anew`]), which is no result.
    PartLeft,
}

/// Remove the selection `del` of `body` where it is several rounds apart from each other (no
/// corner in common) that do not come off in one step: one after the other, each healed and
/// checked on its own on the body the one before left, with the timeline's earlier bodies for the
/// faces that body still has ([`with_earlier`]). `None` where there is only one, where one does
/// not heal, or where a step makes a face that comes from none of the body's (the flat end of a
/// later round that could not run on round the sharp corner) or parts the body's skin; a stop is
/// passed on.
pub(super) fn heal_round_by_round(body: &Body, rec: &Brep, del: &BTreeSet<usize>) -> Result<Option<Body>> {
    // Also inside [`heal_through_later_round`], where another later round still holds one of the
    // rounds once the first is off. It ends: each step has fewer rounds to take off.
    let rounds = apart(rec, del);
    if rounds.len() < 2 {
        return Ok(None);
    }
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
    let earlier = EARLIER.with(|e| e.borrow().as_ref().filter(|e| e.faces == body.face_count()).map(|e| e.before.clone()));
    let counts = crate::record::counts(&[body]);
    let mut current = crate::boolean_record::operand(body, 0, &counts);
    for round in &rounds {
        let Some(so_far) = current.history() else { return Ok(None) };
        let origins: Vec<Option<BTreeSet<usize>>> = (0..current.face_count()).map(|g| traced_body_face(&[so_far], g)).collect();
        let picked: Vec<usize> = origins.iter().enumerate().filter(|(_, o)| o.as_ref().is_some_and(|o| o.is_subset(round))).map(|(g, _)| g).collect();
        if picked.len() != round.len() {
            return Ok(None);
        }
        // (a face merged from several has no one feature)
        let before = |o: &Option<BTreeSet<usize>>| {
            let o = o.as_ref().filter(|o| o.len() == 1)?;
            earlier.as_ref()?.get(*o.first()?).cloned().flatten()
        };
        let healed = match with_earlier(origins.iter().map(before).collect(), || super::heal_selection(&current, &picked)) {
            Ok(b) => b.inherit_split_lines(&[&current]),
            Err(e) if stopped() => return Err(e),
            Err(_) => return Ok(None),
        };
        let healed = crate::record::after(healed, &current, &counts);
        let Some(history) = healed.history() else { return Ok(None) };
        if (0..healed.face_count()).any(|g| traced_face(&[history], g).is_none()) {
            return Ok(None);
        }
        // (a cut that opened only in the round: its faces run on to meet each other alone, a
        // closed skin through the walls instead of a cut into them, which checks valid, #38572)
        if pieces(&healed) > pieces(&current) {
            return Ok(None);
        }
        current = healed;
    }
    Ok(passes(&current, stopped)?.then_some(current))
}

/// How many pieces the skin of `body` is in: groups of faces that edges join.
fn pieces(body: &Body) -> usize {
    crate::surface_extend::connected_faces(body.record()).len()
}

/// The faces of `del` in groups with no corner in common, the group with the lowest face first.
fn apart(rec: &Brep, del: &BTreeSet<usize>) -> Vec<BTreeSet<usize>> {
    let mut groups: Vec<(BTreeSet<usize>, BTreeSet<u32>)> = Vec::new();
    for &f in del {
        let corners: BTreeSet<u32> =
            crate::offset::face_edges(rec, f).into_iter().filter_map(|e| rec.edges.get(e as usize)).flat_map(|e| e.vertices).collect();
        let (touching, mut rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(|(_, at)| !at.is_disjoint(&corners));
        let mut group = (BTreeSet::from([f]), corners);
        for (faces, at) in touching {
            group.0.extend(faces);
            group.1.extend(at);
        }
        rest.push(group);
        groups = rest;
    }
    groups.sort_unstable();
    groups.into_iter().map(|(faces, _)| faces).collect()
}

/// The edges of `sharp`, the body of `rec` after `steps`, that a later round of radius `radius` goes back on: for
/// each of `marks` (a face of it in `rec`, and a point there) the crease nearest it, by its exact
/// distance (a smooth edge, a support's rail, may lie nearer but has nothing to round), between two
/// faces its face ran along (a face it ended on, a cap across it, may lie nearer still); where no
/// crease is between two of them, the nearest crease. An edge the exact tangency test leaves undecided
/// is taken only between two of the round's rails' faces, never as the nearest crease alone: it may be
/// smooth, with nothing to round. `later` are the faces of every later round that came off, and
/// `joins_before` the joins of the edges in `rec`. `None` where a mark has no such edge near it.
fn edges_of_marks(
    rec: &Brep,
    later: &BTreeSet<usize>,
    marks: &[(usize, Vec3)],
    radius: f64,
    sharp: &Body,
    steps: &[History],
    joins_before: &[Option<bool>],
) -> Result<Option<BTreeSet<usize>>> {
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
    let joins = crate::blend::joins(sharp).or_else(|e| if stopped() { Err(e) } else { Ok(Vec::new()) })?;
    if joins.is_empty() {
        return Ok(None);
    }
    let so_far: Vec<&History> = steps.iter().collect();
    let sharp_rec = sharp.record();
    let mut edges = BTreeSet::new();
    for &(f, p) in marks {
        // the faces the round ran along: across the edges it meets tangentially (its rails)
        let rails: BTreeSet<usize> = across(rec, f)
            .into_iter()
            .filter(|&(e, g)| !later.contains(&g) && joins_before.get(e).copied().flatten() == Some(true))
            .map(|(_, g)| g)
            .collect();
        let between_rails = |e: usize| -> bool {
            let Some(edge) = sharp_rec.edges.get(e) else { return false };
            let sides = faces_of(edge);
            let traced: Vec<BTreeSet<usize>> = sides.iter().filter_map(|&g| traced_face(&so_far, g).map(|(o, _)| o)).collect();
            sides.len() == 2 && traced.len() == 2 && traced.iter().all(|o| o.iter().any(|g| rails.contains(g))) && traced[0] != traced[1]
        };
        let nearest = |only_rails: bool| -> Option<(usize, f64)> {
            let mut nearest: Option<(usize, f64)> = None;
            for (e, join) in joins.iter().enumerate() {
                let crease = match join {
                    Some(true) => continue,
                    Some(false) => true,
                    None => false,
                };
                if (only_rails && !between_rails(e)) || (!only_rails && !crease) {
                    continue;
                }
                if let Ok(Some(d)) = crate::curvature_comb::edge_distance(sharp, e, p)
                    && nearest.is_none_or(|(_, best)| d < best)
                {
                    nearest = Some((e, d));
                }
            }
            nearest
        };
        let Some((e, d)) = nearest(true).filter(|&(_, d)| d <= 2.0 * radius).or_else(|| nearest(false)) else { return Ok(None) };
        // A round's middle lies within its radius of its sharp edge unless the faces meet at
        // less than 60°; well past that, the edge is not this round's.
        if d > 2.0 * radius {
            return Ok(None);
        }
        edges.insert(e);
    }
    Ok(Some(edges))
}

/// The selection `del` of `body` off `current` (`body` after `steps`, the selection there
/// `picked`) where it does not heal on its own because a feature made after it changed the body
/// beside it: for each such feature (a face beside the selection whose body before its feature,
/// from the timeline, is not the selection's), its change there undone ([`undo_near`]), the
/// selection off, and the change done again, the same pieces cut away or put back. The first
/// that goes: the body, each step's history over the one before it, and whether the body still
/// holds part of the selection ([`holds_part_of`]); `None` where none does.
fn past_later_neighbour(
    body: &Body,
    del: &BTreeSet<usize>,
    current: &Body,
    steps: &[History],
    picked: &[usize],
) -> Result<Option<(Body, Vec<History>, bool)>> {
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
    let refs: Vec<&History> = steps.iter().collect();
    let crec = current.record();
    let origin = |g: usize| traced_body_face(&refs, g).filter(|o| o.len() == 1).and_then(|o| o.into_iter().next());
    let before =
        |f: usize| EARLIER.with(|e| e.borrow().as_ref().filter(|e| e.faces == body.face_count()).and_then(|e| e.before.get(f).cloned().flatten()));
    // The selection's own feature's place in the timeline: only a feature after it is undone (an
    // older pocket's wall beside the round is the body the round was made on, not in its way).
    // Not known: nothing is undone.
    let Some(own) = del.iter().filter_map(|&d| before(d).map(|(at, _)| at)).max() else { return Ok(None) };
    let mut tried: BTreeSet<usize> = BTreeSet::new();
    let tol = crate::body::round_edge_tolerance_at(body.size());
    for &p in picked {
        for (_, h) in across(crec, p) {
            let Some((at, earlier)) = origin(h).and_then(before) else { continue };
            if at <= own || !tried.insert(at) {
                continue;
            }
            let made: BTreeSet<usize> =
                (0..current.face_count()).filter(|&g| !picked.contains(&g) && origin(g).and_then(before).is_some_and(|(by, _)| by == at)).collect();
            // (a piece of the change the selection bounds, a window cut into the volume a round
            // took away, would come back short of the cut's tool once the corner is sharp)
            let selection: BTreeSet<usize> = picked.iter().copied().collect();
            let Some(u) = undo_near(current, &made, 10.0 * tol, &earlier, false, &selection)? else { continue };
            let urefs: Vec<&History> = u.steps.iter().collect();
            let again: Vec<usize> =
                (0..u.body.face_count()).filter(|&g| traced_body_face(&urefs, g).is_some_and(|o| o.iter().any(|f| picked.contains(f)))).collect();
            if again.len() != picked.len() {
                continue;
            }
            let sharp = match super::heal_selection(&u.body, &again) {
                Ok(b) => b,
                Err(e) if stopped() => return Err(e),
                Err(_) => continue,
            };
            let mut more = u.steps;
            let Some(h) = sharp.history().cloned() else { continue };
            more.push(h);
            let mut done = Some(sharp);
            for (piece, op) in &u.redo {
                let Some(b) = done.take() else { break };
                done = match crate::boolean(&b, piece, *op) {
                    Ok(Some(next)) => next.history().cloned().map(|h| {
                        more.push(h);
                        next
                    }),
                    Err(e) if stopped() => return Err(e),
                    _ => None,
                };
            }
            let Some(mut done) = done else { continue };
            if let Ok(joined) = crate::heal::heal(&done, done.split_keep())
                && let Some(h) = joined.history().cloned()
            {
                more.push(h);
                done = joined;
            }
            if passes(&done, stopped)? {
                let part_left = holds_part_of(crec, picked, &done, &more.iter().collect::<Vec<_>>(), tol);
                return Ok(Some((done, more, part_left)));
            }
        }
    }
    Ok(None)
}

/// Whether `done`, made from the body `rec` by `steps` without its faces `picked`, still has a
/// face on the surface of one of them, facing either way, that is no other face of that body: a
/// later round's material, fitted to a concave round and put back where the round is gone, stands
/// free of the sharp corner as a thin ridge with the round's shape on its back (#38572). A side
/// of a surface that a face of that body not picked already has out does not count: a lug made
/// to fit round a convex round keeps its hollow when it is put back.
fn holds_part_of(rec: &Brep, picked: &[usize], done: &Body, steps: &[&History], tol: f64) -> bool {
    let staying: Vec<Surf> = (0..rec.faces.len()).filter(|f| !picked.contains(f)).filter_map(|f| surf_of(rec, f)).collect();
    let mut gone: Vec<Surf> = picked.iter().filter_map(|&f| surf_of(rec, f)).flat_map(|s| [s, facing_back(s)]).collect();
    gone.retain(|p| !staying.iter().any(|s| s.same(p, tol)));
    let after = done.record();
    (0..after.faces.len()).any(|g| {
        surf_of(after, g).is_some_and(|s| gone.iter().any(|p| p.same(&s, tol)))
            && traced_body_face(steps, g).is_none_or(|o| o.iter().any(|f| picked.contains(f)))
    })
}

/// `s` with its outward side turned over.
fn facing_back(s: Surf) -> Surf {
    match s {
        Surf::Plane { n, d } => Surf::Plane { n: -n, d: -d },
        Surf::Cylinder { o, a, r, convex } => Surf::Cylinder { o, a, r, convex: !convex },
        Surf::Sphere { c, r, convex } => Surf::Sphere { c, r, convex: !convex },
        Surf::Cone { v, a, half, convex } => Surf::Cone { v, a, half, convex: !convex },
        Surf::Torus { o, a, big, h, r, convex } => Surf::Torus { o, a, big, h, r, convex: !convex },
    }
}

/// A later feature's change near faces of it undone ([`undo_near`]): the body, each step's
/// history over the one before it (the first over the body it was undone on), and how to do it
/// again: each piece put back or cut away, with the boolean that does it again.
struct Undone {
    body: Body,
    steps: Vec<History>,
    redo: Vec<(Body, crate::BoolOp)>,
}

/// The change a later feature made to `body` near its faces `made` undone by `earlier`, the body
/// as it was before that feature (from the timeline): near those faces (within `margin` of
/// their box), what the feature added (the material `body` has there and `earlier` has not) is
/// cut away and what it removed (the material `earlier` has there and `body` has not) is put
/// back, only the pieces its faces bound (a feature after it may have changed the body nearby
/// too, and that change stays), each an exact boolean; then the edges the booleans split along
/// one curve are joined again. `None` where a step fails, nothing changes, or the result is not
/// `body` without the change: not valid, or a face of it that is no one face of `body` or is
/// one of `made`; with `all_kept`, also where a face of `body` other than `made` is lost (a
/// round's faces go and nothing else; a cut's own rounds go with it). Also `None` where a piece
/// lies on a face of `apart` (faces of `body` about to go): the change there was bounded by that
/// face, not by the feature alone, and the piece done again would not be the feature's whole
/// change once the face is gone (a window cut into the volume a deleted round took away).
fn undo_near(body: &Body, made: &BTreeSet<usize>, margin: f64, earlier: &Body, all_kept: bool, apart: &BTreeSet<usize>) -> Result<Option<Undone>> {
    let stopped = || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
    let boolean = |a: &Body, b: &Body, op: crate::BoolOp| -> Result<Option<Option<Body>>> {
        match crate::boolean(a, b, op) {
            Ok(r) => Ok(Some(r)),
            Err(e) if stopped() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let rec = body.record();
    let mut lo = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = -lo;
    for &f in made {
        let Ok(sheet) = crate::surfaces::face_sheet(body, f) else { return Ok(None) };
        let Ok(b) = sheet.exact_bounds() else { return Ok(None) };
        lo = Vec3::new(lo.x.min(b.min.x), lo.y.min(b.min.y), lo.z.min(b.min.z));
        hi = Vec3::new(hi.x.max(b.max.x), hi.y.max(b.max.y), hi.z.max(b.max.z));
    }
    let grow = Vec3::new(margin, margin, margin);
    let tol = crate::body::round_edge_tolerance_at(body.size());
    // Points of the feature's faces (the middles of their edges): a piece they bound has them
    // on its boundary.
    let mut touch = Vec::new();
    for &f in made {
        for (e, _) in across(rec, f) {
            touch.extend(middle(body, e, stopped)?);
        }
    }
    let Ok(near) = crate::box_solid(lo - grow, hi + grow) else { return Ok(None) };
    let mut undone = body.clone();
    let mut steps = Vec::new();
    let mut redo = Vec::new();
    // what the feature added, then what it removed
    // The surfaces of the faces of `apart`: a piece with a face on one was bounded by it (in
    // `body`, or in `earlier`, where a convex round's face bounds what a later cut took off its
    // corner). A free-form face of `apart` cannot be told exactly: nothing is done again then.
    let mut apart_surfaces = Vec::new();
    for &a in apart {
        let Some(s) = surf_of(rec, a) else { return Ok(None) };
        apart_surfaces.push(s);
    }
    for (from, less, op, again) in
        [(body, earlier, crate::BoolOp::Cut, crate::BoolOp::Union), (earlier, body, crate::BoolOp::Union, crate::BoolOp::Cut)]
    {
        let Some(diff) = boolean(from, less, crate::BoolOp::Cut)? else { return Ok(None) };
        let Some(diff) = diff else { continue };
        let Some(part) = boolean(&diff, &near, crate::BoolOp::Intersect)? else { return Ok(None) };
        let Some(part) = part else { continue };
        let Ok(pieces) = part.lumps() else { return Ok(None) };
        for piece in pieces {
            if !touch.iter().any(|&p| piece.nearest_face(p).is_some_and(|(d, _)| d <= tol)) {
                continue;
            }
            // every face of the piece as it is done again, so none is missed by where it lies
            let prec = piece.record();
            if (0..prec.faces.len()).any(|g| surf_of(prec, g).is_some_and(|s| apart_surfaces.iter().any(|a| a.same(&s, tol)))) {
                return Ok(None);
            }
            let Some(Some(next)) = boolean(&undone, &piece, op)? else { return Ok(None) };
            let Some(h) = next.history().cloned() else { return Ok(None) };
            steps.push(h);
            undone = next;
            redo.push((piece, again));
        }
    }
    if let Ok(joined) = crate::heal::heal(&undone, undone.split_keep())
        && let Some(h) = joined.history().cloned()
    {
        steps.push(h);
        undone = joined;
    }
    if redo.is_empty() || !passes(&undone, stopped)? {
        return Ok(None);
    }
    let refs: Vec<&History> = steps.iter().collect();
    let mut kept = BTreeSet::new();
    for g in 0..undone.face_count() {
        let Some(origins) = traced_body_face(&refs, g) else { return Ok(None) };
        if origins.len() != 1 || origins.iter().any(|o| made.contains(o)) {
            return Ok(None);
        }
        kept.extend(origins);
    }
    if all_kept && kept.len() + made.len() != rec.faces.len() {
        return Ok(None);
    }
    Ok(Some(Undone { body: undone, steps, redo }))
}

thread_local! {
    /// The bodies the timeline gave for the body Delete Face runs on ([`with_earlier`]).
    static EARLIER: std::cell::RefCell<Option<Earlier>> = const { std::cell::RefCell::new(None) };
}

/// For a body of `faces` faces, per face the timeline position of the feature that made it and
/// the body before that feature, where the timeline knows them.
struct Earlier {
    faces: usize,
    before: Vec<Option<(usize, Body)>>,
}

/// Run `run` with `before` known: for the body Delete Face runs on (of `before.len()` faces), per
/// face the timeline position of the feature that made the face and the body as it was before
/// that feature (`None`: not known). A round that ends in a later round's corner patch is then
/// taken off with the later round undone exactly ([`undo_near`]) where its neighbours'
/// extensions do not close.
pub(crate) fn with_earlier<R>(before: Vec<Option<(usize, Body)>>, run: impl FnOnce() -> R) -> R {
    struct Reset(Option<Earlier>);
    impl Drop for Reset {
        fn drop(&mut self) {
            let old = self.0.take();
            EARLIER.with(|e| *e.borrow_mut() = old);
        }
    }
    let old = EARLIER.with(|e| e.borrow_mut().replace(Earlier { faces: before.len(), before }));
    let _reset = Reset(old);
    run()
}

/// The body before the feature that made every face of `later`, one body for them all, where
/// [`with_earlier`] gave one for `body`.
fn earlier_for(body: &Body, later: &BTreeSet<usize>) -> Option<Body> {
    EARLIER.with(|e| {
        let e = e.borrow();
        let e = e.as_ref().filter(|e| e.faces == body.face_count())?;
        let mut found: Option<&(usize, Body)> = None;
        for &f in later {
            let b = e.before.get(f)?.as_ref()?;
            match found {
                Some(prev) if prev.0 != b.0 => return None,
                _ => found = Some(b),
            }
        }
        found.map(|(_, b)| b.clone())
    })
}

/// A point of face `f` of the later round `later`, to find again where the round lies: the point
/// `inside` the face, or where none can be found (a free-form face whose trims the untrimmed
/// sampling cannot place), the middle of one of its rails, the edges it runs along a face
/// that is not the round's. Either lies within the round's radius or so of the sharp edge
/// under it. `None` where neither is found.
pub(super) fn mark(body: &Body, rec: &Brep, later: &BTreeSet<usize>, f: usize, inside: Option<Vec3>) -> Option<Vec3> {
    if inside.is_some() {
        return inside;
    }
    across(rec, f).into_iter().filter(|(_, g)| !later.contains(g)).find_map(|(e, _)| crate::curvature_comb::edge_middle(body, e).ok().flatten())
}

/// Whether the free-form faces `a` and `b` lie on one surface: the same net within `tol`
/// ([`crate::surface_kind::same_face_record_surface`]), or rolling-ball blends of one
/// definition. Such a blend's surface is fixed by its supports, the ball's sides of them, its
/// radius (or radius law), its section and thumbweight; its leader and seeds only parameterize
/// it, and differ where the round runs farther (to a sharp edge it now meets). Compared exactly.
fn same_round(a: &solidcore_record::brep::Face, b: &solidcore_record::brep::Face, tol: f64) -> bool {
    use solidcore_record::brep::Surface;
    use solidcore_record::brep::blend::{BlendDefinition, ExactNetKindRecord};
    // a circle's round is labelled a torus, and by 0.69.0 and before a revolution
    let revolved = |k: ExactNetKindRecord| matches!(k, ExactNetKindRecord::Torus | ExactNetKindRecord::Revolution);
    if crate::surface_kind::same_face_record_surface(a, b, tol) {
        return true;
    }
    match (&a.surface, &b.surface) {
        (Surface::Blend { definition: da }, Surface::Blend { definition: db }) => match (da.as_ref(), db.as_ref()) {
            (BlendDefinition::Procedural(x), BlendDefinition::Procedural(y)) => {
                x.supports == y.supports && x.sides == y.sides && x.radius == y.radius && x.order == y.order && x.thumbweight == y.thumbweight
            }
            (BlendDefinition::ExactRound(x), BlendDefinition::ExactRound(y)) => {
                x.class == y.class
                    && x.supports == y.supports
                    && x.radius == y.radius
                    && x.order == y.order
                    && x.inputs == y.inputs
                    && x.chamfer == y.chamfer
                    && (x.net_kind == y.net_kind || (revolved(x.net_kind) && revolved(y.net_kind)))
            }
            _ => false,
        },
        _ => false,
    }
}

/// The middle of edge `e` of `body` ([`crate::curvature_comb::edge_middle`]); `None` where it is
/// not found, a stop passed on.
fn middle(body: &Body, e: usize, stopped: impl Fn() -> bool) -> Result<Option<Vec3>> {
    match crate::curvature_comb::edge_middle(body, e) {
        Ok(p) => Ok(p),
        Err(err) if stopped() => Err(err),
        Err(_) => Ok(None),
    }
}

/// Whether `body` checks valid ([`crate::validation::failing_check`]); a check that does not
/// finish is a refusal, a stop passed on.
fn passes(body: &Body, stopped: impl Fn() -> bool) -> Result<bool> {
    match crate::validation::failing_check(body) {
        Ok(checked) => Ok(matches!(checked, crate::validation::Checked::Passed)),
        Err(err) if stopped() => Err(err),
        Err(_) => Ok(false),
    }
}

thread_local! {
    /// Whether [`heal_through_later_round`] is running on this thread ([`Inside`]).
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether none may run inside what runs now ([`alone`]).
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While held, [`heal_through_later_round`] is running on this thread. One that meets another inside
/// itself is turned away, and that ends the hold, so the next one after it is let in. That was a
/// slip, but two opposite corner rounds of a pocket or a boss come off only because of it, where a
/// later round ends in both of them (#38572): turned away every time, some of these are refused and
/// some come out wrong. So it is not to be made strict without another way for those corners.
struct Inside;

impl Inside {
    fn enter() -> Option<Inside> {
        if ALONE.with(std::cell::Cell::get) {
            return None;
        }
        if INSIDE.with(|i| i.replace(true)) {
            INSIDE.with(|i| i.set(false));
            return None;
        }
        Some(Inside)
    }
}

/// Runs `f` with no [`heal_through_later_round`] inside it: with every later round off at once none is
/// left to go through, and one that is found all the same would be cut off flat (#40019).
fn alone<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ALONE.with(|a| a.set(self.0));
        }
    }
    let _restore = Restore(ALONE.with(|a| a.replace(true)));
    f()
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.with(|i| i.set(false));
    }
}

/// Face `face` of the last of `steps`, the later round undone ([`undo_near`]), followed back to the
/// faces of `body` it lies on: a face the cut's tool shares (on the same surface) is the body's
/// face. `None` where a step made it from the tool alone.
fn traced_body_face(steps: &[&History], face: usize) -> Option<BTreeSet<usize>> {
    let mut faces = BTreeSet::from([face]);
    for h in steps.iter().rev() {
        let mut before = BTreeSet::new();
        for f in faces {
            let p = h.faces.get(f)?;
            let mine: Vec<usize> = p
                .origins
                .iter()
                .filter_map(|o| match *o {
                    FaceOrigin::Face { operand: 0, face } => Some(face),
                    _ => None,
                })
                .collect();
            if mine.is_empty() {
                return None;
            }
            before.extend(mine);
        }
        faces = before;
    }
    Some(faces)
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
                    // (a step's tool's face on the same surface: the body's face is the face)
                    FaceOrigin::Face { .. } => false,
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
