//! Saved intent for manual centre marks, and the style a drawing draws its centre marks and lines in.
//! Geometry and reference resolution are derived separately.

use std::sync::Arc;

use cad_geom::circle_points::{cross_turn, slot_reach, turned_plane};
use cad_geom::loop_lines::same_way;
use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::prelude::*;

use super::by_id::Record;
use super::dimension::{BodyPoint, EdgeEnd, Lookup, ModelEdge, Status, check_edge};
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
    /// The straight edge the mark lies along, turning with it as the model changes; none for a mark
    /// on the sheet's axes. Saved only when set, so a mark on the axes saves as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<ModelEdge>,
    /// For a mark on a whole slot (#38838), the edge name of its other round end, on the same body as
    /// `edge`: the mark is halfway between the two ends, lies along the slot and reaches its outline.
    /// None for a mark on one circle or arc, which saves as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
}

/// A centre mark's arms, as [`CentreMark::end_overshoot_mm`] orders them: out from the centre along
/// the mark's own +x, +y, -x and -y, as the mark is drawn. The mark's axes are the sheet's, or for a
/// mark that lies along an edge ([`CentreMark::along`]) or a slot ([`CentreMark::slot`]) that one's
/// way nearest the sheet's +x and the way square to it. They are also the names the edit command
/// takes.
pub const ARMS: [&str; 4] = ["+x", "+y", "-x", "-y"];

/// How a drawing draws its centre marks and centre lines ([`Drawing::centre_style`]). Each length is
/// in millimetres on paper, whatever a view's scale.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentreStyle {
    /// How far an automatic centre mark runs past its circle, and an automatic centre line past its
    /// ends. A new mark or line from the Center Mark or Center Line tool starts at it; a manual one
    /// keeps its own overshoot after that.
    pub extension_mm: f64,
    /// The gap between a centre mark's small cross and its arms. None: one stroke each way through
    /// the centre.
    pub gap_mm: f64,
    /// The small cross at a centre mark's centre, end to end, drawn once the mark has a gap.
    pub mark_mm: f64,
    /// The break each side of a dimension's line or text that a centre mark or line crosses.
    pub break_mm: f64,
    /// What of a dimension breaks a centre mark or line that crosses it. Saved only when not the
    /// default, its lines and text.
    #[serde(default, skip_serializing_if = "CentreBreaks::is_default")]
    pub breaks: CentreBreaks,
    /// Whether every other annotation that carries text breaks a centre mark or line that crosses
    /// it too, as a dimension's text does: notes, balloons, GD&T frames and datum boxes, view labels,
    /// detail and section letters, placed symbols' text and revision tags (not tables). Saved only
    /// when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub break_at_text: bool,
}

/// What of a dimension breaks a centre mark or line that crosses it ([`CentreStyle::breaks`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CentreBreaks {
    /// Its lines and its text, as every drawing broke them before there was a choice.
    #[default]
    TextAndLines,
    /// Its text only: a centre line runs on through a dimension line.
    Text,
}

impl CentreBreaks {
    fn is_default(&self) -> bool {
        *self == Self::TextAndLines
    }
}

impl CentreStyle {
    /// Today's look, what a drawing with no style of its own draws: each mark and automatic line
    /// 2 mm past its circle or ends, one stroke each way through the centre, broken 1 mm each side of
    /// a dimension's line or text it crosses and at nothing else. The mark size shows only once a gap
    /// is set.
    pub const DEFAULT: Self =
        Self { extension_mm: 2.0, gap_mm: 0.0, mark_mm: 3.0, break_mm: 1.0, breaks: CentreBreaks::TextAndLines, break_at_text: false };

    /// Its lengths, each checked the same way.
    fn lengths(&self) -> [f64; 4] {
        [self.extension_mm, self.gap_mm, self.mark_mm, self.break_mm]
    }
}

impl CentreMark {
    /// How far each arm runs past the circle on paper, in [`ARMS`] order.
    pub fn ends(&self) -> [f64; 4] {
        self.end_overshoot_mm.unwrap_or([self.overshoot_mm; 4])
    }

