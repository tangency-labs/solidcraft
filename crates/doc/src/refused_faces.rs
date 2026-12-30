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
        KernelError::Wrapper { error, .. } => (error.face.and_then(|f| usize::try_from(f).ok()), error.offset),
        _ => (None, None),
    };
    let Some(face) = face.filter(|&f| f < mb.body.face_count()) else { return DocError::Kernel(e) };
    let names = crate::naming::face_names(mb);
    let name = names.get(face).cloned().unwrap_or_else(|| format!("face {face}"));
    let feature = made_by(doc, &name);
    // The refusal's code, read before the facts below: `code_for` reads the thread's last
    // translated failure, which another kernel call can replace.
    let code = kernel::failure::code_for(&e);
    // what kind of face, from the kernel's facts about it against the pull
    let cancelled = || kernel::stop_token().is_some_and(|t| t.is_cancelled()) || kernel::watch::cancelled() || crate::progress::cancelled();
    let facts = match facts_or_none(kernel::pull_side_facts(&mb.body, pull), cancelled()) {
        Ok(facts) => facts,
        Err(stop) => return DocError::Kernel(stop),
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
    let message = e.to_string();
    let faces = RefusedFaces {
        body: mb.name.clone(),
        head,
        groups: vec![RefusedGroup {
            why,
            faces: vec![RefusedFace { face, name, feature, kind }],
            move_before: Vec::new(),
            draw_square: Vec::new(),
            cannot_follow: None,
        }],
    };
    DocError::RefusedFaces { message, faces: Box::new(faces), code }
}

/// `e`, the kernel's refusal to delete faces of `mb`, as the face in its way (`face`, one of
/// `mb`'s) where it is over one, and as it is otherwise. The words and the failure code stay the
/// error's own.
pub(crate) fn of_delete(doc: &Document, mb: &ModelBody, e: KernelError, face: Option<usize>) -> DocError {
    let Some(face) = face.filter(|&f| f < mb.body.face_count()) else { return DocError::Kernel(e) };
    let code = kernel::failure::code_for(&e);
    let name = crate::naming::face_names(mb).get(face).cloned().unwrap_or_else(|| format!("face {face}"));
    let (feature, kind) = (made_by(doc, &name), kind_of(None, &name));
    let group = RefusedGroup {
        why: RefusedWhy::Other,
        faces: vec![RefusedFace { face, name, feature, kind }],
        move_before: Vec::new(),
        draw_square: Vec::new(),
        cannot_follow: None,
    };
    let faces = RefusedFaces { body: mb.name.clone(), head: RefusedHead::DeleteFace, groups: vec![group] };
    DocError::RefusedFaces { message: e.to_string(), faces: Box::new(faces), code }
}

/// The kernel's facts about a body's faces (`facts`, its answer), or none where it couldn't give
/// them: the face is then listed and lit by its name alone. A cancelled job's answer
/// (`cancelled`) is no answer, nor is work the kernel stopped before it answered (`Stopped`:
/// cancelled, or out of fuel), and a panic the kernel caught is its bug, not a fact it couldn't
/// prove: each goes back as the kernel's error, in place of the refusal.
fn facts_or_none(facts: Result<Vec<FaceFacts>, KernelError>, cancelled: bool) -> Result<Option<Vec<FaceFacts>>, KernelError> {
    match facts {
        Ok(facts) => Ok(Some(facts)),
        Err(stop) if cancelled => Err(stop),
        Err(internal @ (KernelError::Internal(_) | KernelError::Stopped(_))) => Err(internal),
        // A body the kernel can't read exactly (a mesh, a record it refuses), a pull it can't
        // take, or a fact it can't prove; the rest are kinds the facts query doesn't make.
        Err(
            KernelError::Invalid(_)
            | KernelError::CoordinateCeiling
            | KernelError::HalfSpaceOutOfRange
            | KernelError::ProfileCrossesAxis { .. }
            | KernelError::Failed(_)
            | KernelError::ContactUndecided(_)
            | KernelError::GrazingCut { .. }
            | KernelError::Wrapper { .. }
            | KernelError::TooLarge(_)
            | KernelError::Lip(_)
            | KernelError::Repair(_)
            | KernelError::Heal(_)
            | KernelError::Dome(_)
            | KernelError::WallFolds { .. }
            | KernelError::Datum(_)
            | KernelError::DegenerateStrip { .. }
            | KernelError::Refused { .. },
        ) => Ok(None),
    }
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

    /// The facts' failures: a body the kernel can't read leaves the face named by its name alone;
    /// a panic the kernel caught, and any failure of a cancelled job, go back as the kernel's
    /// error instead of the refusal.
    #[test]
    fn a_caught_panic_or_a_cancel_reading_the_facts_is_not_a_face_without_facts() {
        let unread = || KernelError::Failed("pull side: the body has no exact faces".into());
        assert!(matches!(facts_or_none(Err(unread()), false), Ok(None)));
        assert!(matches!(facts_or_none(Err(KernelError::Invalid("pull side: a pull with no direction".into())), false), Ok(None)));
        let panicked = KernelError::Internal("pull side: boom".into());
        assert_eq!(facts_or_none(Err(panicked.clone()), false), Err(panicked));
        assert_eq!(facts_or_none(Err(unread()), true), Err(unread()));
        let one = vec![facts(Lie::Along, Shape::Plane, Catch::Free)];
        assert!(matches!(facts_or_none(Ok(one), false), Ok(Some(f)) if f.len() == 1));
    }

    /// Work the kernel stopped before it answered (cancelled, or out of fuel) is no answer either:
    /// it goes back as the kernel's error, not as a face without facts. A contact it couldn't
    /// decide is a fact it couldn't prove, and a strip with no area a kind the query doesn't
    /// make: the face is named alone.
    #[test]
    fn a_stopped_facts_query_is_passed_on_not_read_as_no_facts() {
        let stopped = KernelError::Stopped("pull side: out of fuel".into());
        assert_eq!(facts_or_none(Err(stopped.clone()), false), Err(stopped));
        assert!(matches!(facts_or_none(Err(KernelError::ContactUndecided("pull side: bounds".into())), false), Ok(None)));
        assert!(matches!(facts_or_none(Err(KernelError::DegenerateStrip { section: 0, curve: 1, column: false }), false), Ok(None)));
    }
}
