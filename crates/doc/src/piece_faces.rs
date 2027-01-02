//! Which face of its body each piece of an Unstitch of a whole body comes from (#46046).
//!
//! Such an Unstitch makes a body of every face. Named by counting the pieces, the later ones move up
//! a name when a feature before it is switched off, and a later step that names a piece acts on
//! another one. `Feature::pieces_by_face` keeps, for every face a piece was made from, the name the
//! piece got: a piece has the name of its face, and a face that is not in the list makes a piece
//! with a name none of the others has. A piece whose face is gone is not there, and a step that
//! names it says so ([`why_gone`]).
//!
//! A face that has only a number of its own ([`tells_a_face`]) is counted among those alike, as every
//! piece was before.

use crate::history_names::Names;
use crate::{Document, Feature, FeatureKind, FeatureResult, ModelState};
use std::collections::{HashMap, HashSet};

/// The name of a face, and that of the body an Unstitch made of it.
pub type PieceOfFace = (String, String);

/// The body feature `f` takes apart, when it is an Unstitch of the whole of it.
fn whole_unstitch(f: &Feature) -> Option<&str> {
    match &f.kind {
        FeatureKind::Unstitch { body, faces, edges } if faces.is_empty() && edges.is_empty() => Some(body.as_ref()),
        _ => None,
    }
}

/// Whether the face name `name` of `doc` still means the same face when another face comes or goes. Not
/// so for a number: of a face among those its feature made (`F2:face:3`), of a piece among
/// pieces alike (`#2`) or in a converted mesh. The faces of an imported file keep their numbers, unless
/// the file is a linked one, which can change.
fn tells_a_face(doc: &Document, name: &str) -> bool {
    let of_a_file = |before: &str| {
        let digits = before.len() - before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (rest, id) = before.split_at(before.len() - digits);
        rest.ends_with('F')
            && id.parse().is_ok_and(|id: u64| {
                !doc.links.values().any(|link| link.feature == id)
                    && doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Import { .. }) && f.link_faces.is_empty())
            })
    };
    !name.is_empty()
        && !name.contains(":mesh:")
        && !name.split('#').skip(1).any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        && name.match_indices(":face:").all(|(at, _)| name.get(..at).is_some_and(of_a_file))
}

/// How many times each text comes in `names`.
fn counts<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
    let mut found = HashMap::new();
    for name in names {
        *found.entry(name).or_insert(0) += 1;
    }
    found
}

/// The names `list` has for the pieces made of `faces` (an index in `names` for each piece, in the
/// order they are made): `None` for a piece whose face is not in the list, or cannot be told from another.
fn listed<'l>(doc: &Document, list: &'l [PieceOfFace], names: &Names, faces: &[Option<usize>]) -> Vec<Option<&'l str>> {
    let own = |face: &Option<usize>| face.and_then(|i| names.faces.get(i)).map(String::as_str);
    let mut found: Vec<Option<&str>> = vec![None; faces.len()];
    let (told, counted): (Vec<&PieceOfFace>, Vec<&PieceOfFace>) = list.iter().partition(|(face, _)| tells_a_face(doc, face));
    // Those with only a number: counted among themselves.
    let numbered = faces.iter().enumerate().filter(|(_, face)| own(face).is_none_or(|name| !tells_a_face(doc, name))).map(|(k, _)| k);
    for (k, (_, body)) in numbered.zip(counted) {
        if let Some(slot) = found.get_mut(k) {
            *slot = Some(body);
        }
    }
    // Faces with one name are told apart by their order, while there are as many as there were.
    let (made, kept) = (counts(faces.iter().filter_map(own)), counts(told.iter().map(|(face, _)| face.as_str())));
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for (face, body) in &told {
        by_name.entry(face).or_default().push(body);
    }
    let mut next: HashMap<&str, usize> = HashMap::new();
    for (k, face) in faces.iter().enumerate() {
        let Some(name) = own(face).filter(|name| kept.contains_key(name) && made.get(name) == kept.get(name)) else { continue };
        let at = next.entry(name).or_insert(0);
        if let (Some(slot), Some(bodies)) = (found.get_mut(k), by_name.get(name)) {
            *slot = bodies.get(*at).copied();
        }
        *at += 1;
    }
    // A face that has another of its names now (a side drawn in several lines), where it alone has it.
    let missing: HashSet<&str> = kept.iter().filter(|(name, n)| **n == 1 && !made.contains_key(*name)).map(|(name, _)| *name).collect();
    if !missing.is_empty() {
        let mut answers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (k, face) in faces.iter().enumerate() {
            let Some((name, info)) = own(face).zip(face.and_then(|i| names.info.get(i))) else { continue };
            if found.get(k).is_some_and(Option::is_some) || !tells_a_face(doc, name) || crate::naming::strip_piece(name) != name {
                continue;
            }
            let earlier = info.earlier.iter().filter(|(_, alone)| **alone).map(|(name, _)| name);
            let other = info.synonyms.iter().chain(&info.former).chain(&info.lent).chain(earlier);
            for name in other.map(String::as_str).filter(|name| missing.contains(name)).collect::<HashSet<_>>() {
                answers.entry(name).or_default().push(k);
            }
        }
        for (name, at) in answers {
            if let [k] = at.as_slice()
                && let Some(slot) = found.get_mut(*k).filter(|slot| slot.is_none())
            {
                *slot = by_name.get(name).and_then(|bodies| bodies.first()).copied();
            }
        }
    }
    found
}

