//! Associative manual centre lines between two named model points, or on a flat pattern view between
//! two round cut-outs.

use std::sync::Arc;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;

use super::by_id::Record;
use super::centre_mark::{MODEL_ON_FLAT, ends_on_paper, set_end};
use super::dimension::{Lookup, ModelPoint, Reference, Status, check_point};
use super::flat_ref::FlatRef;
use super::{Drawing, require};
use crate::{DocError, Document, Model, Result, ids};

/// Maximum number of manual centre lines in one drawing.
pub const MAX_CENTRE_LINES: usize = 10_000;

/// A point a centre line runs through: one of the model, or on a flat pattern view the centre of a
/// round cut-out of the flat the view draws (#39212). A model point is saved as lines have always
/// saved theirs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CentrePoint {
    Model(ModelPoint),
    /// A round cut-out ([`FlatRef::Hole`]) of the flat of the view's own body.
    Flat(FlatRef),
}

impl From<ModelPoint> for CentrePoint {
    fn from(point: ModelPoint) -> CentrePoint {
        CentrePoint::Model(point)
    }
}

impl CentrePoint {
    /// The model references it depends on; none for a flat's cut-out, which names nothing of the model.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            CentrePoint::Model(point) => point.references(),
            CentrePoint::Flat(_) => Vec::new(),
        }
    }
}

/// A line connecting projected named points and extending beyond each on paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentreLine {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub a: CentrePoint,
    pub b: CentrePoint,
    pub overshoot_mm: f64,
    /// Each end's own extension beyond its point, in millimetres on paper, in [`ENDS`] order. Saved
    /// only when the two differ; otherwise both run `overshoot_mm` past their points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_overshoot_mm: Option<[f64; 2]>,
}

/// A centre line's ends, as [`CentreLine::end_overshoot_mm`] orders them: past `a`, then past `b`.
/// They are also the names the edit command takes.
pub const ENDS: [&str; 2] = ["a", "b"];

impl CentreLine {
    /// How far each end runs past its point on paper, in [`ENDS`] order.
    pub fn ends(&self) -> [f64; 2] {
        self.end_overshoot_mm.unwrap_or([self.overshoot_mm; 2])
    }

    /// End `end` (an index of [`ENDS`]) set to run `value` past its point; the other keeps its own.
    pub fn set_end(&mut self, end: usize, value: f64) {
        (self.overshoot_mm, self.end_overshoot_mm) = set_end(self.overshoot_mm, self.end_overshoot_mm, end, value);
    }
}

impl Record for CentreLine {
    fn id(&self) -> u64 {
        self.id
    }
}

/// Current points and status, derived from the model rather than saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub status: Status,
    pub points: Option<[Vec3; 2]>,
    pub exact: bool,
}

impl Document {
    /// Resolve both points and reject a line whose ends coincide in its view.
    pub fn resolve_centre_lines(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let line = drawing.centre_line(*id).ok_or_else(|| DocError::Unknown(format!("centre line {}", ids::encode(*id))))?;
                let view = drawing.resolve_view(line.view)?;
                let basis = view.basis;
                let mut end = |point: &CentrePoint| -> std::result::Result<(Vec3, bool), Status> {
                    match point {
                        CentrePoint::Flat(hole) => lookup.flat_hole(&view, hole).map(|(centre, _)| (centre, true)),
                        CentrePoint::Model(_) if view.flat.is_some() => Err(Status::Unmeasurable(MODEL_ON_FLAT.into())),
                        // A centre line names no crossing ([`ModelPoint::Crossing`]): it reads no section's cut.
                        CentrePoint::Model(point) => lookup.point(point, Some(&basis), None, None).map(|found| (found.at, found.exact)),
                    }
                };
                let ends = end(&line.a).and_then(|a| Ok((a, end(&line.b)?)));
                let found = ends.and_then(|((a, exact_a), (b, exact_b))| {
                    if !solidcraft_feature_drawing::ops::paper_gaps::projected_endpoints_are_distinct(basis, [a, b]) {
                        Err(Status::Unmeasurable("the centre-line endpoints coincide in the view".into()))
                    } else {
                        Ok(([a, b], exact_a && exact_b))
                    }
                });
                Ok(match found {
                    Ok((points, exact)) => Resolved { status: Status::Ok, points: Some(points), exact },
                    Err(status) => Resolved { status, points: None, exact: false },
                })
            })
            .collect()
    }
}

impl Drawing {
    pub fn add_centre_lines(&mut self, lines: impl IntoIterator<Item = Arc<CentreLine>>) {
        self.centre_lines.add(lines);
    }

    pub fn centre_line(&self, id: u64) -> Option<&CentreLine> {
        self.centre_lines.by_id(id)
    }

    pub fn centre_line_index(&self, id: u64) -> Option<usize> {
        self.centre_lines.index_of(id)
    }

    pub(super) fn check_centre_lines(&self) -> Result<()> {
        self.centre_lines.check(MAX_CENTRE_LINES, "centre line", |line| {
            require(self.view(line.view).is_some(), || "names a missing view".into())?;
            for end in [&line.a, &line.b] {
                match end {
                    CentrePoint::Model(point) => check_point(point)?,
                    CentrePoint::Flat(hole) => self.check_flat_hole(line.view, hole)?,
                }
            }
            require(line.overshoot_mm.is_finite() && (0.0..=MAX_SIDE_MM).contains(&line.overshoot_mm), || {
                format!("centre-line paper overshoot is 0 to {MAX_SIDE_MM} mm")
            })?;
            require(ends_on_paper(&line.ends()), || format!("each of its ends' paper overshoots is 0 to {MAX_SIDE_MM} mm"))
        })
    }
}
