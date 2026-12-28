//! A fillet's picks whose edge or face a later feature cut in pieces (a rathole, a groove across the
//! plate, a web cut in two, a split face): the weld goes on over every piece (hunts 28, 38), as if each
//! had been picked. The picks keep the name of the whole, so the one joint is back when the cut is gone.
//! Any other weld goes on so over a flat face split with no metal taken ([`split`], w535).

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use super::{TOUCH, inside, kept, locate_on, nearest_on, saved_point_on};
use crate::ModelBody;
use crate::name_lookup::{edge_pieces, face_pieces};
use crate::weld::WeldPick;
use crate::weld_build::one_in_pieces;
use crate::weld_joints::faces_in_corner;

/// How far inside a piece its pick is set, clear of the edge the piece was cut at.
pub(super) const CLEAR: f64 = 10.0 * TOUCH;

/// Whether `a` and `b` are picks of one edge or one face as it was named whole: its pieces.
fn one_name(a: &WeldPick, b: &WeldPick) -> bool {
    a.name.is_some() && a.name == b.name && a.edge.is_some() == b.edge.is_some()
}

/// A place on face `index` of the part `b` among `parts` beside each length that a later cut has left of the edge the fillet's
/// click `pick` was welded along ([`crate::weld::FromEdges::on`]): a rathole at a web's foot leaves the web's side in one piece,
/// and one click there now means one length (W501). None where there are not several at the joint clicked; a click made after
/// the cut names its own length.
fn on_feet(pick: &WeldPick, (b, index): (usize, usize), parts: &[&ModelBody]) -> Vec<Vec3> {
    let foot = pick.face.and(pick.from_edges.as_ref()).and_then(|from| from.on.as_deref());
    let (Some(part), Some(foot)) = (parts.get(b), foot) else { return Vec::new() };
    let own = solidcraft_kernel::face_edge_indices(&part.body, index);
    let left: Vec<(usize, usize)> = edge_pieces(part, foot).into_iter().filter(|edge| own.contains(edge)).map(|edge| (b, edge)).collect();
    if left.len() < 2 {
        return Vec::new();
    }
    let as_edge = WeldPick { edge: pick.face, face: None, ..pick.clone() };
    let place = |(_, edge): (usize, usize)| {
        let middle = solidcraft_kernel::edge_middle(&part.body, edge).ok().flatten()?;
        let own = kept::own_place(part, (true, edge), middle, pick.from_edges.as_ref(), parts).ok().flatten();
        kept::in_from(part, edge, index, own.unwrap_or(middle))
    };
    let places: Vec<Vec3> = kept::at_own_joint(&left, &as_edge, parts).into_iter().filter_map(place).collect();
    if places.len() > 1 { places } else { Vec::new() }
}

