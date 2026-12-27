//! Cuts and joins that do not touch each other, made in one operation: the body, its order and
//! its history are those of making them one after the other, for the cost of one ([`steps_together`]).
//!
//! A boolean reads and writes its whole body, so a part built by a thousand cuts pays for the
//! whole part a thousand times (#17793).

use solidcore_record::brep::{Brep, Loop, Region, Shell};
use solidcraft_geom::Aabb3;

use crate::history::{EdgeOrigin, FaceOrigin, History, history_failed};
use crate::{Body, BoolOp, Result};

/// What `base` is after `steps`, each a tool and whether it is cut from the body or joined to it,
/// made in one cut and one join. The result is the one the steps give in turn: the same record,
/// faces and edges in the same order, and the exact history over `[base, tools…]` that composing
/// the steps' own histories gives.
///
/// `None` where that is not shown; the caller then makes the steps in turn. It is shown where
/// - no two tools meet: their exact boxes, grown by the tolerances as [`crate::apart`] grows
///   them, are apart;
/// - each tool leaves faces of its own on the body and none of `base`'s edges is cut, moved or
///   lost, so each tool met `base` inside its faces only;
/// - `base` and the result are each one shell: a step that parts the body, or leaves a cavity in
///   it, is made and worded on its own.
///
/// # Errors
/// A cancellation. Any other failure of the operation gives `None`: the steps made in turn say
/// which of them fails.
pub fn steps_together(base: &Body, steps: &[(&Body, BoolOp)]) -> Result<Option<Body>> {
    let plain = |b: &Body| !b.is_mesh() && b.split_lines().is_none() && !b.is_surface();
    if steps.len() < 2
        || !plain(base)
        || base.shell_count() != 1
        || steps.iter().any(|(tool, op)| !plain(tool) || !matches!(op, BoolOp::Cut | BoolOp::Union))
    {
        return Ok(None);
    }
    let Some(groups) = groups_apart(steps)? else { return Ok(None) };
    match made(base, steps, &groups) {
        Ok(body) => Ok(body),
        Err(e) if crate::watch::cancelled() => Err(e),
        Err(e) => {
            log::debug!("steps not made together: {e}");
            Ok(None)
        }
    }
}

/// The steps by number in groups that are each made in one operation: cuts apart from joins, and
/// tools near each other in different groups, or `None` where two tools meet.
///
/// A union shows its bodies apart by boxes that stand off a round body by up to 41% of its
/// radius, and works out intersections where those meet; so tools nearer than half their size
/// go in different groups. That only chooses how the result is made.
fn groups_apart(steps: &[(&Body, BoolOp)]) -> Result<Option<Vec<Vec<usize>>>> {
    struct Placed {
        step: usize,
        exact: Aabb3,
        loose: Aabb3,
        group: usize,
    }
    let mut boxes = Vec::new();
    for (step, (tool, _)) in steps.iter().enumerate() {
        let b = tool.exact_bounds()?;
        let size = b.size();
        boxes.push(Placed { step, exact: b.inflated(2.0 * tool.tolerance()), loose: b.inflated(0.25 * size.x.max(size.y).max(size.z)), group: 0 });
    }
    boxes.sort_by(|a, b| a.loose.min.x.total_cmp(&b.loose.min.x).then(a.step.cmp(&b.step)));
    let mut open: Vec<Placed> = Vec::new();
    let mut done: Vec<(usize, usize)> = Vec::new();
    for mut tool in boxes {
        let (still, past): (Vec<Placed>, Vec<Placed>) = open.into_iter().partition(|o| o.loose.max.x >= tool.loose.min.x);
        done.extend(past.into_iter().map(|p| (p.group, p.step)));
        open = still;
        let mut taken = std::collections::BTreeSet::new();
        for o in &open {
            if o.exact.meets(&tool.exact) {
                return Ok(None);
            }
            if o.loose.meets(&tool.loose) {
                taken.insert(o.group);
            }
        }
        tool.group = (0..=taken.len()).find(|g| !taken.contains(g)).unwrap_or(taken.len());
        open.push(tool);
    }
    done.extend(open.into_iter().map(|p| (p.group, p.step)));
    let mut groups: std::collections::BTreeMap<(bool, usize), Vec<usize>> = std::collections::BTreeMap::new();
    for (group, step) in done {
        if let Some((_, op)) = steps.get(step) {
            groups.entry((*op == BoolOp::Union, group)).or_default().push(step);
        }
    }
    Ok(Some(
        groups
            .into_values()
            .map(|mut g| {
                g.sort_unstable();
                g
            })
            .collect(),
    ))
}

