//! One face taken off a body whose neighbours close the gap by edges a heal knows, and the heal of
//! a flat chamfer strip.
//!
//! Such a strip lies between the face it was cut from (the top, say) and the walls under it: one
//! flat wall, and the rounds that wall runs into where the strips round them are gone. The walls
//! run on up to the top, and so do the edges between them. A strip beside it that stays ends on the
//! wall that has run on, in a new edge from the corner under the two strips up to the top.

use super::chamfer_run::{Side, clear_of_the_rest, meeting, runs_on};
use super::*;

/// The assembly a heal makes its edges in.
pub(super) struct Edges<'a> {
    pub asm: &'a mut Assembly,
    pub shared: &'a mut Shared,
}

/// The body without face `d`, checked. The vertices `moved` go where it says, which only a straight
/// edge that runs on along its own line follows; `replace` gives, for a face that stays and its use
/// of an edge of `d` (with that use's ends, where they are now), the edges that take its place.
/// `None` where `replace` has none, an edge does not follow, or the faces do not close.
pub(super) fn without(
    body: &Body,
    rec: &Brep,
    mut asm: Assembly,
    d: usize,
    moved: &HashMap<u32, Vec3>,
    replace: impl Fn(&mut Edges, usize, u32, [(u32, Vec3); 2]) -> Result<Option<Vec<AUse>>>,
) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let (tol, q) = (size * 1e-6, size * 1e-7);
    let vertex_moves = |l: &Loop| matches!(l, Loop::Vertex { vertex } if moved.contains_key(vertex));
    if rec.faces.iter().any(|f| f.loops.iter().any(vertex_moves)) {
        return Ok(None);
    }
    let gap: BTreeSet<u32> =
        asm.faces.get(d).and_then(Option::as_ref).map(|f| f.loops.iter().flatten().map(|u| u.edge).collect()).unwrap_or_default();
    let mut shared = Shared { q, vertices: HashMap::new(), lines: HashMap::new(), arcs: HashMap::new(), conics: HashMap::new() };
    for (i, v) in asm.vertices.iter().enumerate() {
        if !moved.contains_key(&(i as u32)) {
            shared.vertices.insert(key(Vec3::from(v.point), q), i as u32);
        }
    }
    let mut history = Vec::new();
    let mut rebuilt: Vec<(usize, AFace)> = Vec::new();
    for fi in (0..rec.faces.len()).filter(|f| *f != d) {
        let f = asm.faces.get(fi).and_then(Option::as_ref).ok_or_else(|| fail("face"))?.clone();
        if !f.loops.iter().flatten().any(|u| gap.contains(&u.edge) || corner_moves(&asm, moved, u)) {
            history.push(crate::record::from_face(0, fi, Change::Kept));
            continue;
        }
        let mut loops = Vec::with_capacity(f.loops.len());
        for l in &f.loops {
            let mut edges: Vec<AUse> = Vec::with_capacity(l.len() + 2);
            for u in l {
                let (va, vb) = asm.ends(u).ok_or_else(|| fail("edge"))?;
                let (from, to) = (position(&asm, moved, va)?, position(&asm, moved, vb)?);
                if gap.contains(&u.edge) {
                    let Some(made) = replace(&mut Edges { asm: &mut asm, shared: &mut shared }, fi, u.edge, [(va, from), (vb, to)])? else {
                        return Ok(None);
                    };
                    edges.extend(made);
                } else if corner_moves(&asm, moved, u) {
                    let (was_a, was_b) = (asm.point(va).ok_or_else(|| fail("vertex"))?, asm.point(vb).ok_or_else(|| fail("vertex"))?);
                    let straight = matches!(asm.edges.get(u.edge as usize).map(|e| &e.curve), Some(Curve::Line { .. }));
                    if !straight || !runs_on([was_a, was_b], [from, to], tol) {
                        return Ok(None);
                    }
                    let stretched = shared.line(&mut asm, from, to)?;
                    asm.piece(stretched.edge, u.edge);
                    edges.push(stretched);
                } else {
                    edges.push(u.clone());
                }
            }
            if edges.is_empty() {
                return Ok(None);
            }
            loops.push(edges);
        }
        rebuilt.push((fi, AFace { loops, domain: None, ..f }));
        history.push(crate::record::from_face(0, fi, Change::Modified));
    }
    for (fi, face) in &mut rebuilt {
        match surf_of(rec, *fi) {
            Some(Surf::Plane { .. }) => {}
            Some(Surf::Cylinder { .. }) => *face = run_over::wall_form(&mut asm, rec, *fi, face, size)?,
            _ => return Ok(None),
        }
    }
    if let Some(slot) = asm.faces.get_mut(d) {
        *slot = None;
    }
    for (fi, face) in rebuilt {
        if let Some(slot) = asm.faces.get_mut(fi) {
            *slot = Some(face);
        }
    }
    hold_end_vertices(&mut asm);
    let finished = asm.finish()?;
    let healed = crate::assemble::body_with_history(finished, &asm, body, history)?;
    if let Some(failure) = checked_locally(body, &healed)? {
        log::debug!("delete_faces: the body without face {d} fails its check: {failure}");
        return Ok(None);
    }
    Ok(clear_of_the_rest(&healed)?.then_some(healed))
}

