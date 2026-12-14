//! Building a body's history: the face provenance (`FaceProv`) a builder writes for each face it
//! makes, in the record's history types, the history of an operation that keeps its operand, and
//! face sources carried through a history. Plain constructors any kernel's builders and the
//! features that build faces themselves share; profile segment numbers are solidcraft-math's
//! `numbered`.

use std::collections::BTreeSet;

use solidcore_record::brep::Brep;
use solidcore_record::brep::Edge;
/// The record's history types, which every kernel's history is written in.
pub use solidcore_record::brep::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};

use crate::face_sources::FaceSource;

/// A face made from all of profile segments `numbers` (in any order, repeats allowed).
pub fn profile<'a>(numbers: impl IntoIterator<Item = &'a usize>) -> FaceProv {
    let numbers: BTreeSet<usize> = numbers.into_iter().copied().collect();
    generated(numbers.into_iter().map(|segment| FaceOrigin::Profile { segment }).collect())
}

/// A face of operand `operand` and how this one relates to it.
pub fn from_face(operand: usize, face: usize, change: Change) -> FaceProv {
    FaceProv { origins: vec![FaceOrigin::Face { operand, face }], change }
}

/// Every face of the one operand (with `count` faces) but `except`, kept as it is, in order:
/// the faces a builder carries over unchanged when it rebuilds a body around one face.
pub fn kept_except(count: usize, except: usize) -> impl Iterator<Item = FaceProv> {
    (0..count).filter(move |i| *i != except).map(|i| from_face(0, i, Change::Kept))
}

/// A start (`end == false`) or end cap.
pub fn cap(end: bool) -> FaceProv {
    generated(vec![FaceOrigin::Cap { end }])
}

/// A face new to the operation, made from `origins`.
pub fn generated(origins: Vec<FaceOrigin>) -> FaceProv {
    FaceProv { origins, change: Change::Generated }
}

/// The history of an operation that keeps every face and edge of its one operand in place (a
/// rigid move, a rebuild that keeps the topology's order): of a body with `faces` faces whose
/// edges separate `edge_faces` (in edge order).
pub fn identity(faces: usize, edge_faces: impl IntoIterator<Item = Vec<usize>>) -> History {
    let faces = (0..faces).map(|face| FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Kept }).collect();
    let edges =
        edge_faces.into_iter().enumerate().map(|(edge, faces)| EdgeProv { faces, origins: vec![EdgeOrigin::Edge { operand: 0, edge }] }).collect();
    History { operands: 1, faces, edges }
}

/// The result's face sources, carried from its operands' through `history`: a face kept, modified
/// or split from one face keeps that face's source (`source(operand, face)`); a merged face keeps
/// the source its origins share, if they share one; a generated face has none.
pub fn carried_sources(history: &History, source: impl Fn(usize, usize) -> Option<FaceSource>) -> Vec<Option<FaceSource>> {
    let of = |o: &FaceOrigin| match *o {
        FaceOrigin::Face { operand, face } => source(operand, face),
        _ => None,
    };
    history
        .faces
        .iter()
        .map(|f| {
            if f.change == Change::Generated {
                return None;
            }
            let mut sources = f.origins.iter().map(of);
            let first = sources.next().flatten()?;
            sources.all(|s| s.as_ref() == Some(&first)).then_some(first)
        })
        .collect()
}

/// The faces each edge separates, in the record's edge order: each face it bounds, once, in the
/// order of the edge's uses.
pub fn edge_faces(record: &Brep) -> Vec<Vec<usize>> {
    record.edges.iter().map(faces_of).collect()
}

/// The faces one edge separates: each face it bounds, once, in the order of its uses.
pub fn faces_of(e: &Edge) -> Vec<usize> {
    let mut faces: Vec<usize> = Vec::with_capacity(e.uses.len());
    for u in &e.uses {
        if !faces.contains(&(u.face as usize)) {
            faces.push(u.face as usize);
        }
    }
    faces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_name_what_the_face_is_made_from() {
        let p = profile(&[3, 1, 3]);
        assert_eq!(p.change, Change::Generated);
        assert_eq!(p.origins, vec![FaceOrigin::Profile { segment: 1 }, FaceOrigin::Profile { segment: 3 }]);
        let kept: Vec<FaceProv> = kept_except(3, 1).collect();
        assert_eq!(kept, vec![from_face(0, 0, Change::Kept), from_face(0, 2, Change::Kept)]);
        assert_eq!(cap(true).origins, vec![FaceOrigin::Cap { end: true }]);
    }
}