/// [`steps_together`]'s body, each of `groups` united and then cut from or joined to the body.
fn made(base: &Body, steps: &[(&Body, BoolOp)], groups: &[Vec<usize>]) -> Result<Option<Body>> {
    let mut body = base.clone();
    let mut history: Option<History> = None;
    // operand 0 is `base`; then the tools in the order the groups take them
    let mut operands = vec![Some(0)];
    for group in groups {
        let of_group: Vec<&(&Body, BoolOp)> = group.iter().filter_map(|&i| steps.get(i)).collect();
        let Some((first, op)) = of_group.first() else { continue };
        let united;
        let tool: &Body = if of_group.len() == 1 {
            first
        } else {
            united = crate::union_all(&of_group.iter().map(|(tool, _)| *tool).collect::<Vec<_>>())?;
            &united
        };
        let Some(next) = crate::boolean(&body, tool, *op)? else { return Ok(None) };
        let Some(mut step) = next.history().cloned() else { return Ok(None) };
        if of_group.len() > 1 {
            let Some(parts) = tool.history() else { return Ok(None) };
            step.substitute(1, parts).map_err(history_failed)?;
        }
        if let Some(before) = &history {
            step.substitute(0, before).map_err(history_failed)?;
        }
        history = Some(step);
        operands.extend(group.iter().map(|&i| Some(i + 1)));
        body = next;
    }
    let Some(history) = history else { return Ok(None) };
    let history = history.renumbered(&operands, steps.len() + 1).map_err(history_failed)?;
    if body.shell_count() != 1 || !meets_faces_only(base.record(), body.record(), &history) {
        return Ok(None);
    }
    let Some(Ordered { record, history, faces }) = in_step_order(body.record(), &history) else { return Ok(None) };
    // what each face stands for goes with it
    let sources = body.face_sources().map(|s| faces.iter().map(|&f| s.get(f).cloned().flatten()).collect::<Vec<_>>());
    let counts: Vec<(usize, usize)> =
        std::iter::once(base).chain(steps.iter().map(|(tool, _)| *tool)).map(|b| (b.face_count(), b.edge_count())).collect();
    let mut whole = Body::from_record(record)?.with_history_counts(history, &counts)?;
    if let Some(sources) = sources {
        whole = whole.with_face_sources(Some(std::sync::Arc::new(sources)));
    }
    Ok(Some(whole.inherit_regularization_protection(&body)))
}

/// A body's record in the order of its steps ([`in_step_order`]).
struct Ordered {
    record: Brep,
    history: History,
    /// The old index of each face.
    faces: Vec<usize>,
}

/// The operand face `f` came from: the lowest it names, so a face of the base merged with a
/// tool's stays the base's.
fn operand_of(history: &History, f: usize) -> Option<usize> {
    history
        .faces
        .get(f)?
        .origins
        .iter()
        .map(|o| match *o {
            FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } => Some(operand),
            _ => None,
        })
        .try_fold(usize::MAX, |least, o| o.map(|o| least.min(o)))
        .filter(|&o| o != usize::MAX)
}

/// Whether every tool left faces on the body and every edge of the base is in it as it was.
fn meets_faces_only(base: &Brep, body: &Brep, history: &History) -> bool {
    let mut left = vec![false; history.operands];
    for f in 0..body.faces.len() {
        match operand_of(history, f).and_then(|o| left.get_mut(o)) {
            Some(slot) => *slot = true,
            None => return false,
        }
    }
    let mut kept = vec![false; base.edges.len()];
    for (edge, prov) in body.edges.iter().zip(&history.edges) {
        for origin in &prov.origins {
            let EdgeOrigin::Edge { operand: 0, edge: old } = *origin else { continue };
            let Some(was) = base.edges.get(old) else { return false };
            let same = was.curve == edge.curve && was.nurbs == edge.nurbs && was.interval == edge.interval && was.tolerance == edge.tolerance;
            match kept.get_mut(old) {
                Some(slot) if same && !*slot => *slot = true,
                _ => return false,
            }
        }
    }
    left.iter().all(|&l| l) && kept.iter().all(|&k| k)
}

