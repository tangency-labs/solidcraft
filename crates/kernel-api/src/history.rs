//! Building a body's history: the face provenance (`FaceProv`) a builder writes for each face it
//! makes, in the record's history types. Plain constructors any kernel's builders and the
//! features that build faces themselves share; profile segment numbers are solidcraft-math's
//! `numbered`.

use std::collections::BTreeSet;

/// The record's history types, which every kernel's history is written in.
pub use solidcore_record::brep::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};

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