/// The names the pieces Unstitch `f` makes of `faces` of the body named by `names` have by the faces
/// they come from, in the order they are made. `None` when it counts its pieces.
pub(crate) fn piece_names(doc: &Document, st: &mut ModelState, f: &Feature, names: &Names, faces: &[Option<usize>]) -> Option<Vec<String>> {
    if f.pieces_by_face.is_empty() || whole_unstitch(f).is_none() {
        return None;
    }
    let found = listed(doc, &f.pieces_by_face, names, faces);
    // A `BodyN` counts as handed out, whether its piece is there or not.
    let number = |name: &String| name.strip_prefix("Body").filter(|_| crate::is_counted_body_name(name)).and_then(|d| d.parse::<usize>().ok());
    st.body_counter = f.pieces_by_face.iter().filter_map(|(_, body)| number(body)).fold(st.body_counter, usize::max);
    let bodies: HashSet<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    let kept: HashSet<&str> = f.pieces_by_face.iter().map(|(_, body)| body.as_str()).collect();
    // No new piece takes the name of a body a later feature makes, nor one that a step is still on.
    let used: Vec<_> = doc.features.iter().flat_map(|g| g.kind.input_bodies()).collect();
    let elsewhere: HashSet<&str> = (doc.features.iter().chain([f]))
        .flat_map(|g| g.stored_body_names().chain(&g.participants).map(|name| name.trim()))
        .chain(used.iter().map(|name| name.trim()))
        .collect();
    // Pieces that can't be told apart have the names stored in order only while no other piece moved.
    let in_order = found.len() == f.body_names.len() && found.iter().zip(&f.body_names).all(|(name, stored)| name.is_none_or(|name| name == stored));
    let mut given: HashSet<String> = HashSet::new();
    let mut counter = st.body_counter;
    let mut out = Vec::with_capacity(found.len());
    for (k, name) in found.into_iter().enumerate() {
        let free = |name: &str, given: &HashSet<String>| !name.trim().is_empty() && !bodies.contains(name) && !given.contains(name);
        let stored = || f.body_names.get(k).map(String::as_str).filter(|name| in_order && !kept.contains(name));
        let name = match name.or_else(stored).filter(|name| free(name, &given)) {
            Some(name) => name.to_string(),
            None => loop {
                counter += 1;
                let name = format!("Body{counter}");
                if free(&name, &given) && !elsewhere.contains(name.as_str()) && !st.reserved_body_names.contains(&name) {
                    break name;
                }
            },
        };
        given.insert(name.clone());
        out.push(name);
    }
    st.body_counter = given.iter().filter_map(number).fold(counter, usize::max);
    Some(out)
}

