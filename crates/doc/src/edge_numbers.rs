//! The numbers of a blend's picked edges, by how many pieces there are (#45115).
//!
//! Pieces of a face that nothing else tells apart are numbered by where they lie (`F1:+z#2`). An
//! earlier cut that leaves one more or one less shifts the numbers, and a saved `F1:+z#2` is then
//! another piece. While the part fills the same box as when the edge was picked, the picked point
//! says which piece is meant ([`crate::name_lookup::retied_edge`]). That is when the number the piece
//! has among as many pieces is kept beside the saved name ([`EdgeNumbers`]): after a size change, when
//! only names decide, the blend goes by the number for the pieces there are then.
//!
//! The saved name and point stay as they are. Nothing is kept where the numbers go by what the
//! pieces came from, as those of a stitched Patch do (#45098): such a number goes with its piece. Nor
//! where there are as many pieces as when the point was last looked at: none came or went, so they
//! moved, and the blend says that name and place disagree. A design saved before this has no count of
//! its pieces; it gets one as it opens, where name and place agree.

use cad_values::Vec3;

use crate::name_lookup::{exact_edge_through, split_top_level_bars};
use crate::piece_names::{has_tie_number, strip_edge_number};
use crate::{Document, Feature, FeatureKind, ModelBody, ModelState, naming};

/// The numbers one picked edge of a blend has had.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EdgeNumbers {
    /// The pick these are for: its point and its saved name. Picked anew, it has others.
    pub at: Vec3,
    pub name: String,
    /// How many pieces each face of the edge was in when the point last said which one it is on, the
    /// least first.
    pub pieces: Vec<u32>,
    /// Its name among numbers of pieces where it isn't the saved one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<NumberedAmong>,
}

/// The name an edge has while its faces are in this many pieces.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NumberedAmong {
    pub pieces: Vec<u32>,
    pub name: String,
}

impl EdgeNumbers {
    /// The numbers with each name as `named` gives it, as on a copy of the blend; `None` where it
    /// gives none.
    pub(crate) fn renamed(self, named: impl Fn(&str) -> Option<String>) -> Option<EdgeNumbers> {
        let name = named(&self.name)?;
        let others = self.others.into_iter().filter_map(|other| Some(NumberedAmong { name: named(&other.name)?, ..other })).collect();
        Some(EdgeNumbers { name, others, ..self })
    }
}

/// The picked edges of a blend that keeps such numbers.
fn picked_edges(f: &Feature) -> Option<&[crate::Position]> {
    match &f.kind {
        FeatureKind::Fillet { edges, .. } | FeatureKind::Chamfer { edges, .. } => Some(edges.as_slice()),
        _ => None,
    }
}

/// Face name `face` without the number that tells it apart from other pieces.
fn unnumbered(face: &str) -> &str {
    match face.rfind('#') {
        Some(i) if has_tie_number(face) => face.get(..i).unwrap_or(face),
        _ => face,
    }
}

/// The faces of edge name `name`, each without its number.
fn faces_of(name: &str) -> Vec<&str> {
    split_top_level_bars(strip_edge_number(name)).into_iter().map(unnumbered).collect()
}

/// Whether edge names `a` and `b` differ at most in the numbers of their faces.
fn alike(a: &str, b: &str) -> bool {
    a.get(strip_edge_number(a).len()..) == b.get(strip_edge_number(b).len()..) && faces_of(a) == faces_of(b)
}

/// How many pieces each face of edge name `name` is in on the bodies of `st`, all of them: the
/// pieces of a body that a cut parted are numbered together. The least first: a copy's name can have
/// the faces the other way round.
fn pieces_now(st: &ModelState, name: &str) -> Vec<u32> {
    let bodies: Vec<_> = st.bodies.iter().filter(|b| !b.body.is_mesh()).map(naming::names).collect();
    let count = |face: &str| bodies.iter().flat_map(|names| names.faces.iter()).filter(|n| unnumbered(n) == face).count();
    let mut pieces: Vec<u32> = faces_of(name).into_iter().map(|face| u32::try_from(count(face)).unwrap_or(u32::MAX)).collect();
    pieces.sort_unstable();
    pieces
}

/// The numbers `f` keeps for its edge `i`, picked at `p`.
fn kept(f: &Feature, i: usize, p: Vec3) -> Option<&EdgeNumbers> {
    let name = f.edge_names.get(i)?;
    f.edge_numbers.iter().find(|kept| kept.at == p && kept.name == *name)
}