/// The body with flat strip `d` gone and the walls under it run on to the face it was cut from,
/// checked. `None` where it is no such strip, or the walls do not close the gap.
pub(super) fn heal_strip(body: &Body, rec: &Brep, d: usize) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let tol = size * 1e-6;
    let Some(Surf::Plane { .. }) = surf_of(rec, d) else { return Ok(None) };
    let outline = {
        let asm = Assembly::keeping_vertex_loops(rec)?;
        match asm.faces.get(d).and_then(Option::as_ref).map(|f| f.loops.clone()).as_deref() {
            Some([one]) if one.len() >= 3 => one.clone(),
            _ => return Ok(None),
        }
    };
    let across = |u: &AUse| match faces_of(rec.edges.get(u.edge as usize)?)[..] {
        [a, b] if a == d => Some((b, Side::of(rec, b)?)),
        [a, b] if b == d => Some((a, Side::of(rec, a)?)),
        _ => None,
    };
    let Some(beside) = outline.iter().map(across).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let Some(beside) = in_runs(&outline, &beside) else { return Ok(None) };
    // The flat faces beside it in turn as the one it was cut from.
    for (at, (top, side, on_it)) in beside.iter().enumerate() {
        let (top, side) = (*top, *side);
        if !matches!(side, Side::Plane(..)) || on_it.len() != 1 {
            continue;
        }
        let asm = Assembly::keeping_vertex_loops(rec)?;
        let n = beside.len();
        // The walls in order round the strip, from the end of its edge on the top.
        let walls: Vec<Wall> = (1..n)
            .filter_map(|i| {
                let (_, side, uses) = beside.get((at + i) % n)?;
                Some(Wall { side: *side, uses, ends: [asm.ends(uses.first()?)?.0, asm.ends(uses.last()?)?.1] })
            })
            .collect();
        let Some(Corners { moved, ended, ends }) = corners(&asm, &walls, side, d, rec, tol) else { continue };
        let on_top = |asm: &Assembly, v: u32| ends.get(&v).map_or_else(|| position(asm, &moved, v), |end| Ok(*end));
        let along = |edges: &mut Edges, wall: &Wall| -> Result<Option<AUse>> {
            let [a, b] = wall.ends;
            let (from, to) = (on_top(edges.asm, a)?, on_top(edges.asm, b)?);
            let mid = wall.uses.first().and_then(|u| edges.asm.edges.get(u.edge as usize)).and_then(|e| {
                let curve = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_ref().unwrap_or(&e.curve)).ok()?;
                curve.point(0.5 * (e.interval[0] + e.interval[1]))
            });
            meeting(edges.shared, edges.asm, (side, wall.side), from, to, mid, tol)
        };
        let healed = without(body, rec, asm, d, &moved, |edges, face, edge, [(_, from), (_, to)]| {
            if face == top {
                // The strip ran its outline one way and the top runs the shared edge the other, so
                // the top takes the walls' new edges as the strip ran them. A strip that stays has
                // its edge on the top already.
                return walls.iter().filter(|w| !w.uses.iter().any(|u| ended.contains(&u.edge))).map(|w| along(edges, w)).collect();
            }
            if ended.contains(&edge) {
                return edges.shared.line(edges.asm, from, to).map(|u| Some(vec![u]));
            }
            let Some(wall) = walls.iter().find(|w| w.uses.iter().any(|u| u.edge == edge)) else { return Ok(None) };
            if wall.uses.first().is_none_or(|u| u.edge != edge) {
                // one new edge takes the place of the whole run
                return Ok(Some(Vec::new()));
            }
            let Some(u) = along(edges, wall)? else { return Ok(None) };
            // (the wall runs its edges the other way round)
            let [vb, va] = wall.ends;
            let (from, to) = (position(edges.asm, &moved, va)?, position(edges.asm, &moved, vb)?);
            let mut made = Vec::with_capacity(3);
            if let Some(end) = ends.get(&va) {
                made.push(edges.shared.line(edges.asm, from, *end)?);
            }
            made.push(AUse { forward: !u.forward, ..u });
            if let Some(end) = ends.get(&vb) {
                made.push(edges.shared.line(edges.asm, *end, to)?);
            }
            Ok(Some(made))
        });
        match healed {
            Ok(Some(healed)) => return Ok(Some(healed)),
            Err(e) if stopped() => return Err(e),
            Err(e) => log::debug!("delete_faces: running the walls under strip {d} on to face {top} failed: {e}"),
            Ok(None) => {}
        }
    }
    Ok(None)
}

/// A face beside a strip: the strip's uses of its edges on that face, in a row, and the corners
/// they start and end at.
struct Wall<'a> {
    side: Side,
    uses: &'a [AUse],
    ends: [u32; 2],
}

