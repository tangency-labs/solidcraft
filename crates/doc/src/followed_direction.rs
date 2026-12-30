//! A direction picked on an edge, a sketch line or an axis and saved with it, so the feature follows
//! it (#39321): the directions of a rectangular pattern, a sweep's orientation, and the direction of
//! a ruled surface and of a split by a sketch. The vector saved beside the reference is the direction
//! as it was when picked. It says which way along the line the feature goes, because an edge has no
//! direction of its own.
use cad_values::Vec3;

use crate::construct::GeoRef;
use crate::{Dir, Document, FeatureKind, ModelState, PatternKind, Result};

/// The direction `saved` as the line `followed` it was picked on runs now, in the coordinates of
/// `component`. Without a reference it is the vector itself, which stays as it was given: every
/// design saved before this has none. A line that is gone is an error naming it, never the old
/// direction.
pub fn resolve(doc: &Document, st: &ModelState, component: u64, saved: Dir, followed: Option<&GeoRef>) -> Result<Dir> {
    let Some(line) = followed else { return Ok(saved) };
    let placed = crate::eval::construction_state(doc, st, component)?;
    let (_, along) = crate::construct::model_axis_in(Some(doc), &placed, line, component)?;
    Ok(Dir(towards(along, saved.0)))
}

/// `along` or its opposite, whichever goes the way of `sense`; `along` where they are square.
pub fn towards(along: Vec3, sense: Vec3) -> Vec3 {
    cad_geom::vector::with_sense_of(along.into(), sense.into(), f64::MIN_POSITIVE).map_or(along, Vec3::from)
}

impl FeatureKind {
    /// The lines of the model this feature's directions follow, in the order of the directions.
    pub fn followed_directions(&self) -> impl Iterator<Item = &GeoRef> {
        let lines = match self {
            FeatureKind::Pattern { pattern: PatternKind::Rectangular { dir1_ref, dir2_ref, .. }, .. } => [dir1_ref.as_deref(), dir2_ref.as_deref()],
            FeatureKind::Sweep { orientation_ref: line, .. }
            | FeatureKind::SurfaceSweep { orientation_ref: line, .. }
            | FeatureKind::SurfaceRuled { direction_ref: line, .. }
            | FeatureKind::SplitFace { direction_ref: line, .. } => [line.as_ref(), None],
            _ => [None, None],
        };
        lines.into_iter().flatten()
    }

    /// [`Self::followed_directions`], to change them.
    pub fn followed_directions_mut(&mut self) -> impl Iterator<Item = &mut GeoRef> {
        let lines = match self {
            FeatureKind::Pattern { pattern: PatternKind::Rectangular { dir1_ref, dir2_ref, .. }, .. } => {
                [dir1_ref.as_deref_mut(), dir2_ref.as_deref_mut()]
            }
            FeatureKind::Sweep { orientation_ref: line, .. }
            | FeatureKind::SurfaceSweep { orientation_ref: line, .. }
            | FeatureKind::SurfaceRuled { direction_ref: line, .. }
            | FeatureKind::SplitFace { direction_ref: line, .. } => [line.as_mut(), None],
            _ => [None, None],
        };
        lines.into_iter().flatten()
    }
}