/// A fillet's `picks` on `parts` as they are now: a pick whose edge or face is cut in pieces is a pick on
/// each, already found (`true`), and so is one on a face whose foot is ([`on_feet`]); any other is still to be found by its
/// name. A face's pieces are those in a corner with another picked face: the far side of a slot beside the web is no joint.
pub(super) fn spread(picks: Vec<WeldPick>, parts: &[&ModelBody]) -> Vec<(WeldPick, bool)> {
    let here = |p: &WeldPick| parts.iter().any(|b| Some(b.name.as_str()) == p.body.as_deref());
    let mut asked: Vec<WeldPick> = Vec::with_capacity(picks.len());
    for pick in picks {
        // a piece in a body of its own, one body with the first again
        if here(&pick) || !asked.iter().any(|p| one_name(p, &pick) && here(p)) {
            asked.push(pick);
        }
    }
    let cut: Vec<Vec<(usize, usize)>> = asked.iter().map(|p| cut_up(p, parts)).collect();
    let mut out: Vec<(WeldPick, bool)> = Vec::with_capacity(asked.len());
    for (k, (pick, all)) in asked.iter().zip(&cut).enumerate() {
        // (those at the joint clicked, not at the next one along the part: W660)
        let mut pieces = kept::at_own_joint(all, pick, parts);
        if pieces.is_empty() && !all.is_empty() {
            out.push((pick.clone(), false));
            continue;
        }
        if pick.face.is_some() && !pieces.is_empty() {
            let others: Vec<(usize, usize)> = asked
                .iter()
                .zip(&cut)
                .filter(|(p, _)| p.face.is_some() && !one_name(p, pick))
                .flat_map(|(p, pieces)| if pieces.is_empty() { whole(p, parts).into_iter().collect() } else { pieces.clone() })
                .collect();
            // (a face picked alone names its joint by itself)
            if !others.is_empty() {
                let of = |(b, face): (usize, usize)| parts.get(b).map(|part| (&part.body, face));
                pieces.retain(|&p| others.iter().any(|&o| of(p).zip(of(o)).is_some_and(|(p, o)| faces_in_corner([p, o]))));
            }
        }
        if all.is_empty()
            && let Some(one) = whole(pick, parts).filter(|&one| !on_feet(pick, one, parts).is_empty())
        {
            pieces.push(one);
        }
        if pieces.is_empty() {
            // a face in one piece again: picked once (a fillet's two faces are read as two)
            let before = k.checked_sub(1).and_then(|k| asked.get(k));
            let again = all.is_empty() && pick.face.is_some() && before.is_some_and(|p| one_name(p, pick) && p.body == pick.body);
            // (or a piece in a body of its own, found with the first)
            let had = out.iter().any(|(p, found)| *found && one_name(p, pick) && p.body == pick.body);
            if !again && !had {
                out.push((pick.clone(), false));
            }
            continue;
        }
        for (b, index) in pieces {
            let Some(part) = parts.get(b) else { continue };
            if out.iter().any(|(p, _)| one_name(p, pick) && p.body.as_deref() == Some(part.name.as_str()) && p.index == Some(index)) {
                continue;
            }
            let feet = on_feet(pick, (b, index), parts);
            if !feet.is_empty() {
                let on = |p: Vec3| WeldPick { face: Some([p.x, p.y, p.z]), body: Some(part.name.clone()), index: Some(index), ..pick.clone() };
                out.extend(feet.into_iter().map(|p| (on(p), true)));
                continue;
            }
            // the place clicked on this piece, else one of its own
            let clicked = asked.iter().filter(|p| one_name(p, pick)).find(|p| saved_point_on(part, p, index)).map(|p| (p.edge, p.face));
            let set = |p: Vec3| Some([p.x, p.y, p.z]);
            let at = clicked.or_else(|| match (pick.edge, pick.face) {
                (Some(_), _) => solidcraft_kernel::edge_middle(&part.body, index).ok().flatten().map(|p| (set(p), None)),
                (None, Some(at)) => on_piece(part, index, Vec3::from(at)).map(|p| (None, set(p))),
                (None, None) => None,
            });
            let Some((edge, face)) = at else { continue };
            // (at the part it was clicked at, where this piece runs on over another one too: W660b)
            let own = |p: [f64; 3]| kept::own_place(part, (pick.edge.is_some(), index), Vec3::from(p), pick.from_edges.as_ref(), parts);
            let own = edge.or(face).and_then(|p| own(p).ok().flatten()).and_then(set);
            let (edge, face) = (edge.map(|p| own.unwrap_or(p)), face.map(|p| own.unwrap_or(p)));
            out.push((WeldPick { edge, face, body: Some(part.name.clone()), index: Some(index), ..pick.clone() }, true));
        }
    }
    out
}

/// The picks of any other weld on `parts` as they are now: a pick whose edge or face a later feature split,
/// no metal taken, is a pick on each piece, already found (`true`), the piece clicked first; the builder joins
/// them again ([`one_in_pieces`]). With `single`, on the piece clicked alone. Any other pick, one whose pieces
/// stand apart too, is still to be found by its name.
pub(super) fn split(picks: Vec<WeldPick>, parts: &[&ModelBody], single: bool) -> Vec<(WeldPick, bool)> {
    let mut out: Vec<(WeldPick, bool)> = Vec::with_capacity(picks.len());
    for (k, pick) in picks.iter().enumerate() {
        // another piece of one picked before
        if picks.iter().take(k).any(|p| one_name(p, pick) && p.body == pick.body && p.index != pick.index) {
            continue;
        }
        let Some((part, pieces)) = split_in(pick, parts) else {
            out.push((pick.clone(), false));
            continue;
        };
        for index in pieces.into_iter().take(if single { 1 } else { usize::MAX }) {
            // the place clicked on this piece, else its middle
            let clicked = picks.iter().filter(|p| one_name(p, pick)).find(|p| saved_point_on(part, p, index)).map(|p| (p.edge, p.face));
            let set = |p: Vec3| Some([p.x, p.y, p.z]);
            let (edge, face) = clicked.unwrap_or_else(|| match pick.edge {
                Some(_) => (solidcraft_kernel::edge_middle(&part.body, index).ok().flatten().and_then(set).or(pick.edge), None),
                None => (None, inside(part, index).and_then(set).or(pick.face)),
            });
            out.push((WeldPick { edge, face, index: Some(index), ..pick.clone() }, true));
        }
    }
    out
}

