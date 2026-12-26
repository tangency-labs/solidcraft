//! Weld beads (#15131): display only, for the Welds folder, built and drawn by the engine
//! (`solidcraft_engine::weld_beads`) where each weld's picks' names find its parts, through the
//! one builder ([`crate::weld_build::build_weld`]). The model's state never holds them, so mass
//! properties, assembly mass and exports leave them out; they become bodies of the model only
//! through "Convert to Bodies" (`weld.to_bodies`, #24180 W78), when the user asks for it.
//!
//! What the design itself knows of them: the colour they are shown in ([`BEAD_COLOR`]), and the
//! rigid motion that carries a weld's beads along with its parts moved as one, a weldment moved
//! with no build ([`carried_motion`]).

use std::collections::BTreeSet;

use crate::weld::WeldSettings;
use cad_values::Vec3;

use crate::{Mat, ModelBody, ModelState};

/// The colour a weld bead is shown in (sRGB, 0–1): a dark bronze, apart from the default grey of
/// the parts.
pub const BEAD_COLOR: [f32; 3] = [0.70, 0.45, 0.22];

/// The one rigid motion that took every part weld `settings` names from `was` to `now`, each the
/// same part moved and its shape as it was: the weld's beads moved by it are its beads on `now`,
/// with no build (#24180: a weldment moved as one). `None` when a pick names no part, a part is
/// missing or changed, or the parts moved apart.
pub fn carried_motion(settings: &WeldSettings, was: &ModelState, now: &ModelState) -> Option<Mat> {
    let names: BTreeSet<&str> = settings.picks.values().flatten().map(|p| p.body.as_deref()).collect::<Option<_>>()?;
    let mut motion: Option<Mat> = None;
    for name in names {
        let m = moved_from(now.body(name)?, was.body(name)?)?;
        match &motion {
            None => motion = Some(m),
            Some(first) if same_motion(first, &m) => {}
            Some(_) => return None,
        }
    }
    motion
}

/// The rigid motion that takes part `was` to `now` when `now` is `was` moved and nothing else: a
/// placement of the same solid elsewhere ([`ModelBody::display_moved_from`]), or a body a Move
/// moved in place (the Move carries its support frame), every vertex checked to lie where the
/// motion takes `was`'s and its faces to be the same shape: the same volume, area and centre
/// (moved), so an edit of a face's surface alone (a spline's inner point, its ends kept) is not
/// taken for a move.
fn moved_from(now: &ModelBody, was: &ModelBody) -> Option<Mat> {
    if let Some(m) = now.display_moved_from(was) {
        return Some(m);
    }
    let m = crate::mat_mul(&now.support_frame(), &crate::mat_inverse(&was.support_frame())?);
    let (a, b) = (&was.body, &now.body);
    let n = a.vertex_count();
    if n == 0 || n != b.vertex_count() || a.face_count() != b.face_count() {
        return None;
    }
    let lies_at = |p: Vec3, q: Vec3| {
        let p = crate::apply_point(&m, p);
        [(p.x, q.x), (p.y, q.y), (p.z, q.z)].iter().all(|(u, v)| (u - v).abs() <= SAME * (1.0 + v.abs()))
    };
    if !(0..n).all(|i| a.vertex_point(i).zip(b.vertex_point(i)).is_some_and(|(p, q)| lies_at(p, q))) {
        return None;
    }
    let (Ok(before), Ok(after)) = (solidcraft_kernel::measure_mass(a), solidcraft_kernel::measure_mass(b)) else { return None };
    let size = before.bbox.diagonal().max(1.0);
    let same = |u: f64, v: f64, unit: f64| (u - v).abs() <= SAME_SHAPE * unit;
    let centre = crate::apply_point(&m, before.centroid);
    let centred = [(centre.x, after.centroid.x), (centre.y, after.centroid.y), (centre.z, after.centroid.z)].iter().all(|(u, v)| same(*u, *v, size));
    (centred && same(before.volume, after.volume, size * size * size) && same(before.area, after.area, size * size)).then_some(m)
}

/// How near a moved part's volume, area and centre count as the same as before, relative to its
/// size (its box's diagonal, cubed and squared): numerical integration of the same solid in
/// another place, far below a changed surface's difference.
const SAME_SHAPE: f64 = 1e-7;

/// How near two coordinates or matrix entries count as the same, relative to their size: rounding
/// of one rigid motion worked out two ways, far below any bead's accuracy.
const SAME: f64 = 1e-9;

fn same_motion(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= SAME * (1.0 + x.abs()))
}
