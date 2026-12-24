//! What a Fillet, Chamfer, Shell or Offset Face that is refused says about a narrow bump in the
//! flat side it was asked for (#36318): where it is and what helps. The bump is easy to miss on
//! screen, and the kernel's refusal speaks of radii and bounds, not of it.

use crate::eval::ModelState;
use crate::{DocError, Feature, FeatureKind};
use cad_values::Vec3;
use solidcraft_kernel as kernel;

/// How the note starts, after the refusal's own words and a full stop.
const START: &str = "The flat side at (";
/// How it goes on after the place.
const REST: &str = ") has a narrow bump, which is in the way. Straighten the spline that side was drawn with there, or leave that side out";
/// How near a picked point a face must be to be one the feature works on (mm).
const REACH: f64 = 1e-3;
/// How far off its plane a control point must be to be a bump's (mm): the kernel's tolerance.
const FLAT: f64 = 1e-6;
/// The refusals whose own reason is a size too large for the body, which straightening a side
/// doesn't help: a round or chamfer past its faces or through the part, a wall with no room for
/// its cavity, a face moved in past what is behind it.
const TOO_LARGE_FOR_THE_BODY: [&str; 8] = [
    "keeps none of its edge",
    "take the whole of",
    "would cut the part in pieces",
    "would break through a wall",
    "runs off a face into the material",
    "is as wide as a face",
    "the wall may be too thick",
    "the face may move in too far",
];

/// `error`, the refusal of `f` on the bodies of `st`, with the note where a face it works on is
/// flat but for a narrow bump. Work that was stopped, a refusal of a size too large for the body,
/// and any other feature's error, is as it was.
pub(crate) fn with_bump_note(f: &Feature, st: &ModelState, error: DocError) -> DocError {
    use kernel::KernelError as K;
    let known = matches!(
        &error,
        DocError::Invalid(_) | DocError::Kernel(K::Invalid(_) | K::Failed(_) | K::TooLarge(_) | K::Wrapper { .. } | K::WallFolds { .. })
    );
    let size = known && {
        let words = error.to_string();
        TOO_LARGE_FOR_THE_BODY.iter().any(|reason| words.contains(reason))
    };
    let Some(at) = (known && !size).then(|| bump_beside(f, st)).flatten() else { return error };
    let [x, y, z] = at.map(|c| if c.abs() < 5e-4 { 0.0 } else { c });
    let note = format!(". {START}{x:.3}, {y:.3}, {z:.3}{REST}");
    match error {
        DocError::Invalid(words) => DocError::Invalid(words + &note),
        DocError::Kernel(K::Invalid(words)) => DocError::Kernel(K::Invalid(words + &note)),
        DocError::Kernel(K::Failed(words)) => DocError::Kernel(K::Failed(words + &note)),
        DocError::Kernel(K::TooLarge(words)) => DocError::Kernel(K::TooLarge(words + &note)),
        DocError::Kernel(K::Wrapper { call, error, note: said }) => DocError::Kernel(K::Wrapper { call, error, note: said + &note }),
        // (its words are made from its numbers, so it says the same as plain words)
        other => DocError::Invalid(format!("{other}{note}")),
    }
}

/// The note in a refusal's words, if it has one: what a dialog that shortens the kernel's words
/// shows of it.
#[must_use]
pub fn bump_note(words: &str) -> Option<&str> {
    let note = words.get(words.find(START)?..)?;
    note.contains(REST).then_some(note)
}

/// Where a face `f` works on is flat but for a narrow bump: the faces at its picked points, or
/// every face of the body for a Shell, whose walls run along all of them.
fn bump_beside(f: &Feature, st: &ModelState) -> Option<[f64; 3]> {
    let (picks, body): (Vec<Vec3>, _) = match &f.kind {
        FeatureKind::Fillet { edges, faces, body, .. } => ([crate::plain::<Vec3, _>(edges), crate::plain::<Vec3, _>(faces)].concat(), body),
        FeatureKind::Chamfer { edges, body, .. } => (crate::plain(edges), body),
        FeatureKind::OffsetFace { faces, body, .. } => (crate::plain(faces), body),
        FeatureKind::Shell { body, .. } => (Vec::new(), body),
        _ => return None,
    };
    let every = matches!(f.kind, FeatureKind::Shell { .. });
    st.bodies.iter().filter(|b| body.as_deref().is_none_or(|n| *n == *b.name)).find_map(|b| {
        let query = kernel::query::Query::of(&b.body);
        let faces: Vec<usize> =
            if every { (0..query.face_count()).collect() } else { picks.iter().flat_map(|p| query.faces_at(*p, REACH)).map(|(_, f)| f).collect() };
        faces.into_iter().find_map(|face| {
            let net = kernel::nets::face_net(&b.body, face, kernel::nets::MAX_NET_POINTS).ok()?;
            cad_geom::narrow_bump::narrow_bump(&net.points, net.count, FLAT)
        })
    })
}
