//! The last step of a Trim, Split Face or Extend that asks for it (`shrink_surface`), and of
//! every Split at Knot: each face the feature cut along parameter lines of its spline surface gets
//! a surface of its own, the same points over the face alone ([`kernel::nets::own_surfaces`]), so
//! the features after it find a net of four sides. One step after the feature, whatever way it cut,
//! so every way does the same. Bodies keep their names, and faces and edges theirs: nothing but the
//! surfaces under those faces changes.

use super::*;
use kernel::nets::NetEditRefused;

/// Whether the feature asks for the step.
pub(super) fn asked(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::SurfaceTrim { shrink_surface: true, .. }
            | FeatureKind::SurfaceExtend { shrink_surface: true, .. }
            | FeatureKind::SplitFace { shrink_surface: true, .. }
            // its pieces always get their own nets: that is what it is for
            | FeatureKind::SurfaceSplitAtKnot { .. }
    )
}

/// The step on `st`, which the feature `kind` made from the bodies `before`. A body the kernel can't
/// do it on stays as the feature made it, its faces trims as without the step, and the warning says
/// why. Stopped work is the feature's own, passed on as stopped: a cancel ends the feature, and a
/// spent work budget is met as anywhere else in it.
pub(super) fn eval(kind: &FeatureKind, before: &[ModelBody], st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let split = matches!(kind, FeatureKind::SurfaceSplitAtKnot { .. });
    let as_it_was = |b: &ModelBody| before.iter().any(|a| a.name == b.name && a.body.same_shape(&b.body));
    let (mut made, mut left) = (0, 0);
    let mut own: Vec<(usize, ModelBody)> = Vec::new();
    for (i, mb) in st.bodies.iter().enumerate().filter(|(_, b)| !as_it_was(b)) {
        let Some(cut) = cut_faces(kind, mb, before) else {
            append_warning(warning, format!("no surface of `{}` is shrunk to its face: it is not known which of its faces were cut", mb.name));
            continue;
        };
        if cut.is_empty() {
            continue;
        }
        let (body, done) = match kernel::nets::own_surfaces(&mb.body, &cut) {
            Ok(answer) => answer,
            Err(why) => {
                append_warning(warning, not_done(split, &mb.name, why)?);
                continue;
            }
        };
        made += done.made.len();
        left += done.left.len();
        if let Some(body) = body {
            own.push((i, on_own_surfaces(mb, body)));
        }
    }
    for (i, mb) in own {
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = mb;
        }
    }
    if let Some(note) = if split { stay_trims(left) } else { kept_whole(made, left) } {
        append_warning(warning, note);
    }
    Ok(())
}

/// The faces of `mb`, a body the feature `kind` changed or made from the bodies `before`, that it
/// made or cut: all but those it left as it found them ([`crate::lineage::Lineage::untouched_faces`]).
/// `None` where what became of its faces is not known.
fn cut_faces(kind: &FeatureKind, mb: &ModelBody, before: &[ModelBody]) -> Option<Vec<usize>> {
    use crate::lineage::{Lineage, Made};
    let untouched = match &mb.made {
        Made::Traced(lineage) => lineage.untouched_faces(),
        // An extended body keeps no lineage, as its faces are named from their geometry; what it is
        // came from one kernel call on the body it was, which says what became of each face.
        Made::Unknown if matches!(kind, FeatureKind::SurfaceExtend { body, .. } if mb.name == body.0) => {
            let was = before.iter().find(|b| b.name == mb.name)?.traced();
            Lineage::step(&mb.body, &[was.lineage.as_ref()?])?.untouched_faces()
        }
        Made::Unknown | Made::Before => return None,
    };
    (untouched.len() == mb.body.face_count()).then(|| untouched.iter().enumerate().filter(|(_, u)| !**u).map(|(face, _)| face).collect())
}

