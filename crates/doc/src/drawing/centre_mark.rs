//! Saved intent for manual centre marks. Geometry and reference resolution are derived separately.

use std::sync::Arc;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;

use super::by_id::Record;
use super::dimension::{Lookup, ModelEdge, Status, check_edge};
use super::{Drawing, require};
use crate::{DocError, Document, Model, Result, ids};

/// Maximum number of manual centre marks in a drawing.
pub const MAX_CENTRE_MARKS: usize = 10_000;

/// A manual mark attached to an edge of the model shown in a view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentreMark {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub edge: ModelEdge,
    /// Extension beyond the circle at each end, in millimetres on paper.
    pub overshoot_mm: f64,
    /// Each arm's own extension beyond the circle, in millimetres on paper, in [`ARMS`] order. Saved
    /// only when the arms differ; otherwise every arm runs `overshoot_mm` past the circle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_overshoot_mm: Option<[f64; 4]>,
}

/// A centre mark's arms, as [`CentreMark::end_overshoot_mm`] orders them: out from the centre along
/// the sheet's +x, +y, -x and -y, as the mark is drawn. They are also the names the edit command takes.
pub const ARMS: [&str; 4] = ["+x", "+y", "-x", "-y"];

impl CentreMark {
    /// How far each arm runs past the circle on paper, in [`ARMS`] order.
    pub fn ends(&self) -> [f64; 4] {
        self.end_overshoot_mm.unwrap_or([self.overshoot_mm; 4])
    }

    /// Arm `arm` (an index of [`ARMS`]) set to run `value` past the circle; the others keep theirs.
    pub fn set_end(&mut self, arm: usize, value: f64) {
        (self.overshoot_mm, self.end_overshoot_mm) = set_end(self.overshoot_mm, self.end_overshoot_mm, arm, value);
    }
}

/// End `end` of `N` set to `value`, from a record's shared overshoot and its ends' own, as the
/// record's two fields again. When every end then runs as far, that is the shared overshoot and the
/// ends have none of their own: a record evened out again saves as before, and the last release
/// reads it. An `end` past the last changes nothing.
pub(super) fn set_end<const N: usize>(shared: f64, own: Option<[f64; N]>, end: usize, value: f64) -> (f64, Option<[f64; N]>) {
    let mut ends = own.unwrap_or([shared; N]);
    if let Some(slot) = ends.get_mut(end) {
        *slot = value;
    }
    match ends.first() {
        Some(&first) if ends.iter().all(|&each| each == first) => (first, None),
        _ => (shared, Some(ends)),
    }
}

/// Whether each of a record's end overshoots is finite and from 0 to [`MAX_SIDE_MM`].
pub(super) fn ends_on_paper(ends: &[f64]) -> bool {
    ends.iter().all(|end| end.is_finite() && (0.0..=MAX_SIDE_MM).contains(end))
}

impl Record for CentreMark {
    fn id(&self) -> u64 {
        self.id
    }
}

/// A resolved circular edge, with the two distances to its projected rim before scaling.
pub(super) struct MarkCircle {
    pub centre: Vec3,
    pub radius: f64,
    pub projected_radii: [f64; 2],
    pub exact: bool,
}

/// Current model geometry, not saved in the drawing. The centre is in the design frame and the
/// radius is in model millimetres. A missing or ambiguous edge keeps its status and no geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub status: Status,
    pub centre: Option<Vec3>,
    pub radius_mm: Option<f64>,
    /// Distances along sheet x and y to the projected rim, in model mm before view scale.
    pub projected_radii_mm: Option<[f64; 2]>,
    pub exact: bool,
}

impl Document {
    /// Resolve a named rim or open arc, including an oblique projection of the arc's centre.
    pub fn resolve_centre_marks(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let mark = drawing.centre_mark(*id).ok_or_else(|| DocError::Unknown(format!("centre mark {}", ids::encode(*id))))?;
                let basis = drawing.resolve_view(mark.view)?.drawn();
                let found = lookup.mark_circle(&mark.edge, &basis);
                Ok(match found {
                    Ok(mark) => Resolved {
                        status: Status::Ok,
                        centre: Some(mark.centre),
                        radius_mm: Some(mark.radius),
                        projected_radii_mm: Some(mark.projected_radii),
                        exact: mark.exact,
                    },
                    Err(status) => Resolved { status, centre: None, radius_mm: None, projected_radii_mm: None, exact: false },
                })
            })
            .collect()
    }
}

impl Drawing {
    /// Add marks in id order, like drawing dimensions.
    pub fn add_centre_marks(&mut self, marks: impl IntoIterator<Item = Arc<CentreMark>>) {
        self.centre_marks.add(marks);
    }

    pub fn centre_mark(&self, id: u64) -> Option<&CentreMark> {
        self.centre_marks.by_id(id)
    }

    pub fn centre_mark_index(&self, id: u64) -> Option<usize> {
        self.centre_marks.index_of(id)
    }

    pub(super) fn check_centre_marks(&self) -> Result<()> {
        self.centre_marks.check(MAX_CENTRE_MARKS, "centre mark", |mark| self.check_centre_mark(mark))
    }

    fn check_centre_mark(&self, mark: &CentreMark) -> Result<()> {
        require(self.view(mark.view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(mark.view)))?;
        check_edge(&mark.edge)?;
        require(mark.overshoot_mm.is_finite() && (0.0..=MAX_SIDE_MM).contains(&mark.overshoot_mm), || {
            format!("its paper overshoot is 0 to {MAX_SIDE_MM} mm")
        })?;
        require(ends_on_paper(&mark.ends()), || format!("each of its arms' paper overshoots is 0 to {MAX_SIDE_MM} mm"))
    }
}

#[cfg(test)]
#[path = "centre_mark_tests.rs"]
mod tests;