/// The faces beside a strip in order round its `outline`, `beside` naming the one across each
/// edge, with the strip's uses on it: a heal can leave a border in several edges, one after the
/// other. `None` where a face is beside the strip at two places.
fn in_runs(outline: &[AUse], beside: &[(usize, Side)]) -> Option<Vec<(usize, Side, Vec<AUse>)>> {
    let n = outline.len();
    let before = |i: usize| beside.get((i + n - 1) % n).map(|b| b.0);
    let start = (0..n).find(|&i| before(i) != beside.get(i).map(|b| b.0))?;
    let mut runs: Vec<(usize, Side, Vec<AUse>)> = Vec::with_capacity(n);
    for i in (0..n).map(|k| (start + k) % n) {
        let (&(face, side), u) = (beside.get(i)?, outline.get(i)?);
        match runs.last_mut() {
            Some((last, _, uses)) if *last == face => uses.push(u.clone()),
            _ => runs.push((face, side, vec![u.clone()])),
        }
    }
    (runs.iter().map(|r| r.0).collect::<BTreeSet<_>>().len() == runs.len()).then_some(runs)
}

/// What the corners round a strip do when it goes.
struct Corners {
    /// Where the vertices that move go.
    moved: HashMap<u32, Vec3>,
    /// The strip's edges on other strips, which stay and end on the wall beside them.
    ended: BTreeSet<u32>,
    /// By the corner under such a strip, where its new edge on the wall reaches the top.
    ends: HashMap<u32, Vec3>,
}

/// [`Corners`] of the walls under strip `d`: each corner goes to the top along the one edge that
/// runs from it between its two walls. Where there is none, the first or last wall is a strip that
/// stays: it and the wall beside it meet in a new edge from the corner to the top, and its edge on
/// the top runs on, or back, to there. `None` where a corner does neither.
fn corners(asm: &Assembly, walls: &[Wall], top: Side, d: usize, rec: &Brep, tol: f64) -> Option<Corners> {
    // The one straight edge from `v` that is not of `d`, by the point at its other end.
    let kept = |v: u32| -> Option<Vec3> {
        let mut at_v = rec.edges.iter().enumerate().filter(|(_, e)| e.vertices.contains(&v) && !faces_of(e).contains(&d));
        let (Some((k, _)), None) = (at_v.next(), at_v.next()) else { return None };
        let edge = asm.edges.get(k)?;
        let far = edge.vertices.into_iter().find(|w| *w != v)?;
        matches!(edge.curve, Curve::Line { .. }).then(|| asm.point(far)).flatten()
    };
    // Where the edge from `far` to `at` runs on, or back, to all of `sides`, the first of which it crosses.
    let reach = |at: Vec3, far: Vec3, sides: [Side; 3]| -> Option<Vec3> {
        let x = sides[0].meets(at, far, tol)?;
        (x.is_finite() && runs_on([far, at], [far, x], tol) && sides.iter().all(|s| s.holds(x, tol))).then_some(x)
    };
    let mut found = Corners { moved: HashMap::new(), ended: BTreeSet::new(), ends: HashMap::new() };
    let last = walls.len().checked_sub(2)?;
    for (i, pair) in walls.windows(2).enumerate() {
        let [u, w] = pair else { return None };
        let (one, other) = (&u.side, &w.side);
        let v = u.ends[1];
        let at = asm.point(v)?;
        if let Some(x) = kept(v).and_then(|far| reach(at, far, [top, *one, *other])) {
            found.moved.insert(v, x);
            continue;
        }
        // The strip that stays, its corner on the top, and the wall it ends on.
        let staying = [(i == 0, u, u.ends[0], *one, *other), (i == last, w, w.ends[1], *other, *one)];
        let (edge, t, x) = staying.into_iter().filter(|s| s.0).find_map(|(_, staying, t, strip, wall)| {
            let [edge] = staying.uses else { return None };
            if ![strip, wall].iter().all(|s| matches!(s, Side::Plane(..)) && s.holds(at, tol)) {
                return None;
            }
            Some((edge.edge, t, reach(asm.point(t)?, kept(t)?, [wall, strip, top])?))
        })?;
        found.moved.insert(t, x);
        found.ended.insert(edge);
        found.ends.insert(v, x);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A border in several edges is one run, also where the outline starts in the middle of it. A
    /// face beside the strip at two places is refused.
    #[test]
    fn the_edges_on_one_face_beside_a_strip_are_one_run() {
        let outline: Vec<AUse> = (0..5).map(|edge| AUse { edge, forward: true, given: None }).collect();
        let side = Side::Plane(Vec3::Z, 0.0);
        let runs = |faces: [usize; 5]| {
            let beside = faces.map(|f| (f, side));
            in_runs(&outline, &beside)
                .map(|runs| runs.into_iter().map(|(f, _, uses)| (f, uses.iter().map(|u| u.edge).collect::<Vec<_>>())).collect::<Vec<_>>())
        };
        assert_eq!(runs([7, 7, 4, 5, 6]), Some(vec![(7, vec![0, 1]), (4, vec![2]), (5, vec![3]), (6, vec![4])]));
        assert_eq!(runs([7, 4, 5, 6, 7]), Some(vec![(4, vec![1]), (5, vec![2]), (6, vec![3]), (7, vec![4, 0])]));
        assert_eq!(runs([7, 4, 7, 5, 6]), None);
    }
}