/// What `f.pieces_by_face` is to be, given the states `before` and `after` the Unstitch `f`: with every
/// piece there is now under the name it has now. `None` when it says so already, or the faces the
/// pieces come from can't be told.
pub fn pieces_by_face(doc: &Document, before: &ModelState, after: &ModelState, f: &Feature) -> Option<Vec<PieceOfFace>> {
    let source = before.body(whole_unstitch(f)?)?;
    let names = crate::naming::names(source);
    let made: Vec<&crate::ModelBody> = after.bodies.iter().filter(|b| b.feature == f.id).collect();
    if made.len() < 2 || made.len() != names.faces.len() {
        return None;
    }
    // Each piece is one face, under the name it has on the body. One with only a number has another as
    // a body of its own: such faces are counted, so which is which says nothing.
    let mut at: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, name) in names.faces.iter().enumerate().rev() {
        at.entry(name).or_default().push(i);
    }
    let mut faces = Vec::with_capacity(made.len());
    for piece in &made {
        let own = crate::naming::face_names(piece);
        let [name] = own.as_slice() else { return None };
        faces.push(at.get_mut(name.as_str()).and_then(Vec::pop));
    }
    let mut left: Vec<usize> = at.into_values().flatten().collect();
    left.sort_unstable();
    if left.iter().any(|i| names.faces.get(*i).is_none_or(|name| tells_a_face(doc, name))) {
        return None;
    }
    for (face, i) in faces.iter_mut().filter(|face| face.is_none()).zip(left) {
        *face = Some(i);
    }
    let mut list = f.pieces_by_face.clone();
    let known: HashSet<&str> = f.pieces_by_face.iter().map(|(face, _)| face.as_str()).collect();
    let bodies: HashSet<&str> = f.pieces_by_face.iter().map(|(_, body)| body.as_str()).collect();
    for ((face, piece), by_list) in faces.iter().zip(&made).zip(listed(doc, &f.pieces_by_face, &names, &faces)) {
        let Some(name) = face.and_then(|i| names.faces.get(i)) else { continue };
        match by_list {
            Some(body) if body == piece.name => {}
            // Another body had the name when it came back: the piece keeps the one it got.
            Some(body) => list.iter_mut().filter(|(_, b)| b == body).for_each(|(_, b)| b.clone_from(&piece.name)),
            // Faces that can't be told apart any more are not in the list a second time.
            None if (known.contains(name.as_str()) && tells_a_face(doc, name)) || bodies.contains(piece.name.as_str()) => {}
            None => list.push((name.clone(), piece.name.clone())),
        }
    }
    (list != f.pieces_by_face).then_some(list)
}

/// Whether the pieces Unstitch `f` made in `after` have the names stored in the order they are made
/// (`Feature::body_names`). Not so after a version that counts them stored other names, or counted
/// with a feature before it switched off: its steps are on the pieces as that version named them.
pub fn fits_stored_names(after: &ModelState, f: &Feature) -> bool {
    let mut stored = f.body_names.iter();
    after.bodies.iter().filter(|b| b.feature == f.id).all(|b| stored.next() == Some(&b.name))
}

