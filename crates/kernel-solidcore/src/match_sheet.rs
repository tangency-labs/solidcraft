//! A face a match rebuilt, put back among the other faces of its sheet (#36287).
//!
//! A match replaces one face of a surface body and leaves the others alone: each stays the face
//! it was, and every edge the rebuilt face shared with one of them is shared again wherever the
//! rebuilt face's boundary still runs along it. Where it does not (the matched edge itself was
//! shared, a side the match rebuilds has left the edge or got shorter than it), the other face
//! stays where it is with a free edge there, and a note says so. Nothing is refused for it: such
//! a match built before, with the other faces lost.

use std::collections::BTreeSet;

use solidcore_record::brep as b;

use crate::body::Body;
use crate::history::{Change, FaceOrigin};
use crate::matchsurf::{reason, stops};
use crate::surface_extend::{Piece, connected_faces, crossed_face, kept_piece, neighbours, shared_edges};
use crate::surfaces::{Parts, sewing_tolerance, sewn_split, sheet_of, sheet_of_split};
use crate::{KernelError, Result};

/// `sheet` (one face, made from face `face` of `body` by a match to `target`; turned over when
/// `turn`) in the place of that face among the other faces of `body`, with what the user should
/// know of it. The faces its shared edges connected to it (its group, [`connected_faces`]) are
/// sewn to it as Surface Extend sews the faces beside one it grew: an edge of one that ends part
/// way along the other's is split there ([`sheet_of_split`]), so a side the match made longer or
/// shorter is joined along the part both run. They are sewn within twice the larger of the widest
/// tolerance of the edges the face shared (the match reads its kept side on the face's surface,
/// within the edge's tolerance of the edge itself) and the cut's tolerance, a millionth of the
/// sheet's size, which a hole or trim cut again is held to and the kept side keeps: through its
/// 33 stations a full circle of radius R, the longest arc a side can be, is (2π/32)⁴/384·R =
/// 3.9e-6·R off, under twice a millionth of the circle's box, 2.8·R across. The other groups shared
/// no edge with the face and are put beside it unsewn, as they were. Where the sewing is refused,
/// every piece is put side by side and a note gives the reason; only a stop, or pieces that make
/// no body at all, is an error.
///
/// The history is over `[body, target]`: the rebuilt face is the body's face, modified, and every
/// other one the face it was, kept.
pub(crate) fn put_back(body: &Body, target: &Body, face: usize, sheet: &Body, turn: bool) -> Result<(Body, Vec<String>)> {
    let r = body.record();
    let operands = [body, target];
    let made: Piece = (Parts::of(sheet.record(), &[(0, turn)])?.canonical()?.brep, vec![crate::record::from_face(0, face, Change::Modified)]);
    let mut own: Option<Piece> = None;
    let mut beside: Vec<Piece> = Vec::new();
    for group in connected_faces(r) {
        let rest: Vec<(usize, bool)> = group.iter().filter(|f| **f != face).map(|f| (*f, false)).collect();
        if rest.is_empty() {
            continue;
        }
        let piece = kept_piece(r, &rest)?;
        if group.contains(&face) {
            own = Some(piece);
        } else {
            beside.push(piece);
        }
    }
    let near = neighbours(r, face);
    let widest = near.iter().flat_map(|g| shared_edges(r, face, *g)).filter_map(|e| r.edges.get(e)).map(|e| e.tolerance).fold(0.0, f64::max);
    let reach = 2.0 * widest.max(crate::smlib_sweeps::curve_tolerance(sheet));
    let mut notes = Vec::new();
    let out = match own {
        None => sheet_of([vec![made], beside].concat(), false, &operands)?,
        Some(own) => match sewn(vec![made.clone(), own.clone()], &beside, &operands, reach) {
            Ok(out) => out,
            Err(e) if stops(&e) => return Err(e),
            Err(e) => {
                notes.push(format!(
                    "the rebuilt face could not be joined to the faces next to it ({}): they stay in the body, apart from it",
                    reason(&e)
                ));
                sheet_of([vec![made, own], beside].concat(), false, &operands)?
            }
        },
    };
    let Ok(origins) = origins(&out) else {
        notes.push("whether the faces next to the rebuilt face are still joined to it could not be checked".into());
        return Ok((out, notes));
    };
    if notes.is_empty() {
        match parted(body, face, &near, &out, &origins, reach) {
            Ok(0) => {}
            Ok(1) => {
                notes.push("the match moved the rebuilt face off its edge with a face next to it: that face stays in the body, open there".into())
            }
            Ok(n) => {
                notes.push(format!(
                    "the match moved the rebuilt face off its edges with {n} faces next to it: those faces stay in the body, open there"
                ));
            }
            Err(e) if stops(&e) => return Err(e),
            Err(e) => notes.push(format!("whether the faces next to the rebuilt face are still joined to it could not be checked ({})", reason(&e))),
        }
    }
    // A face the rebuilt one is newly sewn to (one its longer side now runs along) meets it there.
    let sewn_now: Vec<usize> = beside_in(out.record(), &origins, face).difference(&near).copied().collect();
    match crossed_face(body, r, face, sheet, &sewn_now) {
        Ok(None) => {}
        Ok(Some(_)) => notes.push("the rebuilt face crosses or ends on another face of the body".into()),
        Err(e) if stops(&e) => return Err(e),
        Err(e) => notes.push(format!("whether the rebuilt face crosses the body's other faces could not be checked ({})", reason(&e))),
    }
    Ok((out, notes))
}