/// The part `pick` is on and the pieces its edge or face is split in there, no metal taken, the nearest to
/// its point first. `None` for any other pick.
fn split_in<'a>(pick: &WeldPick, parts: &[&'a ModelBody]) -> Option<(&'a ModelBody, Vec<usize>)> {
    let (None, Some(name), Some(on)) = (pick.point, pick.name.as_deref(), pick.body.as_deref()) else { return None };
    let part = parts.iter().copied().find(|b| b.name == on && !b.body.is_mesh())?;
    if pick.edge.is_none() {
        let near = pick.face.map_or(Vec3::ZERO, Vec3::from);
        return Some((part, split_face(part, name, near)?));
    }
    let mut pieces = edge_pieces(part, name);
    if !one_in_pieces(&part.body, &pieces, true) {
        return None;
    }
    let at = Vec3::from(pick.edge?);
    let far = |e: usize| match solidcraft_kernel::point_closest(at, &part.body, solidcraft_kernel::Members::Edges(&[e])) {
        Ok(Some(near)) => near.distance,
        _ => f64::INFINITY,
    };
    pieces.sort_by(|a, b| far(*a).total_cmp(&far(*b)));
    Some((part, pieces))
}

/// The pieces of `part` its flat face named `name` is split in, no metal taken, the nearest to `at` first.
/// `None` for any other face, one whose pieces stand apart too.
pub(super) fn split_face(part: &ModelBody, name: &str, at: Vec3) -> Option<Vec<usize>> {
    let mut pieces = face_pieces(part, name);
    if !one_in_pieces(&part.body, &pieces, false) {
        return None;
    }
    let far = |f: usize| nearest_on(part, f, at).map_or(f64::INFINITY, |p| p.dist(at));
    pieces.sort_by(|a, b| far(*a).total_cmp(&far(*b)));
    Some(pieces)
}

/// The pieces `pick`'s edge or face is in now, by part and index: those on its part, and on the bodies a
/// cut has made of that part since. Empty where it is whole, or in one piece on its own part, or gone.
// shortcut: a face wholly on a body cut off its part stays lost; upgrade to follow it there when a design
// asks for it (the pick must then find its way back when the cut is gone)
fn cut_up(pick: &WeldPick, parts: &[&ModelBody]) -> Vec<(usize, usize)> {
    let (None, Some(name), Some(on)) = (pick.point, pick.name.as_deref(), pick.body.as_deref()) else { return Vec::new() };
    let Some((root, part)) = parts.iter().enumerate().find(|(_, b)| b.name == on && !b.body.is_mesh()) else { return Vec::new() };
    let read = |b: &ModelBody| if pick.edge.is_some() { edge_pieces(b, name) } else { face_pieces(b, name) };
    let mut found: Vec<(usize, usize)> = read(part).into_iter().map(|i| (root, i)).collect();
    if found.is_empty() {
        return found;
    }
    let mut family = vec![root];
    let mut next = 0;
    while let Some(from) = family.get(next).and_then(|&i| parts.get(i)) {
        for (i, b) in parts.iter().enumerate() {
            if !family.contains(&i) && !b.body.is_mesh() && b.split_from.as_deref() == Some(from.name.as_str()) {
                family.push(i);
                found.extend(read(b).into_iter().map(|piece| (i, piece)));
            }
        }
        next += 1;
    }
    if found.len() > 1 { found } else { Vec::new() }
}

/// The face `pick` names, in one piece.
fn whole(pick: &WeldPick, parts: &[&ModelBody]) -> Option<(usize, usize)> {
    let (i, part) = parts.iter().enumerate().find(|(_, b)| Some(b.name.as_str()) == pick.body.as_deref())?;
    let by_name = pick.name.as_deref().map(|name| locate_on(part, name, pick.face.map_or(Vec3::ZERO, Vec3::from)));
    match by_name {
        Some(hit) => hit.map(|hit| (i, hit.face)),
        None => pick.index.map(|face| (i, face)),
    }
}

/// A point on face `face` of `part` near `at`, clear of its edges: as far up a web or out on a plate as the
/// click was, so a face picked alone still finds the joint beside it.
pub(super) fn on_piece(part: &ModelBody, face: usize, at: Vec3) -> Option<Vec3> {
    let (edge, middle) = (nearest_on(part, face, at)?, inside(part, face)?);
    let far = edge.dist(middle);
    if far <= CLEAR { Some(middle) } else { nearest_on(part, face, edge + (middle - edge) * (CLEAR / far)) }
}
