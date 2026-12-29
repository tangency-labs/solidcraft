//! A face a match rebuilt, put back among the other faces of its sheet (#36287).
//!
//! A match replaces one face of a surface body and leaves the others alone: each stays the face
//! it was, and every edge the rebuilt face shared with one of them is shared again wherever the
//! rebuilt face's boundary still runs along it. Where it does not (the matched edge itself was
//! shared, a side the match rebuilds has left the edge or got shorter than it), the other face
//! stays where it is with a free edge there, and a note says so. Nothing is refused for it: such
//! a match built before, with the other faces lost. A feature made on the rebuilt face then (an Edit
//! Face on its control points, an Offset to one side) still finds it as it was: the same surface,
//! used on the same side ([`as_made`]).

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::brep as b;

use crate::body::Body;
use crate::history::{Change, FaceOrigin};
use crate::matchsurf::reason;
use crate::surface_extend::{Piece, RunsOn, connected_faces, crossed_face, kept_piece, meets_off_shared, neighbours, runs_on, shared_edges, stopped};
use crate::surfaces::{Parts, face_sides, sewing_tolerance, sewn_split, sheet_of_split, sheet_unsewn, uv_swapped};
use crate::{KernelError, Result};

/// A piece with its faces that are not proved ([`Body::unchecked_faces`]), by their index in it.
type Marked = (Piece, Vec<usize>);

/// What the user should know where the faces joined to the rebuilt one no longer face as they did.
pub(crate) const TURNED: &str = "the faces joined to the rebuilt one were turned over with it, so that the sheet faces one way: an Offset or a Thicken made on one of them goes to its other side";

/// What the user should know where the rebuilt face does not face as the target does: the match
/// closed the sheet, whose faces then all face outwards, or the target was turned over (Reverse
/// Normal), which a match saved before `turned_side` does not follow.
pub(crate) const AGAINST: &str = "the rebuilt face faces the other way than the target (as it does where the match closes the sheet, whose faces then all face outwards, or where the target's normal was reversed): an Offset or a Thicken made on it goes to its other side";

/// Whether failure `e` ends the match: the work was stopped (cancelled, or its allowance spent).
/// Any other, one inside the kernel too, only costs the sheet what it was for, which a note says:
/// the rebuilt face and the faces beside it are made by then.
pub(crate) fn ends(e: &KernelError) -> bool {
    matches!(e, KernelError::Stopped(_)) || stopped()
}

