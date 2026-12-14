//! A kernel refusal that names a face of the body a feature works on, as the faces the feature
//! refused ([`DocError::RefusedFaces`]): its dialog lists them and lights each in the view. The
//! face is the kernel's to name ([`kernel::api::CallError::face`], in the body's record order);
//! this only says it as the design does: its name, the feature that made it, and its kind from
//! the kernel's facts about it against the pull. Nothing is measured here.

use solidcraft_kernel::pull_side::{Catch, FaceFacts, Lie, Pull, Shape};
use solidcraft_kernel::{self as kernel, KernelError, OffsetCause};

use crate::{DocError, Document, ModelBody, RefusedFace, RefusedFaces, RefusedGroup, RefusedHead, RefusedKind, RefusedWhy};

/// `e`, the kernel's error for an operation on `mb` (the body before the feature), as the faces
/// it refused where it names one of `mb`'s faces, and as it is otherwise. The words and the
/// kernel call's failure code stay the error's own; `head` is what the feature was asked to do,
/// and `pull` the direction its faces are judged against (a draft's pull from its neutral plane).
pub(crate) fn of_kernel(doc: &Document, mb: &ModelBody, e: KernelError, head: RefusedHead, pull: &Pull) -> DocError {
    let (face, cause) = match &e {
        KernelError::Wrapper { error, .. } => (error.face, error.offset),
        _ => (None, None),
    };
    let Some(face) = face.filter(|&f| f < mb.body.face_count()) else { return DocError::Kernel(e) };
    let names = crate::naming::face_names(mb);
    let name = names.get(face).cloned().unwrap_or_else(|| format!("face {face}"));
    let feature = made_by(doc, &name);
    // what kind of face, from the kernel's facts about it against the pull. A cancelled job's
    // answer is no answer: its error goes back as the kernel's, not kept as the refusal. Any
    // other failure (a body the kernel can't read exactly, a fact it can't prove) leaves the
    // face listed and lit, named by its name alone.
    let facts = match kernel::pull_side_facts(&mb.body, pull) {
        Ok(facts) => Some(facts),
        Err(stop) if kernel::stop_token().is_some_and(|t| t.is_cancelled()) || kernel::watch::cancelled() || crate::progress::cancelled() => {
            return DocError::Kernel(stop);
        }
        Err(_) => None,
    };
    let kind = kind_of(facts.as_ref().and_then(|f| f.get(face)), &name);
    let why = match cause {
        Some(OffsetCause::FaceCloses) => RefusedWhy::Closes,
        Some(OffsetCause::EdgeVanishes) => RefusedWhy::EdgeVanishes,
        Some(OffsetCause::LoopsCross) => RefusedWhy::LoopsCross,
        Some(OffsetCause::LoopGap) => RefusedWhy::LoopGap,
        Some(OffsetCause::FailsCheck) => RefusedWhy::FailsCheck,
        Some(OffsetCause::NotManifold) => RefusedWhy::NotManifold,
        _ => RefusedWhy::Other,
    };
    let code = kernel::failure::code_for(&e);
    let message = e.to_string();
    let faces = RefusedFaces {
        body: mb.name.clone(),
        head,
        groups: vec![RefusedGroup { why, faces: vec![RefusedFace { face, name, feature, kind }], move_before: Vec::new() }],
    };
    DocError::RefusedFaces { message, faces: Box::new(faces), code }
}

/// The name of the feature a face named `name` (`F15:side`) was made by, where the design has it.
fn made_by(doc: &Document, name: &str) -> Option<String> {
    let id: u64 = name.strip_prefix('F')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    doc.features.iter().find(|f| f.id == id).map(|f| f.name.clone())
}