/// `mb` with `body` in place of its own: the same faces and edges in the same places, so what the
/// feature made each of, and which piece of a split it is, stand as they are.
fn on_own_surfaces(mb: &ModelBody, body: Body) -> ModelBody {
    let mut own = mb.remade(crate::lineage::Traced { body, ..mb.traced() });
    own.split_from = mb.split_from.clone();
    own.separated_from = mb.separated_from.clone();
    own.imported = mb.imported.clone();
    own.envelope = mb.envelope;
    own
}

/// Why a face keeps the whole surface.
const WHY: &str = "a face keeps the whole surface unless one loop bounds it, each edge along a parameter line of the surface within its tolerance, and its net has no periodic knots left";

/// What to say of `left` pieces of a Split at Knot that keep the whole surface: that command has no
/// option that shrinks one.
fn stay_trims(left: usize) -> Option<String> {
    match left {
        0 => None,
        1 => Some(format!("1 piece stays a trim of the whole surface: {WHY}")),
        n => Some(format!("{n} pieces stay trims of the whole surface: {WHY}")),
    }
}

/// What to say of `left` faces that keep the whole surface, beside `made` that do not.
fn kept_whole(made: usize, left: usize) -> Option<String> {
    let faces = |n: usize| if n == 1 { "1 face".to_string() } else { format!("{n} faces") };
    match (made, left) {
        (_, 0) => None,
        (0, n) => Some(format!("the surface is not shrunk to {}: {WHY}", faces(n))),
        (made, n) => Some(format!("the surface is shrunk to {} and not to {}: {WHY}", faces(made), faces(n))),
    }
}

/// What to say of `body`, left as the feature (a Split at Knot: `split`) made it since the kernel
/// refused the step.
///
/// # Errors
/// Stopped work, passed on as stopped.
fn not_done(split: bool, body: &str, why: NetEditRefused) -> Result<String> {
    match why {
        NetEditRefused::Stopped(words) => {
            let step = if split { "Split at Knot" } else { "shrinking the surface" };
            Err(DocError::Kernel(kernel::KernelError::Stopped(format!("{step}: {words}"))))
        }
        why if split => Ok(format!("the pieces on `{body}` stay trims of the whole surface: {why} ({})", why.code())),
        why => Ok(format!("no surface of `{body}` is shrunk to its face: {why} ({})", why.code())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing is said when every cut face got its surface, or none was cut on a spline.
    #[test]
    fn the_faces_left_are_said() {
        assert_eq!(kept_whole(2, 0), None);
        assert_eq!(kept_whole(0, 0), None);
        assert!(kept_whole(0, 1).is_some_and(|s| s.starts_with("the surface is not shrunk to 1 face:")));
        assert!(kept_whole(1, 2).is_some_and(|s| s.starts_with("the surface is shrunk to 1 face and not to 2 faces:")));
        // true of a face with a hole too, whose every edge may follow a parameter line
        assert!(kept_whole(0, 1).is_some_and(|s| s.contains("one loop bounds it")));
    }

    /// A Split at Knot speaks of its pieces, not of the option it does not have.
    #[test]
    fn the_pieces_left_are_said_as_trims() {
        assert_eq!(stay_trims(0), None);
        assert!(stay_trims(1).is_some_and(|s| s.starts_with("1 piece stays a trim of the whole surface:")));
        assert!(stay_trims(2).is_some_and(|s| s.starts_with("2 pieces stay trims of the whole surface:")));
        let said = not_done(true, "Wall", NetEditRefused::Failed("no net".into()));
        assert!(said.is_ok_and(|s| s.starts_with("the pieces on `Wall` stay trims") && s.contains("no net")));
    }

    /// A refusal leaves the body as the feature made it and is said; stopped work fails the feature.
    #[test]
    fn a_refused_step_is_said_and_a_stopped_one_is_not_done() {
        let said = not_done(false, "Wall", NetEditRefused::Failed("no net".into()));
        assert!(said.is_ok_and(|s| s.starts_with("no surface of `Wall` is shrunk to its face:") && s.contains("no net")));
        let stopped = not_done(false, "Wall", NetEditRefused::Stopped("cancelled".into()));
        assert!(matches!(stopped, Err(DocError::Kernel(kernel::KernelError::Stopped(_)))));
    }
}
