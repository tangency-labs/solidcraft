//! Associative manual centre lines: through two named model points, or between two named straight
//! edges (their midline when parallel, else the line halving the angle between them).

use std::sync::Arc;

use cad_geom::line_pair::{NoCentre, centre_between};
use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::prelude::*;

use super::by_id::Record;
use super::centre_mark::{ends_on_paper, set_end};
use super::dimension::{Lookup, ModelEdge, ModelPoint, Reference, Status, check_edge, check_point};
use super::{Drawing, require};
use crate::{DocError, Document, Model, Result, ids};

/// Maximum number of manual centre lines in one drawing.
pub const MAX_CENTRE_LINES: usize = 10_000;

/// A centre line, extending beyond each of its ends on paper. Read and written through its saved
/// shape (`Stored`), so a line through points saves exactly as it always has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct CentreLine {
    pub id: u64,
    pub view: u64,
    /// What the line runs between.
    pub runs: LineEnds,
    pub overshoot_mm: f64,
    /// Each end's own extension beyond its point, in millimetres on paper, in [`ENDS`] order. Saved
    /// only when the two differ; otherwise both run `overshoot_mm` past their points.
    pub end_overshoot_mm: Option<[f64; 2]>,
}

/// What a centre line runs between, found again on the model each time it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum LineEnds {
    /// From point `a` to point `b`, such as two hole centres.
    Points { a: ModelPoint, b: ModelPoint },
    /// Between straight edges `a` and `b` as its view sees them: the line midway between them when
    /// they are parallel, else the line halving the angle between them, over the length both share
    /// along it ([`centre_between`]).
    Between { a: ModelEdge, b: ModelEdge },
}

impl LineEnds {
    /// The model references the line depends on: its points' or its two edges.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            LineEnds::Points { a, b } => a.references().into_iter().chain(b.references()).collect(),
            LineEnds::Between { a, b } => vec![Reference::Edge(a), Reference::Edge(b)],
        }
    }
}

/// A centre line as it is saved: `a` and `b` at the top level for a line through points, as every
/// release has written them, or `between` for a line between edges, which a release before it sets
/// aside and keeps.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    #[serde(with = "crate::ids")]
    id: u64,
    #[serde(with = "crate::ids")]
    view: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<ModelPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    b: Option<ModelPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    between: Option<[ModelEdge; 2]>,
    overshoot_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_overshoot_mm: Option<[f64; 2]>,
}

impl TryFrom<Stored> for CentreLine {
    type Error = DocError;

    fn try_from(s: Stored) -> Result<CentreLine> {
        let runs = match (s.a, s.b, s.between) {
            (Some(a), Some(b), None) => LineEnds::Points { a, b },
            (None, None, Some([a, b])) => LineEnds::Between { a, b },
            _ => {
                return Err(DocError::Invalid(
                    "a centre line runs through points `a` and `b` or between the edges `between`, one or the other".into(),
                ));
            }
        };
        Ok(CentreLine { id: s.id, view: s.view, runs, overshoot_mm: s.overshoot_mm, end_overshoot_mm: s.end_overshoot_mm })
    }
}

impl From<CentreLine> for Stored {
    fn from(line: CentreLine) -> Stored {
        let (a, b, between) = match line.runs {
            LineEnds::Points { a, b } => (Some(a), Some(b), None),
            LineEnds::Between { a, b } => (None, None, Some([a, b])),
        };
        Stored { id: line.id, view: line.view, a, b, between, overshoot_mm: line.overshoot_mm, end_overshoot_mm: line.end_overshoot_mm }
    }
}

/// A centre line's ends, as [`CentreLine::end_overshoot_mm`] orders them: past `a`, then past `b`.
/// They are also the names the edit command takes.
pub const ENDS: [&str; 2] = ["a", "b"];

