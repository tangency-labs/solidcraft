//! Whether a fillet was made beside a face, or that face cut into the fillet later (#42589).
//!
//! On a ledge narrower than its radius a fillet rests on the ledge's edge. A cut that takes the
//! whole floor beside a fillet, and part of the fillet, leaves the very same shape, so the kernel
//! can't tell them apart. The face past the edge can: it was there before the fillet, or it came
//! after it.

use crate::piece_names::strip_qualifiers;
use crate::{Document, Feature, FeatureKind};

/// Which of a face and a fillet's round beside it was there first, as the History tells it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum First {
    /// The face, where it is now.
    Face,
    /// The round, or it can't be told: the face may have cut into it.
    Round,
    /// The face is older, but a feature after the fillet may have brought it there. The body as the
    /// feature `fillet` left it tells: whether the round, by the name `round` there, rested on an
    /// edge of the face `face`.
    AsOf { fillet: u64, face: String, round: String },
}

/// Whether the face named `face` was there, where it is now, when the fillet that made the round
/// named `round` was made. `by` is the feature that asks: the features between the fillet and it
/// are the ones that could have brought an older face to the fillet.
pub(crate) fn first_there(doc: &Document, by: &Feature, face: &str, round: &str) -> First {
    let (face, round) = (strip_qualifiers(face), strip_qualifiers(round));
    let (mut face, mut round) = (face.as_str(), round.as_str());
    // A pattern's or a mirror's copy of both is as the originals are.
    loop {
        let (f, copy) = crate::naming::split_instance(face);
        let (r, same) = crate::naming::split_instance(round);
        if copy.is_empty() || copy != same {
            break;
        }
        (face, round) = (f, r);
    }
    if !crate::naming::split_instance(round).1.is_empty() {
        return First::Round;
    }
    let at = |id: u64| doc.features.iter().position(|f| f.id == id);
    let Some(id) = crate::parting_draft::feature_id(round) else { return First::Round };
    let Some(fillet) = at(id) else { return First::Round };
    let Some(now) = at(by.id) else { return First::Round };
    let mut rest = face;
    loop {
        let (inner, copy) = crate::naming::split_instance(rest);
        // `@F<feature>.<instance>`, and in the end `F<feature>:<role>`. A face of an imported body
        // has no feature in its name: it came with the body.
        let maker = if copy.is_empty() { rest } else { copy.trim_start_matches('@') };
        let made_by = crate::parting_draft::feature_id(maker);
        if made_by.is_some_and(|id| at(id).is_none_or(|made| made > fillet)) {
            return First::Round;
        }
        if copy.is_empty() {
            break;
        }
        rest = inner;
    }
    let between = doc.features.get(fillet + 1..now).unwrap_or_default();
    if between.iter().filter(|g| !g.suppressed).any(|g| may_bring(doc, g, face)) {
        First::AsOf { fillet: id, face: face.to_owned(), round: round.to_owned() }
    } else {
        First::Face
    }
}

/// Whether the face named `face` is a round a pattern or a mirror made by repeating a fillet. Such
/// a copy's round is named by its place among the faces the feature made (`F6:face:0`), not after
/// the edge it rounds as the fillet's own is.
pub(crate) fn copied_round(doc: &Document, face: &str) -> bool {
    let face = strip_qualifiers(face);
    let face = crate::naming::split_instance(&face).0;
    let maker = crate::parting_draft::feature_id(face).filter(|id| face.starts_with(&format!("F{id}:face:")));
    maker
        .and_then(|id| doc.features.iter().find(|f| f.id == id))
        .is_some_and(|f| repeats(doc, f, |kind| matches!(kind, FeatureKind::Fillet { .. })) > 0)
}

/// How many of the features `f` repeats, where it is a pattern or a mirror, are of a kind `which`
/// takes.
pub(crate) fn repeats(doc: &Document, f: &Feature, which: impl Fn(&FeatureKind) -> bool) -> usize {
    let (FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. }) = &f.kind else { return 0 };
    features.iter().filter(|id| doc.features.iter().any(|g| g.id == id.0 && which(&g.kind))).count()
}

/// Whether feature `g` may have put the older face named `face` where it is: it moves that face, or
/// it brings bodies together. A feature that cuts or joins with a shape of its own leaves faces
/// named after itself.
fn may_bring(doc: &Document, g: &Feature, face: &str) -> bool {
    match &g.kind {
        FeatureKind::OffsetFace { .. } | FeatureKind::TransformFace { .. } | FeatureKind::ReplaceFace { .. } | FeatureKind::Draft { .. } => {
            g.face_names.is_empty() || g.face_names.iter().any(|name| name.is_empty() || strip_qualifiers(name) == face)
        }
        // (its copies are of the features it repeats, which may be older than the fillet)
        FeatureKind::Pattern { features, faces, join, .. } => *join || !faces.is_empty() || repeats_a_move(doc, features),
        FeatureKind::Mirror { features, combine, .. } => *combine || repeats_a_move(doc, features),
        kind => !leaves_faces_be(kind),
    }
}

/// Whether one of `features` is none of those that only shape a body with faces of their own.
fn repeats_a_move(doc: &Document, features: &[crate::FeatureId]) -> bool {
    features.iter().any(|id| doc.features.iter().find(|f| f.id == id.0).is_none_or(|f| !leaves_faces_be(&f.kind)))
}

/// Whether a feature of this kind leaves the faces a body has where they are on it.
fn leaves_faces_be(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::Sketch { .. }
            | FeatureKind::ConstructionPlane { .. }
            | FeatureKind::ConstructionAxis { .. }
            | FeatureKind::ConstructionPoint { .. }
            | FeatureKind::Extrude { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Loft { .. }
            | FeatureKind::Sweep { .. }
            | FeatureKind::Pipe { .. }
            | FeatureKind::Coil { .. }
            | FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Wedge { .. }
            | FeatureKind::Hole { .. }
            | FeatureKind::Thread { .. }
            | FeatureKind::Fillet { .. }
            | FeatureKind::Chamfer { .. }
            | FeatureKind::VertexChamfer { .. }
            | FeatureKind::Shell { .. }
            | FeatureKind::Emboss { .. }
            | FeatureKind::Rib { .. }
            | FeatureKind::Boss { .. }
            | FeatureKind::Move { .. }
            | FeatureKind::Align { .. }
            // Only labels bodies.
            | FeatureKind::AmalgamTag { .. }
    )
}
