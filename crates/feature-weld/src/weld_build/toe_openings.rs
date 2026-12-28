//! Where the toe of a finished bead has nothing under it: over a notch, a slot or a hole in the face it lies on,
//! or past a corner cut off that face. An opening under a toe that leaves the joint itself whole does not change
//! the weld: the bead runs on at its size and the user is told where, once a weld (AlexanderMech, 24 Dec).
//!
//! Read from the beads themselves, whichever builder laid them: each edge of a bead that lies on a part's flat or
//! round face is cut where an edge of the part crosses it, so no opening between two places is missed.
//! shortcut: toes on planes and cylinders; upgrade when one on a cone or a freeform face is found to hang over.

use cad_geom::track::Skin;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, PointClass, face_surface};

use super::{END_FIT, TOUCH, WeldNotice, arr};

type P3 = [f64; 3];

/// How the notice starts; the places follow.
pub(super) const RUNS_ON: &str = "The bead runs on at its size where its toe has nothing under it (a notch, a hole or the end of the face). Look at";

/// Whether `n` is the notice [`told`] gives, with the places.
fn by_place(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::Curved(text) if text.starts_with(RUNS_ON))
}

/// The builder's `notices` as text, each thing told once: that a hole lies under a bead's toe, of its joint and part,
/// only where no notice gives the places.
pub fn in_words(notices: &[WeldNotice]) -> Vec<String> {
    let placed = notices.iter().any(by_place);
    let hole =
        |n: &WeldNotice| matches!(n, WeldNotice::HoleUnderToe { .. } | WeldNotice::Fillet(crate::weld_fillet::FilletNotice::HoleUnderToe { .. }));
    notices.iter().filter(|n| !(placed && hole(n))).map(ToString::to_string).filter(|text| !text.is_empty()).collect()
}

/// Which of `points` lie in the air: on none of `bodies` and in none.
pub(super) fn in_air(bodies: &[&Body], points: &[P3]) -> Vec<bool> {
    let asked: Vec<Vec3> = points.iter().map(|&p| p.into()).collect();
    let mut air = vec![true; asked.len()];
    for body in bodies {
        let left: Vec<usize> = air.iter().enumerate().filter(|(_, air)| **air).map(|(k, _)| k).collect();
        let points: Vec<Vec3> = left.iter().filter_map(|&k| asked.get(k)).copied().collect();
        if points.is_empty() {
            break;
        }
        // (a part that gives no answer is taken to lie there: nothing is told)
        let on = body.points_within_faces(&points, TOUCH).ok().filter(|on| on.len() == points.len());
        for (at, (&k, p)) in left.iter().zip(&points).enumerate() {
            let held = on.as_ref().is_none_or(|on| on.get(at) != Some(&false)) || !matches!(body.classify_point(*p), Ok(PointClass::Outside));
            if let Some(air) = air.get_mut(k) {
                *air = !held;
            }
        }
    }
    air
}

/// The flat or round skin of face `face` of `body`.
pub(super) fn skin(body: &Body, face: usize) -> Option<Skin> {
    match face_surface(body, face)? {
        FaceSurface::Plane { normal, point } => Skin::new(arr(point), arr(normal.vec()), None),
        FaceSurface::Cylinder { origin, axis, radius } => Skin::new(arr(origin), arr(axis.vec()), Some(radius)),
        _ => None,
    }
}

/// Whether two skins are one.
pub(super) fn alike(a: &Skin, b: &Skin) -> bool {
    [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].into_iter().all(|at| a.place(b.at(at))[2].abs() <= END_FIT) && (a.turn() - b.turn()).abs() <= END_FIT
}
