//! One face taken off a body whose neighbours close the gap by edges a heal knows, and the heal of
//! a flat chamfer strip with no other strip beside it.
//!
//! Such a strip lies between the face it was cut from (the top, say) and the walls under it: one
//! flat wall, and the rounds that wall runs into where the strips round them are gone. The walls
//! run on up to the top, and so do the edges between them.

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
    if beside.iter().map(|b| b.0).collect::<BTreeSet<_>>().len() != beside.len() {
        return Ok(None);
    }
    // The flat faces beside it in turn as the one it was cut from.
    for (at, &(top, side)) in beside.iter().enumerate() {
        if !matches!(side, Side::Plane(..)) {
            continue;
        }
        let asm = Assembly::keeping_vertex_loops(rec)?;
        let n = outline.len();
        // The walls in order round the strip, from the end of its edge on the top.
        let walls: Vec<(&AUse, Side)> = (1..n).filter_map(|i| Some((outline.get((at + i) % n)?, beside.get((at + i) % n)?.1))).collect();
        let Some(moved) = corners(&asm, &walls, side, d, rec, tol) else { continue };
        let along = |edges: &mut Edges, (u, wall): &(&AUse, Side)| -> Result<Option<AUse>> {
            let (a, b) = edges.asm.ends(u).ok_or_else(|| fail("edge"))?;
            let (from, to) = (position(edges.asm, &moved, a)?, position(edges.asm, &moved, b)?);
            let mid = edges.asm.edges.get(u.edge as usize).and_then(|e| {
                let curve = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_ref().unwrap_or(&e.curve)).ok()?;
                curve.point(0.5 * (e.interval[0] + e.interval[1]))
            });
            meeting(edges.shared, edges.asm, (side, *wall), from, to, mid, tol)
        };
        let healed = without(body, rec, asm, d, &moved, |edges, face, edge, _| {
            if face == top {
                // The strip ran its outline one way and the top runs the shared edge the other, so
                // the top takes the walls' new edges as the strip ran them.
                return walls.iter().map(|w| along(edges, w)).collect();
            }
            let Some(wall) = walls.iter().find(|(u, _)| u.edge == edge) else { return Ok(None) };
            Ok(along(edges, wall)?.map(|u| vec![AUse { forward: !u.forward, ..u }]))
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

/// Where the corners between the walls under strip `d` go on the top: each along the one edge that
/// runs from it between its two walls. `None` where one has no such edge, or an end of the strip's
/// edge on the top would have to move.
fn corners(asm: &Assembly, walls: &[(&AUse, Side)], top: Side, d: usize, rec: &Brep, tol: f64) -> Option<HashMap<u32, Vec3>> {
    let mut moved = HashMap::new();
    for pair in walls.windows(2) {
        let [(u, one), (_, other)] = pair else { return None };
        let v = asm.ends(u)?.1;
        let kept: Vec<u32> = (0..rec.edges.len() as u32)
            .filter(|&e| rec.edges.get(e as usize).is_some_and(|e| e.vertices.contains(&v) && !faces_of(e).contains(&d)))
            .collect();
        let [k] = kept[..] else { return None };
        let edge = asm.edges.get(k as usize)?;
        let far = asm.point(edge.vertices.into_iter().find(|w| *w != v)?)?;
        let at = asm.point(v)?;
        let x = top.meets(at, far, tol)?;
        let fits = x.is_finite() && matches!(edge.curve, Curve::Line { .. }) && runs_on([far, at], [far, x], tol);
        if !fits || ![*one, *other, top].iter().all(|s| s.holds(x, tol)) {
            return None;
        }
        moved.insert(v, x);
    }
    Some(moved)
}