    /// Its arms once the view is seen as `to` takes directions on the sheet: each arm's own length goes
    /// to the arm that now points where it did, or for a turn that isn't a quarter, nearest there.
    pub(super) fn carry_arms(&mut self, to: impl Fn(Vec2) -> Vec2) {
        let Some(own) = self.end_overshoot_mm else { return };
        let (x, y) = (to(Vec2::X), to(Vec2::Y));
        // The arm +x goes to, then the others round from it, the other way round in a mirrored picture.
        let first = match (x.x.abs() >= x.y.abs(), x.x >= 0.0, x.y >= 0.0) {
            (true, true, _) => 0,
            (true, false, _) => 2,
            (false, _, true) => 1,
            (false, _, false) => 3,
        };
        let step = if same_way(x.perp(), y) { 1 } else { 3 };
        let mut ends = own;
        for (arm, length) in own.into_iter().enumerate() {
            if let Some(end) = ends.get_mut((first + arm * step) % ARMS.len()) {
                *end = length;
            }
        }
        self.end_overshoot_mm = Some(ends);
    }

    /// Arm `arm` (an index of [`ARMS`]) set to run `value` past the circle; the others keep theirs.
    pub fn set_end(&mut self, arm: usize, value: f64) {
        (self.overshoot_mm, self.end_overshoot_mm) = set_end(self.overshoot_mm, self.end_overshoot_mm, arm, value);
    }

    /// The other round end of the slot it marks ([`Self::slot`]), as an edge of its own.
    fn other_end(&self) -> Option<ModelEdge> {
        self.slot.as_ref().map(|name| ModelEdge { name: name.clone(), ..self.edge.clone() })
    }

    /// The centre of the slot it marks, as a dimension names one; none for a mark on one circle.
    pub(super) fn slot_point(&self) -> Option<BodyPoint> {
        let other = self.slot.clone()?;
        let ModelEdge { body, origin_feature, name, path } = self.edge.clone();
        Some(BodyPoint {
            body,
            origin_feature,
            edges: vec![name, other],
            centre: false,
            end_of_first: Some(EdgeEnd::SlotCentre),
            extreme: None,
            extreme_along: None,
            path,
        })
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
    /// Distances along the mark's two arms to the projected rim, in model mm before view scale: along
    /// sheet x and y, or for a mark that lies along an edge, along its turned arms.
    pub projected_radii_mm: Option<[f64; 2]>,
    pub exact: bool,
    /// The straight edge the mark lies along ([`CentreMark::along`]) as its two ends in the design
    /// frame, or why the mark lies on the sheet's axes instead: the edge is lost, isn't straight, or
    /// is seen end on in the view. A slot's mark ([`CentreMark::slot`]) lies along the line between the
    /// centres of its two ends. None for a mark on the sheet's axes by choice.
    pub along: Option<std::result::Result<[Vec3; 2], Status>>,
}

impl Document {
    /// Resolve a named rim or open arc, including an oblique projection of the arc's centre. The edge
    /// a mark lies along is read as an Angle dimension reads a straight edge ([`Lookup::line`]).
    pub fn resolve_centre_marks(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let mark = drawing.centre_mark(*id).ok_or_else(|| DocError::Unknown(format!("centre mark {}", ids::encode(*id))))?;
                let basis = drawing.resolve_view(mark.view)?.drawn();
                let found = |mark: MarkCircle, along| Resolved {
                    status: Status::Ok,
                    centre: Some(mark.centre),
                    radius_mm: Some(mark.radius),
                    projected_radii_mm: Some(mark.projected_radii),
                    exact: mark.exact,
                    along,
                };
                let lost = |status, along| Resolved { status, centre: None, radius_mm: None, projected_radii_mm: None, exact: false, along };
                if let (Some(point), Some(other)) = (mark.slot_point(), mark.other_end()) {
                    return Ok(match slot_in_view(&mut lookup, &point, [&mark.edge, &other], &basis) {
                        Ok((slot, ends)) => found(slot, Some(Ok(ends))),
                        Err(status) => lost(status, None),
                    });
                }
                let along = mark.along.as_ref().map(|edge| along_in_view(&mut lookup, edge, &basis));
                // A mark turned to lie along an edge reaches an oblique rim along its own arms.
                let arms = match &along {
                    Some(Ok(ends)) => turned_plane(&basis, *ends),
                    _ => basis,
                };
                Ok(match lookup.mark_circle(&mark.edge, &arms) {
                    Ok(circle) => found(circle, along),
                    Err(status) => lost(status, along),
                })
            })
            .collect()
    }
}