/// Why feature `f` failed with `said`, when it names a piece that an Unstitch before it does not make
/// any more: which piece, and what became of its face. `done`: the results before `f`.
pub(crate) fn why_gone(doc: &Document, f: &Feature, done: &[FeatureResult], said: &str) -> Option<String> {
    let used = f.kind.input_bodies();
    let after = |id: u64| done.iter().position(|r| r.id == id && !r.skipped && r.error.is_none());
    for g in doc.features.iter().filter(|g| !g.pieces_by_face.is_empty() && !g.suppressed) {
        let Some(source) = whole_unstitch(g) else { continue };
        let gone = |body: &str| said.contains(body) && used.iter().chain(&f.participants).any(|b| b == body);
        let Some((at, (face, piece))) = after(g.id).zip(g.pieces_by_face.iter().find(|(_, body)| gone(body))) else { continue };
        if done.iter().skip(at).any(|r| r.state.body(piece).is_some()) {
            continue;
        }
        let names = done.get(..at)?.iter().rev().find(|r| !r.skipped).and_then(|r| r.state.body(source).map(crate::naming::names));
        let now = |names: &Names| {
            if names.faces.iter().any(|name| name != face && crate::naming::strip_piece(name) == face) {
                "is cut into several"
            } else if names.info.iter().any(|info| info.aliases.contains(face)) {
                "is part of another face now"
            } else if names.faces.iter().filter(|name| *name == face).count() > 0 {
                "can't be told from another"
            } else {
                "is gone"
            }
        };
        return Some(format!("{piece} is not there: the face it was made from {}", names.as_deref().map_or("is gone", now)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #46046: two faces with one name that become three get names of their own. Those stay while
    /// nothing else changes; with a feature before them switched off, none has the name of another.
    #[test]
    fn pieces_that_cannot_be_told_apart_never_take_each_others_names() {
        let mut doc = Document::default();
        let kind = FeatureKind::Unstitch { body: "Part".into(), faces: Vec::new(), edges: Vec::new() };
        doc.add_feature(kind, Some("Apart")).unwrap();
        let mut f = doc.features[0].clone();
        let pair = |face: &str, body: &str| (face.to_string(), body.to_string());
        f.pieces_by_face = vec![pair("F1:top", "Body1"), pair("F1:left", "Body2"), pair("F2:side:c1", "Body3"), pair("F2:side:c1", "Body4")];
        f.body_names = ["Body1", "Body2", "Body3", "Body4"].map(String::from).to_vec();
        let named = |f: &Feature, faces: &[&str]| {
            let mut names = Names::default();
            names.faces = std::sync::Arc::new(faces.iter().map(|face| face.to_string()).collect());
            let from: Vec<Option<usize>> = (0..faces.len()).map(Some).collect();
            piece_names(&doc, &mut ModelState::default(), f, &names, &from).unwrap()
        };
        let twin = "F2:side:c1";
        assert_eq!(named(&f, &["F1:top", "F1:left", twin, twin]), ["Body1", "Body2", "Body3", "Body4"]);
        let three = named(&f, &["F1:top", "F1:left", twin, twin, twin]);
        assert_eq!(three, ["Body1", "Body2", "Body5", "Body6", "Body7"]);
        f.body_names.clone_from(&three);
        assert_eq!(named(&f, &["F1:top", "F1:left", twin, twin, twin]), three);
        let fewer = named(&f, &["F1:left", twin, twin, twin]);
        assert_eq!(fewer[0], "Body2");
        assert!(fewer[1..].iter().all(|name| !three.contains(name)), "{fewer:?}");
    }

    /// #46046: a new piece skips the name of a body a later feature makes, and one a later step is on.
    #[test]
    fn a_new_piece_skips_the_names_of_later_features() {
        let mut doc = Document::default();
        let unstitch = FeatureKind::Unstitch { body: "Part".into(), faces: Vec::new(), edges: Vec::new() };
        doc.add_feature(unstitch, Some("Apart")).unwrap();
        let other = FeatureKind::Unstitch { body: "Body4".into(), faces: Vec::new(), edges: Vec::new() };
        doc.add_feature(other, Some("Later")).unwrap();
        doc.features[0].pieces_by_face = vec![("F1:top".into(), "Body1".into()), ("F1:left".into(), "Body2".into())];
        doc.features[0].body_names = vec!["Body1".into(), "Body2".into()];
        doc.features[1].body_names = vec!["Body3".into()];
        let mut names = Names::default();
        names.faces = std::sync::Arc::new(["F1:top", "F1:left", "F2:top"].map(String::from).to_vec());
        let made = piece_names(&doc, &mut ModelState::default(), &doc.features[0], &names, &[Some(0), Some(1), Some(2)]).unwrap();
        assert_eq!(made, ["Body1", "Body2", "Body5"]);
    }
}