/// The names the edges of blend `f` have among the pieces there are in `st`, the model before it: an
/// edit dialog finds the edges by them, as evaluating the blend does. `None` where those are the saved
/// ones. A name no edge has any more stands for nothing: the saved one is looked up then, as ever.
pub fn blend_names_now(st: &ModelState, f: &Feature) -> Option<Vec<String>> {
    if f.edge_numbers.is_empty() {
        return None;
    }
    let mut now: Option<Vec<String>> = None;
    for (i, p) in picked_edges(f)?.iter().enumerate() {
        let Some(kept) = kept(f, i, p.0).filter(|kept| !kept.others.is_empty()) else { continue };
        let pieces = pieces_now(st, &kept.name);
        let Some(other) = kept.others.iter().find(|other| other.pieces == pieces) else { continue };
        if !st.bodies.iter().any(|b| !b.body.is_mesh() && naming::edge_name_index(b).by_name.contains_key(&other.name)) {
            continue;
        }
        if let Some(name) = now.get_or_insert_with(|| f.edge_names.clone()).get_mut(i) {
            name.clone_from(&other.name);
        }
    }
    now
}

/// Blend `f` with those names.
pub(crate) fn named_now(st: &ModelState, f: &Feature) -> Option<Feature> {
    blend_names_now(st, f).map(|edge_names| Feature { edge_names, ..f.clone() })
}

/// The name now of the edge of `st` that `p`, picked on the edge called `saved`, lies on: where the
/// body is as it was picked on, and the names differ at most in numbers given by place.
fn name_at_pick(doc: &Document, st: &ModelState, f: &Feature, i: usize, p: Vec3, saved: &str) -> Option<String> {
    let on = |b: &ModelBody| -> Option<String> {
        let edge = exact_edge_through(b, p)?;
        let names = naming::edge_name_index(b);
        let now = names.names.get(edge).filter(|now| alike(now, saved))?;
        let faces = naming::names(b);
        let by_place = |k: usize| !faces.verified(k) || !faces.faces.get(k).is_some_and(|n| has_tie_number(n));
        b.body.topology().edge_faces(edge).into_iter().all(by_place).then(|| now.clone())
    };
    let mut found =
        st.bodies.iter().filter(|b| !b.body.is_mesh() && crate::eval::as_picked_on(b, f, i) == Some(true)).filter_map(|b| Some((b, on(b)?)));
    let (b, name) = found.next()?;
    (found.next().is_none() && !crate::eval::bodies_placed_before(doc, f, b)).then_some(name)
}

/// Whether `f` is a blend that may have numbers to keep: one of its edges has a number in its name.
pub fn may_number_edges(f: &Feature) -> bool {
    picked_edges(f).is_some() && (!f.edge_numbers.is_empty() || f.edge_names.iter().any(|n| n.contains('#')))
}

/// The numbers blend `f` keeps from now on, `st` being the model before it. `None` where they are the
/// ones it has.
pub fn edge_numbers_to_keep(doc: &Document, st: &ModelState, f: &Feature) -> Option<Vec<EdgeNumbers>> {
    let edges = picked_edges(f).filter(|_| may_number_edges(f))?;
    let mut keep: Vec<EdgeNumbers> = Vec::new();
    for (i, p) in edges.iter().enumerate() {
        let Some(saved) = crate::trusted_edge_name(f, i, p.0).filter(|n| faces_of(n) != split_top_level_bars(strip_edge_number(n))) else {
            continue;
        };
        let mut numbers = kept(f, i, p.0).cloned();
        if let Some(now) = name_at_pick(doc, st, f, i, p.0, saved) {
            let pieces = pieces_now(st, saved);
            match &mut numbers {
                // Pieces came or went: what was kept for as many as there are now is over.
                Some(numbers) if numbers.pieces != pieces => {
                    numbers.others.retain(|other| other.pieces != pieces);
                    if now != saved {
                        numbers.others.push(NumberedAmong { pieces: pieces.clone(), name: now });
                    }
                    numbers.pieces = pieces;
                }
                // As many as before, moved so that the saved name is right again.
                Some(numbers) if now == saved => numbers.others.retain(|other| other.pieces != pieces),
                None if now == saved => numbers = Some(EdgeNumbers { at: p.0, name: saved.to_string(), pieces, others: Vec::new() }),
                _ => {}
            }
        }
        keep.extend(numbers.filter(|numbers| !keep.contains(numbers)));
    }
    (keep != f.edge_numbers).then_some(keep)
}