/// `pieces` sewn into one within `reach`, the pieces `beside` them unsewn; refused where the
/// result does not hold each of their faces once.
fn sewn(pieces: Vec<Piece>, beside: &[Piece], operands: &[&Body], reach: f64) -> Result<Body> {
    let count = pieces.iter().chain(beside).map(|(_, faces)| faces.len()).sum::<usize>();
    let out = if beside.is_empty() {
        sheet_of_split(pieces, operands, reach)?.0
    } else {
        let mut all = vec![sewn_split(pieces, reach)?.0];
        all.extend_from_slice(beside);
        sheet_of(all, false, operands)?
    };
    let faces: BTreeSet<usize> = origins(&out)?.into_iter().collect();
    if out.face_count() != count || faces.len() != count {
        return Err(KernelError::Failed("the sewn sheet does not hold every face once".into()));
    }
    Ok(out)
}

/// The face of the matched body each face of `out` is, by its history.
fn origins(out: &Body) -> Result<Vec<usize>> {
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

/// The faces of the matched body that share an edge with its face `face` in the result `out`
/// (whose faces are its faces `origins`).
fn beside_in(out: &b::Brep, origins: &[usize], face: usize) -> BTreeSet<usize> {
    let now = origins.iter().position(|f| *f == face);
    now.map(|now| neighbours(out, now)).unwrap_or_default().into_iter().filter_map(|f| origins.get(f).copied()).collect()
}

/// How many of the faces `near` of `body` (those that shared an edge with its face `face`) have
/// an edge of `out` that lies on such a shared edge and that the rebuilt face does not use: they
/// are no longer joined to it all along the edges they shared. `out`'s faces are `body`'s faces
/// `origins`. An unjoined part of a shared edge is always an edge of its own in the sewn sheet
/// (the sewing splits edges where the other ends), so this misses none; that an edge lies on a
/// shared one is solidcore's proof over its whole length, within the distance the sheet was
/// sewn at.
fn parted(body: &Body, face: usize, near: &BTreeSet<usize>, out: &Body, origins: &[usize], reach: f64) -> Result<usize> {
    let r = body.record();
    let o = out.record();
    let tol = sewing_tolerance(r, reach);
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("the surface has no solidcore form".into()))?;
    let (ops, order) = &*form;
    let mut open: BTreeSet<usize> = BTreeSet::new();
    for e in &o.edges {
        let of: BTreeSet<usize> = e.uses.iter().filter_map(|u| origins.get(u.face as usize).copied()).collect();
        if of.contains(&face) {
            continue;
        }
        for &g in of.intersection(near).filter(|g| !open.contains(*g)).collect::<Vec<_>>() {
            let shared = shared_edges(r, face, g);
            if ops.curve_on_edges(order, &shared, e.parameters(), e.interval, tol).map_err(|e| KernelError::Failed(e.to_string()))? {
                open.insert(g);
            }
        }
    }
    Ok(open.len())
}

#[cfg(test)]
#[path = "match_sheet_tests.rs"]
mod tests;
