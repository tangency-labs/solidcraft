//! A projection weld's projections as the builder takes them, and which way long ones lie (W15).

use solidcraft_kernel::picks::{edge_closest_point, edge_distance, face_edge_indices};
use solidcraft_kernel::{Body, affine};

use super::{Result, TOUCH, WeldBuildRefusal, vsub};
use crate::weld::WeldSettings;
use crate::weld_projected::ProjectionForm;
use crate::weld_projection::{ProjectionRefusal, ProjectionShape};

/// Said where long or ring projections are drawn by their marks alone.
pub(super) const NO_DIMPLE: &str =
    "The dimple of a long or a ring projection could not be built on this curved face: its marks are drawn without it.";

/// The shape of the projections of `s`, of size `d`, on face `face` of `body`, the first of them at `at`.
pub(super) fn shape(s: &WeldSettings, body: &Body, face: usize, at: [f64; 3], d: f64) -> Result<ProjectionShape> {
    Ok(match s.projection {
        None => ProjectionShape::Round { d1: d },
        Some(ProjectionForm::Ring { inner }) => ProjectionShape::Ring { d1: d, di: inner },
        Some(ProjectionForm::Long { length, angle }) => {
            ProjectionShape::Elongated { b1: d, l1: length, along: along_nearest_edge(body, face, at, angle)? }
        }
    })
}

/// The direction in face `face` of `body` at `at` that is `angle` degrees off the face's edge nearest to `at`, a straight
/// one or a curved one where it comes nearest. Read from the part, so it goes with it; the first of two edges as near.
fn along_nearest_edge(body: &Body, face: usize, at: [f64; 3], angle: f64) -> Result<[f64; 3]> {
    let none = WeldBuildRefusal::Picks("a long projection has no edge of its sheet to lie along");
    let mut nearest: Option<(f64, usize)> = None;
    for edge in face_edge_indices(body, face) {
        let Some(off) = edge_distance(body, edge, at.into())? else { continue };
        if nearest.is_none_or(|(least, _)| off < least - TOUCH) {
            nearest = Some((off, edge));
        }
    }
    let Some((_, edge)) = nearest else { return Err(none) };
    let Some(foot) = edge_closest_point(body, edge, at.into())? else { return Err(none) };
    let up = body.face_normal_at(face, at.into())?.ok_or(WeldBuildRefusal::Picks("the spot's place is not on the face picked"))?;
    // square to the shortest way to an edge is along it
    let turn = affine::rotation(at, [up.x, up.y, up.z], (angle + 90.0).to_radians()).map_err(ProjectionRefusal::from)?;
    Ok(vsub(affine::apply_point(&turn, [foot.x, foot.y, foot.z]), at))
}
