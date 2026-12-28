//! A face whose whole outline lies on the cylinder beside it, taken off by running that cylinder
//! on over it.
//!
//! SolidCore's extension heal can close a corner with such a face: where the last flat strip of a
//! chamfer goes and the round beside it should reach the face the chamfer was cut from, it fits a
//! free-form patch into the round's own outline instead. The patch bulges off the round by a few
//! micrometres and stands as a face of its own, which no extension takes off again, since its
//! neighbours already meet all the way round it.

use super::*;

/// How many points of an edge are asked whether they lie on the cylinder, before the pcurve made
/// on it proves the whole edge.
const ASKED: usize = 8;

/// The cylinder beside face `d` that holds its whole outline, and the one edge between the two.
fn beneath(asm: &Assembly, rec: &Brep, d: usize, tol: f64) -> Option<(usize, u32)> {
    let [outline] = &asm.faces.get(d)?.as_ref()?.loops[..] else { return None };
    let on = |w: &Wrap, u: &AUse| {
        let Some(e) = asm.edges.get(u.edge as usize) else { return false };
        let Ok(curve) = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_deref().unwrap_or(&e.curve)) else { return false };
        let [from, to] = e.interval;
        (0..=ASKED).all(|i| curve.point(from + (to - from) * i as f64 / ASKED as f64).is_some_and(|p| w.on_wall(arr(p), tol.max(e.tolerance))))
    };
    let beside: BTreeSet<(usize, u32)> = outline
        .iter()
        .filter_map(|u| Some((u.edge, rec.edges.get(u.edge as usize)?)))
        .flat_map(|(at, e)| faces_of(e).into_iter().filter(|f| *f != d).map(move |f| (f, at)))
        .collect();
    beside.iter().copied().find(|&(f, _)| {
        let Some(Surf::Cylinder { o, a, r, .. }) = surf_of(rec, f) else { return false };
        let w = Wrap { origin: arr(o), axis: arr(a), radius: r };
        beside.iter().filter(|(g, _)| *g == f).count() == 1 && outline.iter().all(|u| on(&w, u))
    })
}

/// Cylinder face `face`, which stood as face `f`, with its form and pcurves over its new boundary:
/// on its frame's quarters, or on arcs of its own where a pcurve is not proved there.
pub(super) fn wall_form(asm: &mut Assembly, rec: &Brep, f: usize, face: &AFace, size: f64) -> Result<AFace> {
    let mut form = |own: bool| {
        let mut on = face.clone();
        form_on_new_boundary(asm, rec, f, &mut on, own, Some(size * 1e-6), size).map(|()| on)
    };
    form(false).or_else(|e| {
        log::debug!("delete_faces: face {f} on its frame's quarters: {e}");
        form(true)
    })
}

/// The body with face `d` gone and the cylinder beside it in its place, checked. `None` where no
/// cylinder beside it holds its whole outline, or the two do not join into one face.
pub(super) fn heal(body: &Body, rec: &Brep, d: usize) -> Result<Option<Body>> {
    let size = body.size().max(1e-9);
    let tol = size * 1e-6;
    let mut asm = Assembly::keeping_vertex_loops(rec)?;
    let Some((f, between)) = beneath(&asm, rec, d, tol) else { return Ok(None) };
    let taken = |f: usize| asm.faces.get(f).and_then(Option::as_ref).cloned().ok_or_else(|| fail("face"));
    let (wall, patch) = (taken(f)?, taken(d)?);
    let Some(at) = wall.loops.iter().position(|l| l.iter().any(|u| u.edge == between)) else { return Ok(None) };
    let Some(outline) = patch.loops.first() else { return Ok(None) };
    let Some(joined) = wall.loops.get(at).and_then(|l| splice(l, outline, between)) else { return Ok(None) };
    let mut loops = wall.loops.clone();
    if let Some(slot) = loops.get_mut(at) {
        *slot = joined;
    }
    let over = AFace { loops, domain: None, ..wall };
    let made = wall_form(&mut asm, rec, f, &over, size)?;
    if let Some(slot) = asm.faces.get_mut(d) {
        *slot = None;
    }
    if let Some(slot) = asm.faces.get_mut(f) {
        *slot = Some(made);
    }
    let history = (0..rec.faces.len())
        .filter(|g| *g != d)
        .map(|g| crate::record::from_face(0, g, if g == f { Change::Modified } else { Change::Kept }))
        .collect();
    let finished = asm.finish()?;
    let healed = crate::assemble::body_with_history(finished, &asm, body, history)?;
    if let Some(failure) = checked_locally(body, &healed)? {
        log::debug!("delete_faces: the cylinder run on over face {d} fails its check: {failure}");
        return Ok(None);
    }
    Ok(Some(healed))
}

/// `healed`, a heal of `input` by extension, with every free-form patch the heal made on a
/// cylinder beside it taken off again, and the slits it left in a flat face with them. `healed` as
/// it is where it has no such patch; a stop is passed on.
pub(super) fn without_patches(input: &Body, healed: Body) -> Result<Body> {
    let mut clean = healed;
    let mut taken = false;
    // (each round takes one face off, so it ends)
    loop {
        let rec = crate::native::shared_brep_record(&clean)?;
        let made: Vec<usize> = clean.history().map_or(Vec::new(), |h| {
            (0..rec.faces.len())
                .filter(|&f| surf_of(&rec, f).is_none())
                .filter(|&f| h.faces.get(f).is_some_and(|p| !p.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }))))
                .collect()
        });
        let mut next = None;
        for d in made {
            match guard("delete face", || heal(&clean, &rec, d)) {
                Ok(Some(over)) => {
                    next = Some(over);
                    break;
                }
                Err(e) if stopped() => return Err(e),
                Err(e) => log::debug!("delete_faces: running a cylinder on over patch {d} failed: {e}"),
                Ok(None) => {}
            }
        }
        let Some(over) = next else { break };
        let history = crate::boolean_record::through(&over, 0, clean.history());
        clean = over.with_checked_history(history, &crate::record::counts(&[input]));
        taken = true;
    }
    if !taken {
        return Ok(clean);
    }
    Ok(without_slits(input, clean.clone())?.unwrap_or(clean))
}