/// `sheet` (one face, made from face `face` of `body` by a match to `target`) in the place of that
/// face among the other faces of `body`, with what the user should know of it. It is sewn turned over
/// when `turn`, so that all the faces sewn face one way, and then has its own side again, the faces
/// joined to it turned with it ([`as_made`]). The faces its shared edges connected to it (its group,
/// [`connected_faces`]) are sewn to it as Surface Extend sews the faces beside one it grew: an edge of one that ends part
/// way along the other's is split there ([`sheet_of_split`]), so a side the match made longer or
/// shorter is joined along the part both run. They are sewn within twice the larger of the widest
/// tolerance of the edges the face shared (the match reads its kept side on the face's surface,
/// within the edge's tolerance of the edge itself) and the tolerance a hole or a trim is cut again
/// at; the kept side is built that near its edges too ([`kept_side_shared`]). The other groups
/// shared no edge with the face and are put beside it unsewn, as they were. Where the sewing is
/// refused, every piece is put side by side and a note gives the reason; only a stop ([`ends`]), or
/// pieces that make no body at all, is an error.
///
/// The history is over `[body, target]`, or `[body]` where a curve was the target: the rebuilt face is the body's face, modified, and every
/// other one the face it was, kept. A face `body` holds unproved ([`Body::unchecked_faces`]) is as
/// unproved in the result.
pub(crate) fn put_back(body: &Body, target: Option<&Body>, face: usize, sheet: &Body, turn: bool) -> Result<(Body, Vec<String>)> {
    let r = body.record();
    let operands: Vec<&Body> = std::iter::once(body).chain(target).collect();
    let made = |turn: bool| -> Result<Marked> {
        let c = Parts::of_body(sheet, sheet.record(), &[(0, turn)])?.canonical()?;
        Ok(((c.brep, vec![crate::record::from_face(0, face, Change::Modified)]), c.unchecked))
    };
    let unproved = body.unchecked_faces();
    let mut own: Option<Marked> = None;
    let mut beside: Vec<Marked> = Vec::new();
    for group in connected_faces(r) {
        let rest: Vec<(usize, bool)> = group.iter().filter(|f| **f != face).map(|f| (*f, false)).collect();
        if rest.is_empty() {
            continue;
        }
        let piece = marked(kept_piece(r, &rest)?, &unproved);
        if group.contains(&face) {
            own = Some(piece);
        } else {
            beside.push(piece);
        }
    }
    let near = neighbours(r, face);
    let reach = (2.0 * crate::smlib_sweeps::curve_tolerance(sheet)).max(shared_reach(r, face));
    let mut notes = Vec::new();
    let mut sewn_back = true;
    let out = match own {
        None => unsewn([vec![made(false)?], beside].concat(), &operands)?,
        Some(own) => match sewn(vec![made(turn)?, own.clone()], &beside, &operands, reach) {
            Ok(out) => out,
            Err(e) if ends(&e) => return Err(e),
            Err(e) => {
                sewn_back = false;
                notes.push(format!(
                    "the rebuilt face could not be joined to the faces next to it ({}): they stay in the body, apart from it",
                    reason(&e)
                ));
                unsewn([vec![made(false)?, own], beside].concat(), &operands)?
            }
        },
    };
    let out = match as_made(&out, face, sheet, &operands) {
        Ok(None) => out,
        Ok(Some(out)) => out,
        Err(e) if ends(&e) => return Err(e),
        Err(e) => {
            notes.push(format!("the joining changed the rebuilt face's own surface ({}): check the features made on it", reason(&e)));
            out
        }
    };
    let Ok(origins) = origins(&out) else {
        notes.push("whether the faces next to the rebuilt face are still joined to it could not be checked".into());
        return Ok((out, notes));
    };
    let mut open = BTreeMap::new();
    if sewn_back {
        match parted(body, face, &near, &out, &origins, reach) {
            Ok(found) => {
                let left = found.values().filter(|l| l.sure).count();
                if left > 0 {
                    notes.push(came_apart(left));
                }
                if left < found.len() {
                    notes.push("whether every face next to the rebuilt face is still joined to it all along their edge could not be checked".into());
                }
                open = found;
            }
            Err(e) if ends(&e) => return Err(e),
            Err(e) => notes.push(format!("whether the faces next to the rebuilt face are still joined to it could not be checked ({})", reason(&e))),
        }
    }
    match crosses(body, face, sheet, &out, &origins, &open, reach) {
        Ok(Some(false)) => {}
        Ok(Some(true)) => notes.push("the rebuilt face crosses or ends on another face of the body".into()),
        Ok(None) => notes.push("whether the rebuilt face crosses the body's other faces could not be checked".into()),
        Err(e) if ends(&e) => return Err(e),
        Err(e) => notes.push(format!("whether the rebuilt face crosses the body's other faces could not be checked ({})", reason(&e))),
    }
    Ok((out, notes))
}

/// `out` with the rebuilt face (the one that was the matched body's face `face`) as the match made it,
/// `sheet`'s one face: on that very surface, its control points numbered as there, and used on the
/// side it has there. `None` where it is so already.
///
/// SMLib uses every face of an open sheet along its surface's natural normal, so a face the match
/// used against it comes back from the sewing with its surface's u and v swapped; swapped back
/// ([`uv_swapped`]) it is the same face. Where the sewn sheet then faces the other way at it, all the
/// faces joined to it are turned over with it, so that they still face one way: 0.74.0 gave the
/// rebuilt face alone, and it is what a feature saved after the match was made on. A shell that closed
/// has its side from what it encloses and keeps it.
///
/// A net edit keeps the same rule by leaving SMLib out (`backend::nets::taken_back`): its faces and
/// edges are the input's. A sewing is SMLib's own work, so here the swap is undone after it.
///
/// The faces and edges are as the sewing left them, so its own check's verdict stands.
fn as_made(out: &Body, face: usize, sheet: &Body, operands: &[&Body]) -> Result<Option<Body>> {
    let changed = |why: &str| KernelError::Failed(why.into());
    let made = sheet.record().faces.first().ok_or_else(|| changed("it is missing"))?;
    let side = face_sides(sheet.record()).first().copied().unwrap_or(true);
    let now = origins(out)?.iter().position(|f| *f == face).ok_or_else(|| changed("it is missing"))?;
    let mut r = out.record().clone();
    let was = r.faces.get_mut(now).ok_or_else(|| changed("it is missing"))?;
    let swapped = was.parameters() != made.parameters();
    if swapped {
        let back = uv_swapped(was).filter(|f| f.parameters() == made.parameters());
        *was = back.ok_or_else(|| changed("it is on another surface"))?;
    }
    let turned = (face_sides(&r).get(now) == Some(&side)) == swapped;
    if !swapped && !turned {
        return Ok(None);
    }
    let holds = |s: &b::Shell| matches!(s, b::Shell::Faces { faces, .. } if faces.iter().any(|f| f.face as usize == now));
    let closed: BTreeSet<u32> = r.regions.iter().skip(1).flat_map(|g| g.shells.iter().copied()).collect();
    for (i, shell) in r.shells.iter_mut().enumerate().filter(|(_, s)| holds(s)) {
        let turned = turned && !closed.iter().any(|c| *c as usize == i);
        if let b::Shell::Faces { faces, .. } = shell {
            for f in faces {
                // The swap alone turns the rebuilt face's surface, not the face.
                f.forward ^= turned ^ (swapped && f.face as usize == now);
            }
        }
    }
    let faces = out.history().map(|h| h.faces.clone()).ok_or_else(|| changed("its history is lost"))?;
    let again = sheet_unsewn(&[(r, faces)], &[out.unchecked_faces()], operands)?;
    if out.known.lock().is_ok_and(|k| k.stitch_passed) {
        crate::validation::know(&again, |k| k.stitch_passed = true);
    }
    Ok(Some(again))
}

