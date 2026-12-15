//! T-spline Surface (`surface.tspline`, #446): a sheet shaped by a cage of control points, whose
//! squares can be split in four and merged one at a time. The sheet is the control points' own
//! surface, built exactly (`kernel::tspline::sheet`), with no fitting step.
//!
//! What is saved is the T-spline itself, in its own frame ([`Definition::placement`], as a Form
//! keeps its cage): the knot values of its grid lines, the runs of grid edges present on them, and
//! one control point and weight per grid vertex. The maths of the cage is the kernel's, reached
//! through the kernel interface (`kernel::tspline`, kernel-api's `TSplines`), so another kernel can
//! answer it or refuse it; this module holds the saved form, its limits, its frame, and which edit a
//! command asks for.

use serde::{Deserialize, Serialize};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::tspline::{self as kt, TRun, TSplineDef, TSplineError};

use crate::forms::Placement;
use crate::{DocError, Result};

/// A square of the cage ([`Definition::squares`]): its middle in parameters, the surface's point
/// there and its outline as control point indices.
pub use solidcraft_kernel::tspline::CageSquare as Square;

/// The most spans a new grid may have each way.
pub const MAX_SPANS: usize = 64;
/// The most grid lines a saved T-spline may have each way (refining adds them).
pub const MAX_LINES: usize = 1024;
/// The most control points a saved T-spline may have.
pub const MAX_POINTS: usize = 1 << 14;
/// The most squares one split or merge takes.
pub const MAX_PICKS: usize = 1024;
/// The largest size and coordinate a T-spline takes, in millimetres (a placement's own bound).
pub const MAX_SIZE: f64 = 100_000.0;
/// The degrees a T-spline Surface may have: linear, or cubic with one hidden frame line at each
/// side, whose points follow the cage's edge ([`kt::edge_shares`]).
pub const DEGREES: [usize; 2] = [1, 3];

/// A run of grid edges on one grid line, by line indices: along the column `line` (constant s)
/// from row `from` to row `to`, or along the row `line` (constant t) from column `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Run {
    /// `[line, from, to]` on a column.
    Column([usize; 3]),
    /// `[line, from, to]` on a row.
    Row([usize; 3]),
}

/// A saved T-spline: its frame, degrees, grid and control points. Every field is always written,
/// so an edit that sets the definition replaces it whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// The frame the grid and its points are in.
    pub placement: Placement,
    /// The degrees along s and t: odd.
    pub degree: [usize; 2],
    /// The knot values of the columns.
    pub s: Vec<f64>,
    /// The knot values of the rows.
    pub t: Vec<f64>,
    /// The grid edges present, as runs along lines.
    pub runs: Vec<Run>,
    /// One control point per grid vertex, in the T-mesh's vertex order (row by row), in the frame.
    pub points: Vec<Vec3>,
    /// One positive weight per control point.
    pub weights: Vec<f64>,
}

fn invalid(m: impl Into<String>) -> DocError {
    DocError::Invalid(m.into())
}

fn spline_err(e: TSplineError) -> DocError {
    invalid(format!("T-spline: {e}"))
}