/// Why a centre line whose ends coincide in its view isn't drawn, and a leader on it has no middle.
pub(super) const COINCIDE: &str = "the centre-line endpoints coincide in the view";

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
    /// Resolve each line's two ends in its view (`ends_in_view`) and reject a line whose ends
    /// coincide there.
    pub fn resolve_centre_lines(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let line = drawing.centre_line(*id).ok_or_else(|| DocError::Unknown(format!("centre line {}", ids::encode(*id))))?;
                let basis = drawing.resolve_view(line.view)?.basis;
                // A centre line names no crossing ([`ModelPoint::Crossing`]): it reads no section's cut.
                let found = ends_in_view(&mut lookup, &line.runs, &basis).and_then(|(points, exact)| {
                    if !solidcraft_feature_drawing::ops::paper_gaps::projected_endpoints_are_distinct(basis, points) {
                        Err(Status::Unmeasurable(COINCIDE.into()))
                    } else {
                        Ok((points, exact))
                    }
                });
                Ok(match found {
                    Ok((points, exact)) => Resolved { status: Status::Ok, points: Some(points), exact },
                    Err(status) => Resolved { status, points: None, exact: false },
                })
            })
            .collect()
    }

    /// The centre line view `view` has already where one between `runs` would lie: its ends where
    /// theirs are in the view, either way round. None when there is none, or `runs` isn't found.
    pub fn centre_line_there(&self, model: &Model, drawing: &Drawing, view: u64, runs: &LineEnds) -> Option<u64> {
        let basis = drawing.resolve_view(view).ok()?.basis;
        let mut lookup = Lookup::new(self, model);
        let mut seen = |runs: &LineEnds| ends_in_view(&mut lookup, runs, &basis).ok().map(|(ends, _)| ends.map(|p| basis.to_local(p)));
        let [a, b] = seen(runs)?;
        let meet = |p: Vec2, q: Vec2| p.dist(q) <= solidcraft_geom::LINEAR_TOL;
        let there = |[p, q]: [Vec2; 2]| meet(a, p) && meet(b, q) || meet(a, q) && meet(b, p);
        drawing.centre_lines.iter().find(|line| line.view == view && seen(&line.runs).is_some_and(there)).map(|line| line.id)
    }
}

/// The two ends `runs` names in the design's frame, for the view through `basis`, and whether exact
/// history found them all. A line between edges reads each edge as the straight line it is (an
/// Angle dimension's read, [`Lookup::line`]) and lies in the view's plane, cut to the length the
/// edges share there, within the larger of their bodies' tolerances. A dimension to the line or one
/// of its ends reads it here too.
pub(super) fn ends_in_view(lookup: &mut Lookup<'_>, runs: &LineEnds, basis: &Plane) -> std::result::Result<([Vec3; 2], bool), Status> {
    ends_found(lookup, runs, basis).map(|(ends, _, exact)| (ends, exact))
}

/// [`ends_in_view`]'s two ends, with whether each is a point of the model in 3D: a projected
/// crossing of two skew edges is met only on paper, and so is each end of a line between edges,
/// which lies in the view's plane. A dimension to one end measures true distances only from one
/// that is.
pub(super) fn ends_found(lookup: &mut Lookup<'_>, runs: &LineEnds, basis: &Plane) -> std::result::Result<([Vec3; 2], [bool; 2], bool), Status> {
    match runs {
        LineEnds::Points { a, b } => {
            let a = lookup.point(a, Some(basis), None, None)?;
            let b = lookup.point(b, Some(basis), None, None)?;
            Ok(([a.at, b.at], [a.in_3d, b.in_3d], a.exact && b.exact))
        }
        LineEnds::Between { a, b } => {
            let (line_a, exact_a) = lookup.line(a, basis)?;
            let (line_b, exact_b) = lookup.line(b, basis)?;
            let tol = lookup.tolerance(a)?.max(lookup.tolerance(b)?);
            let flat = |line: [Vec3; 2]| line.map(|p| basis.to_local(p));
            let named = |edge: usize| if edge == 0 { &a.name } else { &b.name };
            let found = centre_between(flat(line_a), flat(line_b), tol).map_err(|why| {
                Status::Unmeasurable(match why {
                    NoCentre::NotFinite => "the edges lie too far out for a centre line between them".into(),
                    NoCentre::EndOn(edge) => format!("edge `{}` is seen end on", named(edge)),
                    NoCentre::OneLine => "the edges lie on one line".into(),
                    NoCentre::NoOverlap => "the edges don't overlap".into(),
                    NoCentre::MiddleOnCrossing(edge) => format!("edge `{}` has its middle where the edges cross", named(edge)),
                })
            })?;
            Ok((found.map(|p| basis.to_world(p)), [false; 2], exact_a && exact_b))
        }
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
            match &line.runs {
                LineEnds::Points { a, b } => {
                    check_point(a)?;
                    check_point(b)?;
                }
                LineEnds::Between { a, b } => {
                    check_edge(a)?;
                    check_edge(b)?;
                    require(a != b, || "it names one edge twice".into())?;
                }
            }
            require(line.overshoot_mm.is_finite() && (0.0..=MAX_SIDE_MM).contains(&line.overshoot_mm), || {
                format!("centre-line paper overshoot is 0 to {MAX_SIDE_MM} mm")
            })?;
            require(ends_on_paper(&line.ends()), || format!("each of its ends' paper overshoots is 0 to {MAX_SIDE_MM} mm"))
        })
    }
}