/// The note of `n` faces next to the rebuilt one that are no longer joined to it all along the
/// edges they shared.
fn came_apart(n: usize) -> String {
    match n {
        1 => {
            "the rebuilt face is no longer joined to a face next to it all along the edge they shared: that face stays in the body, open there".into()
        }
        n => format!(
            "the rebuilt face is no longer joined to {n} faces next to it all along the edges they shared: those faces stay in the body, open there"
        ),
    }
}

/// Twice the widest tolerance of the edges face `face` of `r` shares with other faces.
fn shared_reach(r: &b::Brep, face: usize) -> f64 {
    let shared = |e: &&b::Edge| e.uses.iter().any(|u| u.face as usize == face) && e.uses.iter().any(|u| u.face as usize != face);
    2.0 * r.edges.iter().filter(shared).map(|e| e.tolerance).fold(0.0, f64::max)
}

/// How near the edges of its kept side (`far`, edges of face `face` of `r`) the rebuilt face's own
/// must run to be sewn to the other faces that share one of them: half the distance the sheet is sewn
/// within, less what the cuts add. That is the widest tolerance those edges have, or five times the
/// sheet's own (the smallest of its edges and corners), so a sheet matched again and again isn't
/// sewn from farther off each time. `None` where no other face does.
pub(crate) fn kept_side_shared(r: &b::Brep, face: usize, far: &[usize]) -> Option<f64> {
    let shared = far.iter().filter_map(|e| r.edges.get(*e)).any(|e| e.uses.iter().any(|u| u.face as usize != face));
    shared.then(|| 0.5 * sewing_tolerance(r, shared_reach(r, face)))
}

/// Whether the rebuilt face `sheet` (in the place of face `face` of `body`) crosses another face of
/// the body or ends on one, as Surface Extend tells it. A face it is sewn to in the result `out`
/// (faces `origins`) is read there, as sewn ([`meets_off_shared`]), where the two may meet along the
/// edges they share and along those they shared before that came apart (`open`, [`parted`]). `None`
/// where they meet in a curve not shown to lie on those edges or off them. Read
/// before the sewing, their edges would run beside each other, since the rebuilt side is built near
/// a curved edge, not on it ([`kept_side_shared`]), and there the imprint can leave a face of no
/// width that no record holds. Along an edge means within the distance the sheet is sewn at
/// (`reach`, [`sewing_tolerance`]). Every other face is read as it was in `body`
/// ([`crossed_face`]); one whose box lies clear of the rebuilt face's cannot meet it and is not
/// asked.
fn crosses(body: &Body, face: usize, sheet: &Body, out: &Body, origins: &[usize], open: &BTreeMap<usize, Left>, reach: f64) -> Result<Option<bool>> {
    let r = body.record();
    let reach = sewing_tolerance(r, reach);
    let o = out.record();
    let now = origins.iter().position(|f| *f == face).ok_or_else(|| KernelError::Failed("the rebuilt face is missing".into()))?;
    let joined: Vec<(usize, usize)> = neighbours(o, now).into_iter().filter_map(|g| Some((g, *origins.get(g)?))).collect();
    let mut skip: Vec<usize> = joined.iter().map(|(_, was)| *was).collect();
    let tol = 10.0 * body.tolerance().max(sheet.tolerance());
    if let (Some(faces), Some(own)) = (body.face_boxes(), sheet.face_boxes()) {
        // Boxes at least `tol` apart: a negative depth allowed, which solidcore's test takes.
        skip.extend(faces.iter().enumerate().filter(|(_, b)| own.iter().all(|a| !a.may_penetrate(b, -tol))).map(|(f, _)| f));
    }
    let mut proved = match crossed_face(body, r, face, sheet, &skip, reach)? {
        Some((_, true)) => return Ok(Some(true)),
        met => met.is_none(),
    };
    if joined.is_empty() {
        return Ok(proved.then_some(false));
    }
    let piece = crate::surfaces::taken(out, o, &[(now, false)])?;
    for (g, was) in joined {
        let mut along = shared_edges(o, now, g);
        along.extend(open.get(&was).into_iter().flat_map(|l| &l.edges));
        match meets_off_shared(&piece, out, g, &along, reach)? {
            Some(true) => return Ok(Some(true)),
            met => proved &= met.is_some(),
        }
    }
    Ok(proved.then_some(false))
}