impl Definition {
    /// A flat cage of `spans` squares over `size` (width along the frame's x axis, height along its
    /// y axis), its corner at the frame's origin, degree `degree` both ways ([`kt::flat_cage`]:
    /// the cage's points even, the sheet exactly the rectangle).
    pub fn flat(placement: Placement, size: [f64; 2], spans: [usize; 2], degree: usize) -> Result<Definition> {
        placement.validate()?;
        if !DEGREES.contains(&degree) {
            return Err(invalid(format!("the degree must be 1 or 3, not {degree}")));
        }
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w <= MAX_SIZE)) {
            return Err(invalid(format!("the size must be more than 0 and at most {MAX_SIZE} mm each way")));
        }
        if spans.iter().any(|n| !(1..=MAX_SPANS).contains(n)) {
            return Err(invalid(format!("the spans must be 1 to {MAX_SPANS} each way")));
        }
        let ts = kt::flat_cage(size, spans, degree).map_err(spline_err)?;
        Definition::from_local(placement, ts)
    }

    /// The saved form of `ts` (as the kernel gives it back: the maximal runs of present edges along
    /// each line), whose points are in `placement`'s frame.
    pub fn from_local(placement: Placement, ts: TSplineDef) -> Result<Definition> {
        let runs = ts
            .runs
            .iter()
            .map(|r| match *r {
                TRun::Column { i, j0, j1 } => Run::Column([i, j0, j1]),
                TRun::Row { j, i0, i1 } => Run::Row([j, i0, i1]),
            })
            .collect();
        let d = Definition { placement, degree: ts.degree, s: ts.s, t: ts.t, runs, points: ts.points, weights: ts.weights };
        d.check_size()?;
        Ok(d)
    }

    /// Refuse a saved T-spline past this module's limits before any of it is built: the degrees a
    /// T-spline Surface takes, the grid's size, and finite points within reach.
    fn check_size(&self) -> Result<()> {
        if self.degree.iter().any(|p| !DEGREES.contains(p)) {
            return Err(invalid(format!("a T-spline Surface's degrees are 1 or 3, not {:?}", self.degree)));
        }
        if self.s.len() > MAX_LINES || self.t.len() > MAX_LINES {
            return Err(invalid(format!("a T-spline has at most {MAX_LINES} grid lines each way")));
        }
        if self.points.len() > MAX_POINTS {
            return Err(invalid(format!("a T-spline has at most {MAX_POINTS} control points")));
        }
        if self.runs.len() > 2 * MAX_POINTS {
            return Err(invalid("a T-spline's grid has too many runs of edges"));
        }
        if self.points.iter().any(|p| !p.is_finite() || p.x.abs().max(p.y.abs()).max(p.z.abs()) > MAX_SIZE) {
            return Err(invalid(format!("a control point is not a finite position within {MAX_SIZE} mm")));
        }
        Ok(())
    }

    /// The T-spline with its points as saved, unchecked.
    fn local_def(&self) -> TSplineDef {
        let runs = self
            .runs
            .iter()
            .map(|r| match *r {
                Run::Column([i, j0, j1]) => TRun::Column { i, j0, j1 },
                Run::Row([j, i0, i1]) => TRun::Row { j, i0, i1 },
            })
            .collect();
        TSplineDef { degree: self.degree, s: self.s.clone(), t: self.t.clone(), runs, points: self.points.clone(), weights: self.weights.clone() }
    }

    /// The T-spline in its own frame, checked by the kernel: the saved file is untrusted.
    pub fn local_spline(&self) -> Result<TSplineDef> {
        self.placement.validate()?;
        self.check_size()?;
        let ts = self.local_def();
        kt::check(&ts).map_err(spline_err)?;
        // The saved points, not the kernel's read-back: an edit starts from what is saved.
        Ok(ts)
    }

    /// The T-spline in the frame the feature is in, checked: its control points placed (a rigid
    /// move of a rational spline's control points moves the surface the same way; the weights
    /// stay).
    pub fn placed_spline(&self) -> Result<TSplineDef> {
        self.placement.validate()?;
        self.check_size()?;
        // The points as the kernel holds them, placed: the same T-spline, moved.
        let mut ts = self.local_def();
        let read = kt::check(&ts).map_err(spline_err)?;
        ts.points = read.points.into_iter().map(|p| self.placement.point(p)).collect();
        ts.weights = read.weights;
        kt::check(&ts).map_err(spline_err)?;
        Ok(ts)
    }

    /// The control points in the feature's frame, one per grid vertex.
    pub fn placed_points(&self) -> Vec<Vec3> {
        self.points.iter().map(|p| self.placement.point(*p)).collect()
    }

    /// Whether each control point is a frame point: hidden, it follows the cage's edge.
    pub fn frame_points(&self) -> Result<Vec<bool>> {
        kt::frame_vertices(&self.local_spline()?).map_err(spline_err)
    }

    /// The index of the cage point (not a frame point) nearest `at`, in the feature's frame.
    pub fn nearest_point(&self, at: Vec3) -> Option<usize> {
        let hidden = self.frame_points().ok()?;
        let cage = self.placed_points().into_iter().enumerate().filter(|(k, _)| !hidden.get(*k).copied().unwrap_or(true));
        cad_geom::vec_geom::nearest_point(cage, at)
    }

    /// This T-spline with cage points `moves` moved, each `(index, offset)` with the offset in the
    /// feature's frame, and the frame points moved with them so the edge follows the cage's edge
    /// points ([`kt::edge_shares`], which says where that rule stops near a split). The grid
    /// does not change.
    pub fn moved(&self, moves: &[(usize, Vec3)]) -> Result<Definition> {
        if moves.len() > MAX_POINTS {
            return Err(invalid(format!("at most {MAX_POINTS} control points move at once")));
        }
        let ts = self.local_spline()?;
        let frame = kt::frame_vertices(&ts).map_err(spline_err)?;
        let mut delta = vec![Vec3::ZERO; self.points.len()];
        for &(k, by) in moves {
            if !by.is_finite() {
                return Err(invalid("a move must be a finite vector"));
            }
            if frame.get(k).copied().unwrap_or(true) {
                return Err(invalid(format!("no cage point {k}")));
            }
            if let Some(d) = delta.get_mut(k) {
                *d += self.placement.local_vector(by);
            }
        }
        kt::edge_shares(&ts, &mut delta).map_err(spline_err)?;
        let mut out = self.clone();
        for (p, d) in out.points.iter_mut().zip(&delta) {
            *p += *d;
        }
        out.local_spline()?;
        Ok(out)
    }

    /// The cage's lines, as pairs of control point indices ([`kt::cage_lines`]).
    pub fn net_lines(&self) -> Result<Vec<[usize; 2]>> {
        kt::cage_lines(&self.local_spline()?).map_err(spline_err)
    }

    /// The cage's squares, their points in the feature's frame ([`kt::cage_squares`]).
    pub fn squares(&self) -> Result<Vec<Square>> {
        kt::cage_squares(&self.placed_spline()?).map_err(spline_err)
    }

    /// This T-spline with the squares that hold the parameter points `squares` split in four
    /// ([`kt::split`]: a cross in each, the new points on the cage).
    pub fn split(&self, squares: &[[f64; 2]]) -> Result<Definition> {
        if squares.is_empty() || squares.len() > MAX_PICKS {
            return Err(invalid(format!("split 1 to {MAX_PICKS} squares at once")));
        }
        let ts = kt::split(&self.local_spline()?, squares).map_err(spline_err)?;
        Definition::from_local(self.placement.clone(), ts)
    }

    /// This T-spline with the squares that hold the parameter points `squares` made one
    /// ([`kt::merge`]: two or more that make a rectangle).
    pub fn merge(&self, squares: &[[f64; 2]]) -> Result<Definition> {
        if squares.len() < 2 || squares.len() > MAX_PICKS {
            return Err(invalid(format!("merge 2 to {MAX_PICKS} squares at once")));
        }
        let ts = kt::merge(&self.local_spline()?, squares).map_err(spline_err)?;
        Definition::from_local(self.placement.clone(), ts)
    }

    /// The sheet: this T-spline in the feature's frame, its grid lines carried across so it is one
    /// tensor face ([`kt::sheet`]).
    pub fn sheet(&self) -> Result<solidcraft_kernel::Body> {
        Ok(kt::sheet(&self.placed_spline()?, true)?)
    }
}

