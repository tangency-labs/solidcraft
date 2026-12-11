//! A dimension's lines stop short of the open sketch's curves (#25124): where an extension line,
//! dimension line or leader crosses or runs along a curve it leaves a gap a few points wide, so the
//! curve is never drawn over (nor cut by the dimension's rim) and an edge never looks broken. The
//! maths is `solidcraft_geom::dimension_gap`; this converts to and from screen points.

use egui::Pos2;

/// How far from a curve's centre line a dimension's line stops, in points: half a sketch line
/// (2 px) and the dimension's rim (3 px), so neither touches the curve.
const GAP: f64 = 3.5;

/// The open sketch's curves as screen polylines.
#[derive(Default)]
pub(crate) struct Curves(Vec<Vec<[f64; 2]>>);

impl Curves {
    pub(crate) fn new(polylines: impl IntoIterator<Item = Vec<Pos2>>) -> Self {
        Self(polylines.into_iter().map(|line| line.into_iter().map(to_point).collect()).collect())
    }

    /// `line` split into the runs that keep clear of every curve.
    pub(crate) fn clear_runs(&self, line: &[Pos2]) -> Vec<Vec<Pos2>> {
        let line: Vec<[f64; 2]> = line.iter().copied().map(to_point).collect();
        solidcraft_engine::geom::dimension_gap::clear_runs(&self.0, &line, GAP)
            .into_iter()
            .map(|run| run.into_iter().map(|p| Pos2::new(p[0] as f32, p[1] as f32)).collect())
            .collect()
    }
}

fn to_point(p: Pos2) -> [f64; 2] {
    [f64::from(p.x), f64::from(p.y)]
}