/// `piece`, faces of the matched body, with those of them that are among its `unproved` faces.
fn marked(piece: Piece, unproved: &[usize]) -> Marked {
    let of = |h: &crate::history::FaceProv| matches!(h.origins.as_slice(), [FaceOrigin::Face { face, .. }] if unproved.contains(face));
    let unchecked = piece.1.iter().enumerate().filter(|(_, h)| of(h)).map(|(i, _)| i).collect();
    (piece, unchecked)
}

/// `pieces` side by side in one body, none sewn to another.
fn unsewn(pieces: Vec<Marked>, operands: &[&Body]) -> Result<Body> {
    let (pieces, unchecked): (Vec<Piece>, Vec<Vec<usize>>) = pieces.into_iter().unzip();
    sheet_unsewn(&pieces, &unchecked, operands)
}

/// `pieces` sewn into one within `reach`, the pieces `beside` them unsewn; refused where the
/// result does not hold each of their faces once.
fn sewn(pieces: Vec<Marked>, beside: &[Marked], operands: &[&Body], reach: f64) -> Result<Body> {
    let count = pieces.iter().chain(beside).map(|((_, faces), _)| faces.len()).sum::<usize>();
    let (pieces, unchecked): (Vec<Piece>, Vec<Vec<usize>>) = pieces.into_iter().unzip();
    let out = if beside.is_empty() {
        sheet_of_split(pieces, &unchecked, operands, reach)?.0
    } else {
        let (piece, unchecked, _) = sewn_split(pieces, &unchecked, reach)?;
        let mut all = vec![(piece, unchecked)];
        all.extend_from_slice(beside);
        unsewn(all, operands)?
    };
    let faces: BTreeSet<usize> = origins(&out)?.into_iter().collect();
    if out.face_count() != count || faces.len() != count {
        return Err(KernelError::Failed("the sewn sheet does not hold every face once".into()));
    }
    Ok(out)
}

/// The face of the matched body each face of `out` is, by its history.
pub(crate) fn origins(out: &Body) -> Result<Vec<usize>> {
    let lost = || KernelError::Failed("match: the sheet's faces can't be told apart".into());
    out.history()
        .ok_or_else(lost)?
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face }] => Some(*face),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(lost)
}

/// A face that is no longer joined to the rebuilt one all along the edges they shared.
struct Left {
    /// The edges of the result that lie on such a shared edge, or are not shown to lie off them, and
    /// that the rebuilt face does not use.
    edges: Vec<usize>,
    /// Whether one of them is known to lie on a shared edge.
    sure: bool,
}

/// The faces of `near` of `body` (those that shared an edge with its face `face`) that are no longer
/// joined to it all along the edges they shared, or are not shown to be. `out`'s faces are `body`'s
/// faces `origins`. An unjoined part of a shared edge is always an edge of its own in the sewn sheet
/// (the sewing splits edges where the other ends), mostly the very edge it was; how an edge runs
/// against the shared ones is told by [`runs_on`], within the distance the sheet was sewn at.
fn parted(body: &Body, face: usize, near: &BTreeSet<usize>, out: &Body, origins: &[usize], reach: f64) -> Result<BTreeMap<usize, Left>> {
    let r = body.record();
    let o = out.record();
    let tol = sewing_tolerance(r, reach);
    let mut open: BTreeMap<usize, Left> = BTreeMap::new();
    for (i, e) in o.edges.iter().enumerate() {
        let of: BTreeSet<usize> = e.uses.iter().filter_map(|u| origins.get(u.face as usize).copied()).collect();
        if of.contains(&face) {
            continue;
        }
        for &g in of.intersection(near) {
            let on = runs_on(body, &shared_edges(r, face, g), e, tol)?;
            if on != RunsOn::Off {
                let left = open.entry(g).or_insert(Left { edges: Vec::new(), sure: false });
                left.edges.push(i);
                left.sure |= on == RunsOn::On;
            }
        }
    }
    Ok(open)
}

#[cfg(test)]
#[path = "match_sheet_tests.rs"]
mod tests;