/// The ends of straight edge `edge` in the design frame, when the view through `basis` sees it as a
/// line a mark can turn along: longer than its body's tolerance there ([`cross_turn`]).
fn along_in_view(lookup: &mut Lookup<'_>, edge: &ModelEdge, basis: &Plane) -> std::result::Result<[Vec3; 2], Status> {
    let (ends, _) = lookup.line(edge, basis)?;
    let tol = lookup.tolerance(edge)?;
    match cross_turn(ends.map(|p| basis.to_local(p)), tol) {
        Some(_) => Ok(ends),
        None => Err(Status::Unmeasurable(format!("edge `{}` is seen end on", edge.name))),
    }
}

/// The slot whose centre `point` names and whose round ends are `first` and `other`, in the view through `basis`:
/// its centre with how far each arm of a mark along it reaches, and the centres of its ends. Lost
/// when the two edges are no longer the ends of one slot, as a dimension to its centre is.
fn slot_in_view(
    lookup: &mut Lookup<'_>,
    point: &BodyPoint,
    [first, other]: [&ModelEdge; 2],
    basis: &Plane,
) -> std::result::Result<(MarkCircle, [Vec3; 2]), Status> {
    let (centre, exact) = lookup.corner(point)?;
    // An end cut into pieces is no slot's: nothing says that the two still bound one.
    for end in [first, other] {
        if !lookup.one_piece(end)? {
            return Err(Status::lost(format!("edge `{}` is no longer one round end of a slot", end.name)));
        }
    }
    let ends = [lookup.mark_circle(first, basis)?.centre, lookup.mark_circle(other, basis)?.centre];
    let arms = turned_plane(basis, ends);
    let round = lookup.mark_circle(first, &arms)?;
    let projected_radii = slot_reach(ends.map(|p| arms.to_local(p)), round.radius, round.projected_radii);
    Ok((MarkCircle { centre, radius: round.radius, projected_radii, exact: exact && round.exact }, ends))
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

    /// The style its centre marks and lines are drawn in: its own, else [`CentreStyle::DEFAULT`].
    pub fn centre_style(&self) -> CentreStyle {
        self.centre_style.unwrap_or(CentreStyle::DEFAULT)
    }

    /// Sets the style its centre marks and lines are drawn in. The default is kept as none, so a
    /// drawing set back to it saves as before.
    pub fn set_centre_style(&mut self, style: CentreStyle) {
        self.centre_style = (style != CentreStyle::DEFAULT).then_some(style);
    }

    pub(super) fn check_centre_style(&self) -> Result<()> {
        let Some(style) = &self.centre_style else { return Ok(()) };
        require(ends_on_paper(&style.lengths()), || format!("each length of the drawing's centre style is 0 to {MAX_SIDE_MM} mm"))
    }

    pub(super) fn check_centre_marks(&self) -> Result<()> {
        self.centre_marks.check(MAX_CENTRE_MARKS, "centre mark", |mark| self.check_centre_mark(mark))
    }

    fn check_centre_mark(&self, mark: &CentreMark) -> Result<()> {
        require(self.view(mark.view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(mark.view)))?;
        check_edge(&mark.edge)?;
        if let Some(along) = &mark.along {
            check_edge(along)?;
        }
        if let Some(other) = mark.other_end() {
            check_edge(&other)?;
            require(other.name != mark.edge.name, || "the two round ends of its slot are different edges".into())?;
            require(mark.along.is_none(), || "a slot's mark lies along its slot, not along another edge".into())?;
        }
        require(mark.overshoot_mm.is_finite() && (0.0..=MAX_SIDE_MM).contains(&mark.overshoot_mm), || {
            format!("its paper overshoot is 0 to {MAX_SIDE_MM} mm")
        })?;
        require(ends_on_paper(&mark.ends()), || format!("each of its arms' paper overshoots is 0 to {MAX_SIDE_MM} mm"))
    }
}

#[cfg(test)]
#[path = "centre_mark_tests.rs"]
mod tests;
