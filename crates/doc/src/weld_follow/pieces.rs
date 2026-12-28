//! A weld's picks whose edge or face a later feature split with no metal taken: any weld but a fillet goes on
//! over every piece ([`split`], w535), as if each had been picked. The picks keep the name of the whole, so the
//! one joint is back when the split is gone.

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use super::{TOUCH, inside, nearest_on, saved_point_on};
use crate::ModelBody;
use crate::name_lookup::{edge_pieces, face_pieces};
use crate::weld::WeldPick;
use crate::weld_build::one_in_pieces;

/// How far inside a piece its pick is set, clear of the edge the piece was cut at.
pub(super) const CLEAR: f64 = 10.0 * TOUCH;

/// Whether `a` and `b` are picks of one edge or one face as it was named whole: its pieces.
fn one_name(a: &WeldPick, b: &WeldPick) -> bool {
    a.name.is_some() && a.name == b.name && a.edge.is_some() == b.edge.is_some()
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

/// A point on face `face` of `part` near `at`, clear of its edges: as far up a web or out on a plate as the
/// click was, so a face picked alone still finds the joint beside it.
pub(super) fn on_piece(part: &ModelBody, face: usize, at: Vec3) -> Option<Vec3> {
    let (edge, middle) = (nearest_on(part, face, at)?, inside(part, face)?);
    let far = edge.dist(middle);
    if far <= CLEAR { Some(middle) } else { nearest_on(part, face, edge + (middle - edge) * (CLEAR / far)) }
}