/// The word a refused face is listed by, from the kernel's facts about it (`facts`) and its name
/// in the design (a round's name marks the edge it rounds, in either form `naming` reads). The kernel says which side a cylinder's material
/// is on only across the pull, so a cylinder or cone along it is a "round wall" (hole or boss).
pub(crate) fn kind_of(facts: Option<&FaceFacts>, name: &str) -> RefusedKind {
    let blend = crate::naming::blend_sides(name).is_some();
    let Some(f) = facts else {
        return if blend { RefusedKind::Round } else { RefusedKind::Face };
    };
    match f.shape {
        Shape::Plane => match f.lie {
            Lie::Along => RefusedKind::Wall,
            Lie::Across => RefusedKind::Face,
            _ => RefusedKind::TaperedWall,
        },
        Shape::Cylinder | Shape::Cone if blend => RefusedKind::Round,
        Shape::Cylinder | Shape::Cone if f.lie == Lie::Along => RefusedKind::RoundWall,
        Shape::Cylinder | Shape::Cone if f.catch == Catch::Hole => RefusedKind::HoleWall,
        Shape::Cone => RefusedKind::RoundWall,
        Shape::Cylinder | Shape::Torus => RefusedKind::Round,
        Shape::Sphere => RefusedKind::CornerRound,
        Shape::Other if blend => RefusedKind::Round,
        Shape::Other => RefusedKind::Face,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(lie: Lie, shape: Shape, catch: Catch) -> FaceFacts {
        FaceFacts { lie, shape, normals: None, catch, tangent: Vec::new(), plane: None, full_round: false }
    }

    /// Each kind of face reads as the agreed word: planes by how they lie against the pull, a
    /// hole across the pull as a hole wall, a cylinder or cone along it as a round wall (the
    /// kernel doesn't say yet which side its material is on), rounds by their name or surface.
    #[test]
    fn a_refused_face_is_listed_by_the_agreed_word_for_its_kind() {
        let kind = |lie, shape, catch, name| kind_of(Some(&facts(lie, shape, catch)), name);
        assert_eq!(kind(Lie::Along, Shape::Plane, Catch::Free, "F1:-x"), RefusedKind::Wall);
        assert_eq!(kind(Lie::Across, Shape::Plane, Catch::Free, "F1:+z"), RefusedKind::Face);
        assert_eq!(kind(Lie::Other, Shape::Plane, Catch::Free, "F4:side"), RefusedKind::TaperedWall);
        assert_eq!(kind(Lie::Along, Shape::Cylinder, Catch::Free, "F2:side"), RefusedKind::RoundWall);
        assert_eq!(kind(Lie::Along, Shape::Cone, Catch::Free, "F2:side"), RefusedKind::RoundWall);
        assert_eq!(kind(Lie::RoundAcross, Shape::Cylinder, Catch::Hole, "F3:side"), RefusedKind::HoleWall);
        assert_eq!(kind(Lie::RoundAcross, Shape::Cylinder, Catch::Free, "F3:side"), RefusedKind::Round);
        assert_eq!(kind(Lie::Along, Shape::Cylinder, Catch::Free, "F5:blend(F1:+z|F1:-x)"), RefusedKind::Round);
        assert_eq!(kind(Lie::Other, Shape::Torus, Catch::Free, "F5:blend(F1:+z|F1:+y)"), RefusedKind::Round);
        assert_eq!(kind(Lie::Other, Shape::Sphere, Catch::Free, "F5:blend(F1:+z|F1:+x)"), RefusedKind::CornerRound);
        assert_eq!(kind(Lie::Other, Shape::Other, Catch::Free, "F6:side"), RefusedKind::Face);
        assert_eq!(kind(Lie::CutThroughAxis, Shape::Cylinder, Catch::Hole, "F3:side"), RefusedKind::HoleWall);
        assert_eq!(kind(Lie::Other, Shape::Other, Catch::Free, "F5:blend(F2:top|F3:side)"), RefusedKind::Round);
        // an older design's round, named in the colon form
        assert_eq!(kind(Lie::Along, Shape::Cylinder, Catch::Free, "F5:blend:F2:top|F3:side"), RefusedKind::Round);
        assert_eq!(kind_of(None, "F5:blend(F2:top|F3:side)"), RefusedKind::Round);
        assert_eq!(kind_of(None, "F1:-x"), RefusedKind::Face);
    }
}
