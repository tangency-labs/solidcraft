//! Finds a blend, or an edge beside one, by a name saved before a side of the blend's edge was in
//! pieces.
//!
//! A blend is named after the two faces its edge lies between (`F5:blend(A|B)`). When another face
//! has the name of one of them since, as a round that now takes a corner too gives the corner its
//! name (#45384), the faces around the two tell them apart, also inside the blend's name:
//! `F5:blend(A#[…]|B)` or `F5:blend(A|B#[…])`. The sides stand in the order of their text, so
//! either can be the one in pieces.
//!
//! This is asked last, once no body has a face or an edge by the saved name: a name that finds
//! something without it, a copy of the body say, finds the same as before.

use crate::history_names::{Match, Names, matches_read};
use crate::name_lookup::{EdgeHit, FaceHit, face_distance, pick_reach};
use crate::persistent_name::{Base, EdgeName, FaceName, Rounds, Suffix};
use crate::{Feature, ModelBody, ModelState, naming};
use cad_values::Vec3;

/// Whether `now` is the face `saved` names but for pieces told apart since: of the face itself, or of
/// the sides of the edge it rounds, at any depth.
fn same_but_for_pieces(now: &FaceName, saved: &FaceName) -> bool {
    let since = now.suffixes.strip_prefix(saved.suffixes.as_slice());
    if !since.is_some_and(|since| since.iter().all(|s| matches!(s, Suffix::Piece(_) | Suffix::Numbered(_)))) {
        return false;
    }
    match (&now.base, &saved.base) {
        (Base::Blend { feature: f, rounds: Rounds::Edge(now) }, Base::Blend { feature: g, rounds: Rounds::Edge(saved) }) => {
            f == g
                && now.tie == saved.tie
                && now.faces.len() == saved.faces.len()
                && now.faces.iter().zip(&saved.faces).all(|(now, saved)| same_but_for_pieces(now, saved))
        }
        (now, saved) => now == saved,
    }
}

/// The faces of `names` that the blend `saved` can be now. More than one where a blend was made on
/// each piece of the side: the name doesn't say which of them it meant.
pub(crate) fn blends(names: &Names, saved: &FaceName) -> Vec<usize> {
    let Base::Blend { feature, rounds: Rounds::Edge(_) } = &saved.base else { return Vec::new() };
    let made = format!("F{}:blend", feature.0);
    let is_it = |now: &str| now.starts_with(&made) && FaceName::parse(now).is_ok_and(|now| same_but_for_pieces(&now, saved));
    names.faces.iter().enumerate().filter_map(|(i, now)| is_it(now).then_some(i)).collect()
}

/// A name fits more than one face or edge of a body and doesn't say which, or the body has both faces
/// of an edge by their names, and what the lookup by name says of it stands.
struct Undecided;

/// The faces of `names` that a side `saved` of an edge's name can be: those that answer to it, else
/// the one blend it can be now. And whether it is that blend.
fn sides(names: &Names, saved: &FaceName) -> Result<(Vec<usize>, bool), Undecided> {
    let text = saved.to_string();
    let answers = |f: &usize| matches!(matches_read(names, *f, &text, Some(saved)), Some(Match::Exact | Match::Piece));
    let found: Vec<usize> = (0..names.faces.len()).filter(answers).collect();
    if !found.is_empty() {
        return Ok((found, false));
    }
    let found = blends(names, saved);
    if found.len() > 1 { Err(Undecided) } else { Ok((found, true)) }
}

/// The edge of `b` between the two faces the edge name `saved` holds, and whether `near` lies on it.
/// One of several between them only for a name that was one of several (`~2`), by `near` alone.
fn edge_on(b: &ModelBody, saved: &EdgeName, near: Vec3) -> Result<Option<(usize, bool)>, Undecided> {
    let [x, y] = saved.faces.as_slice() else { return Ok(None) };
    if b.body.is_mesh() || ![x, y].iter().any(|side| matches!(side.base, Base::Blend { .. })) {
        return Ok(None);
    }
    let names = naming::names(b);
    let ((x, x_since), (y, y_since)) = (sides(&names, x)?, sides(&names, y)?);
    if !x_since && !y_since {
        return Err(Undecided);
    }
    let topology = b.body.topology();
    let between = |edge: &usize| {
        topology.edge_face_pair(*edge).is_some_and(|pair| {
            let [p, q] = pair.map(|f| f as usize);
            (x.contains(&p) && y.contains(&q)) || (x.contains(&q) && y.contains(&p))
        })
    };
    let holds = |edge: usize| solidcraft_kernel::edge_distance(&b.body, edge, near).ok().flatten().is_some_and(|d| d <= pick_reach(b));
    let edges = (0..topology.edge_count()).filter(between).map(|edge| (edge, holds(edge)));
    let mut edges = edges.filter(|(_, on_point)| *on_point || saved.tie.is_none());
    let first = edges.next();
    if edges.next().is_some() { Err(Undecided) } else { Ok(first) }
}

/// The edge that `name`, saved at `near`, is now on one of `bodies` (each with its index), none of
/// which has an edge by that name: on the one body with such an edge, or of several the one whose
/// edge `near` lies on. `None` where a body can't say which edge it is.
pub(crate) fn edge<'a>(bodies: impl Iterator<Item = (usize, &'a ModelBody)>, name: &str, near: Vec3) -> Option<(usize, EdgeHit)> {
    let saved = EdgeName::parse(name).ok()?;
    let mut found = Vec::new();
    for (i, b) in bodies {
        let Some((edge, on_point)) = edge_on(b, &saved, near).ok()? else { continue };
        let point = if on_point { near } else { solidcraft_kernel::edge_middle(&b.body, edge).ok()?? };
        found.push((i, EdgeHit { edge, point, verified: false, on_point }));
    }
    the_one(found, |hit| hit.on_point)
}

/// Where blend `f` finds its edge `i`, picked at `near`, when no body has the edge by its saved name:
/// the body of `st` (only `body`, when the blend names one) and the edge on it, as evaluating the
/// blend finds them. An edit dialog shows that edge, not the one nearest to a pick that is off it now.
pub fn blend_edge_split_since(st: &ModelState, f: &Feature, body: Option<&str>, i: usize, near: Vec3) -> Option<(usize, EdgeHit)> {
    let name = crate::trusted_edge_name(f, i, near)?;
    edge(st.bodies.iter().enumerate().filter(|(_, b)| body.is_none_or(|own| b.name == own)), name, near)
}

/// The blend that `name`, saved at `near`, is now on a body of `st`, none of which has a face by that
/// name: chosen as [`edge`] chooses.
pub(crate) fn face(st: &ModelState, name: &str, near: Vec3) -> Option<FaceHit> {
    let saved = FaceName::parse(name).ok()?;
    let mut found = Vec::new();
    for (body, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let face = match *blends(&naming::names(b), &saved).as_slice() {
            [] => continue,
            [face] => face,
            _ => return None,
        };
        let on_point = face_distance(b, face, near).is_some_and(|d| d <= pick_reach(b));
        let point = b.body.closest_to_point(&[face], &[], near.into()).ok().flatten()?.to.into();
        found.push((body, FaceHit { body, face, point, verified: false, on_point }));
    }
    the_one(found, |hit| hit.on_point).map(|(_, hit)| hit)
}

/// The only one of `found`, or the only one `on_point`.
fn the_one<T>(found: Vec<(usize, T)>, on_point: impl Fn(&T) -> bool) -> Option<(usize, T)> {
    let several = found.len() > 1;
    let mut left = found.into_iter().filter(|(_, hit)| !several || on_point(hit));
    left.next().filter(|_| left.next().is_none())
}