impl crate::walk::Walk for Definition {
    fn walk_refs<'a>(&'a self, _f: &mut dyn FnMut(crate::walk::RefItem<'a>)) {}
    fn walk_refs_mut<'a>(&'a mut self, _f: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {}
    fn walk_geometry<'a>(&'a self, f: &mut dyn FnMut(crate::walk::GeoItem<'a>)) {
        f(crate::walk::Geo::Pos(&self.placement.origin));
        for axis in &self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
    }
    fn walk_geometry_mut<'a>(&'a mut self, f: &mut dyn FnMut(crate::walk::GeoItemMut<'a>)) {
        f(crate::walk::Geo::Pos(&mut self.placement.origin));
        for axis in &mut self.placement.axes {
            f(crate::walk::Geo::Dir(axis));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(spans: [usize; 2]) -> Definition {
        Definition::flat(Placement::default(), [100.0, 60.0], spans, 3).unwrap()
    }

    /// A flat cage saves and reads back the same; split and merged back, it is the same
    /// definition; a frame point cannot be picked or moved. The maths is solidcore's own tests'.
    #[test]
    fn a_definition_round_trips_and_its_edits_go_through_the_cage() {
        let d = flat([4, 4]);
        let json = serde_json::to_value(&d).unwrap();
        assert_eq!(serde_json::from_value::<Definition>(json).unwrap(), d);
        let r = d.split(&[[1.5, 1.5]]).unwrap();
        assert_eq!(r.points.len(), d.points.len() + 5);
        assert_eq!(r.merge(&[[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]]).unwrap(), d);
        // Grid lines −1…5 each way, vertex (i, j) number 7j + i: the cage corner is vertex 8.
        assert_eq!(d.nearest_point(Vec3::new(-30.0, -30.0, 0.0)), Some(8), "a pick past the corner takes the cage corner, not a frame point");
        assert!(d.moved(&[(0, Vec3::new(0.0, 0.0, 1.0))]).is_err(), "vertex 0 is a frame point");
        assert!(d.split(&[]).is_err());
        assert!(d.merge(&[[0.5, 0.5]]).is_err());
    }

    #[test]
    fn hostile_saved_definitions_are_refused() {
        let d = flat([2, 2]);
        let mut bad = d.clone();
        bad.points.pop();
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.weights[0] = -1.0;
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.runs.push(Run::Column([99, 0, 1]));
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.points[0].x = f64::NAN;
        assert!(bad.local_spline().is_err());
        let mut bad = d.clone();
        bad.s = vec![0.0; MAX_LINES + 1];
        assert!(bad.local_spline().is_err());
        // The library takes odd degrees up to 16; a T-spline Surface only 1 and 3, whose frame rule
        // it has. A 4 × 4 grid has the 7 lines each way the library needs for degree 5, so only the
        // degree check refuses it.
        let mut bad = flat([4, 4]);
        bad.degree = [5, 5];
        assert!(matches!(bad.local_spline(), Err(DocError::Invalid(m)) if m.contains("1 or 3")));
        assert!(d.moved(&[(999, Vec3::new(0.0, 0.0, 1.0))]).is_err());
        assert!(d.moved(&[(8, Vec3::new(f64::INFINITY, 0.0, 1.0))]).is_err());
        for (size, spans, degree) in [
            ([0.0, 1.0], [1, 1], 3),
            ([1.0, 1.0], [0, 1], 3),
            ([1.0, 1.0], [65, 1], 3),
            ([1.0, 1.0], [1, 1], 2),
            ([1.0, 1.0], [1, 1], 5),
            ([f64::NAN, 1.0], [1, 1], 3),
        ] {
            assert!(Definition::flat(Placement::default(), size, spans, degree).is_err(), "{size:?} {spans:?} {degree}");
        }
    }
}