/// `body` listed as its steps made in turn list it: the base's faces in their order, then each
/// step's in theirs; a base's face its own loops, then each step's; and the edges and vertices
/// numbered as the faces come to them. `None` for a record that does not hold together.
fn in_step_order(body: &Brep, history: &History) -> Option<Ordered> {
    let of: Vec<usize> = (0..body.faces.len()).map(|f| operand_of(history, f)).collect::<Option<_>>()?;
    let mut faces: Vec<usize> = (0..of.len()).collect();
    faces.sort_by_key(|&f| of.get(f).copied());
    let new_face = places(&faces);
    // Each face's loops in their new order: a loop round a step's faces goes with that step.
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for (f, face) in body.faces.iter().enumerate() {
        let mut order: Vec<(usize, usize)> = Vec::new();
        for (l, lp) in face.loops.iter().enumerate() {
            let step = match lp {
                Loop::Edges { edges } if of.get(f) == Some(&0) => {
                    let mut step = usize::MAX;
                    for used in edges {
                        for across in &body.edges.get(used.edge as usize)?.uses {
                            if across.face as usize != f {
                                step = step.min(*of.get(across.face as usize)?);
                            }
                        }
                    }
                    if step == usize::MAX { 0 } else { step }
                }
                _ => 0,
            };
            order.push((step, l));
        }
        order.sort_unstable();
        loops.push(order.into_iter().map(|(_, l)| l).collect());
    }
    let new_loop: Vec<Vec<u32>> = loops.iter().map(|order| places(order)).collect();
    let loop_place = |face: u32, l: u32| new_loop.get(face as usize)?.get(l as usize).copied();
    // An edge is numbered with the first loop that uses it; within one, in the order it has.
    let mut edges: Vec<(u32, u32, usize)> = Vec::new();
    for (e, edge) in body.edges.iter().enumerate() {
        let first = edge
            .uses
            .iter()
            .map(|u| Some((*new_face.get(u.face as usize)?, loop_place(u.face, u.r#loop)?)))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .min()?;
        edges.push((first.0, first.1, e));
    }
    edges.sort_unstable();
    let edges: Vec<usize> = edges.into_iter().map(|(_, _, e)| e).collect();
    let new_edge = places(&edges);

    let mut out = Brep { faces: Vec::new(), edges: Vec::new(), vertices: Vec::new(), ..body.clone() };
    for &f in &faces {
        let old = body.faces.get(f)?;
        let mut face = old.clone();
        face.loops = loops.get(f)?.iter().map(|&l| old.loops.get(l).cloned()).collect::<Option<_>>()?;
        for lp in &mut face.loops {
            if let Loop::Edges { edges } = lp {
                for used in edges {
                    used.edge = *new_edge.get(used.edge as usize)?;
                }
            }
        }
        out.faces.push(face);
    }
    let mut new_vertex: Vec<Option<u32>> = vec![None; body.vertices.len()];
    for &e in &edges {
        let mut edge = body.edges.get(e)?.clone();
        for v in &mut edge.vertices {
            let slot = new_vertex.get_mut(*v as usize)?;
            *v = match *slot {
                Some(n) => n,
                None => {
                    let n = u32::try_from(out.vertices.len()).ok()?;
                    out.vertices.push(body.vertices.get(*v as usize)?.clone());
                    *slot = Some(n);
                    n
                }
            };
        }
        for u in &mut edge.uses {
            u.r#loop = loop_place(u.face, u.r#loop)?;
            u.face = *new_face.get(u.face as usize)?;
        }
        edge.uses.sort_by_key(|u| u.face);
        out.edges.push(edge);
    }
    if out.vertices.len() != body.vertices.len() {
        return None;
    }
    // (one shell of faces: the caller checked it)
    for shell in &mut out.shells {
        let Shell::Faces { faces, wires } = shell else { return None };
        if !wires.is_empty() {
            return None;
        }
        for f in faces.iter_mut() {
            f.face = *new_face.get(f.face as usize)?;
        }
        faces.sort_by_key(|f| f.face);
    }
    if out.regions.iter().any(|r: &Region| r.shells != [0]) {
        return None;
    }
    let mut ordered = History { operands: history.operands, faces: Vec::new(), edges: Vec::new() };
    for &f in &faces {
        ordered.faces.push(history.faces.get(f)?.clone());
    }
    for &e in &edges {
        let mut prov = history.edges.get(e)?.clone();
        for f in &mut prov.faces {
            *f = *new_face.get(*f)? as usize;
        }
        ordered.edges.push(prov);
    }
    Some(Ordered { record: out, history: ordered, faces })
}

/// The new place of each old index, `order` listing the old indices in their new order.
fn places(order: &[usize]) -> Vec<u32> {
    let mut to = vec![0; order.len()];
    for (new, &old) in (0u32..).zip(order) {
        if let Some(slot) = to.get_mut(old) {
            *slot = new;
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Vec3;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn rod(x: f64, y: f64, z: f64, radius: f64, height: f64) -> Body {
        crate::cylinder(v(x, y, z), v(0.0, 0.0, 1.0), radius, height).unwrap()
    }

    fn block(corner: Vec3, size: Vec3) -> Body {
        crate::box_solid(corner, corner + size).unwrap()
    }

    /// The steps made in turn, with the history over `[base, tools…]` composed as they go.
    fn in_turn(base: &Body, steps: &[(&Body, BoolOp)]) -> (Body, History) {
        let mut body = base.clone();
        let mut history: Option<History> = None;
        for (tool, op) in steps {
            let next = crate::boolean(&body, tool, *op).unwrap().unwrap();
            let mut step = next.history().unwrap().clone();
            if let Some(before) = &history {
                step.substitute(0, before).unwrap();
            }
            history = Some(step);
            body = next;
        }
        (body, history.unwrap())
    }

    /// Made together, the steps give the body, history and face sources they give in turn.
    #[track_caller]
    fn same_as_in_turn(base: &Body, steps: &[(&Body, BoolOp)]) {
        let together = steps_together(base, steps).unwrap().expect("made together");
        let (body, history) = in_turn(base, steps);
        assert!(together.record() == body.record(), "the record differs");
        assert!(together.history() == Some(&history), "the history differs");
        assert_eq!(together.face_sources(), body.face_sources());
    }

    #[test]
    fn holes_pockets_and_studs_made_together_are_those_made_in_turn() {
        let plate = block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 5.0));
        let (cut, join) = (BoolOp::Cut, BoolOp::Union);
        // through holes of two radii near each other, a blind one, one from below and a slot
        let holes = [rod(5.0, 5.0, 0.0, 2.0, 5.0), rod(10.0, 5.0, 0.0, 0.8, 5.0), rod(15.0, 5.0, -1.0, 2.0, 7.0), rod(20.0, 5.0, 2.0, 1.5, 3.0)];
        let below = rod(26.0, 5.0, -1.0, 1.5, 3.0);
        let slot = block(v(32.0, 3.0, -1.0), v(1.0, 9.0, 7.0));
        let pocket = block(v(36.0, 3.0, 3.0), v(5.0, 2.0, 4.0));
        let stud = block(v(5.0, 20.0, 5.0), v(2.0, 2.0, 3.0));
        let pin = rod(12.0, 21.0, 5.0, 1.0, 6.0);
        // sunk into the plate, and one on its underside
        let sunk = rod(20.0, 21.0, 3.0, 1.0, 6.0);
        let under = block(v(25.0, 20.0, -2.0), v(3.0, 2.0, 2.0));
        let steps = [
            (&stud, join),
            (&holes[0], cut),
            (&slot, cut),
            (&pin, join),
            (&holes[3], cut),
            (&holes[1], cut),
            (&under, join),
            (&pocket, cut),
            (&holes[2], cut),
            (&sunk, join),
            (&below, cut),
        ];
        same_as_in_turn(&plate, &steps);
        // on a part that already has holes, and on a round one
        let (drilled, _) = in_turn(&plate, &[(&rod(50.0, 30.0, 0.0, 4.0, 5.0), cut)]);
        same_as_in_turn(&drilled, &steps);
        let disc = rod(0.0, 0.0, 0.0, 30.0, 4.0);
        let around = [rod(10.0, 0.0, 0.0, 1.0, 4.0), rod(-10.0, 3.0, 0.0, 1.0, 4.0), rod(0.0, 12.0, 1.0, 2.0, 3.0)];
        same_as_in_turn(&disc, &around.each_ref().map(|t| (t, cut)));
    }

    #[test]
    fn steps_that_may_differ_together_are_left_to_be_made_in_turn() {
        let plate = block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 5.0));
        let hole = rod(5.0, 5.0, 0.0, 2.0, 5.0);
        let left = |other: &Body, op: BoolOp| {
            assert!(steps_together(&plate, &[(&hole, BoolOp::Cut), (other, op)]).unwrap().is_none());
        };
        left(&rod(7.0, 5.0, 0.0, 2.0, 5.0), BoolOp::Cut); // overlaps the hole
        left(&rod(9.0, 5.0, 0.0, 2.0, 5.0), BoolOp::Cut); // touches it
        left(&rod(60.0, 20.0, 0.0, 2.0, 5.0), BoolOp::Cut); // crosses the outline
        left(&rod(30.0, 20.0, 8.0, 2.0, 5.0), BoolOp::Cut); // misses the plate
        left(&rod(30.0, 20.0, 8.0, 2.0, 5.0), BoolOp::Union); // joined apart from it
        left(&rod(30.0, 20.0, 1.0, 2.0, 3.0), BoolOp::Union); // inside it: adds nothing
        left(&crate::sphere(v(30.0, 20.0, 2.5), 1.0).unwrap(), BoolOp::Cut); // a cavity
        left(&rod(30.0, 20.0, 0.0, 2.0, 5.0), BoolOp::Intersect);
        left(&block(v(20.0, -1.0, -1.0), v(2.0, 42.0, 7.0)), BoolOp::Cut); // parts the plate
        // one step is not made any other way
        assert!(steps_together(&plate, &[(&hole, BoolOp::Cut)]).unwrap().is_none());
    }
}
