//! Shared planar geometry of a sheet's bends at a corner of the panel they stand on, and how two
//! flanges meet when one stands square and the other does not.
//!
//! Not upstream (SolidCraft's sheet metal reading and its sheet corner, the part that is plain
//! geometry).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_values::{Vec2, Vec3};

use crate::plate_layout::lines_meet;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// A bend standing on a panel, in the panel's plane: its sharp's line, and how the bend's cylinder
/// runs along it.
#[derive(Clone, Copy, Debug)]
pub struct StandingBend {
    /// A point of the sharp, from which the lengths below are measured.
    pub origin: Vec2,
    /// The sharp's direction, of length one.
    pub dir: Vec2,
    /// Which side of the sharp the panel's material lies on: 1 to its left, -1 to its right.
    pub side: f64,
    /// How far the line the cylinder touches the panel along lies from the sharp.
    pub setback: f64,
    /// Where the cylinder's edge on this panel starts and ends.
    pub beside: (f64, f64),
    /// Where the longer of the cylinder's two edges starts and ends.
    pub longest: (f64, f64),
}

/// A bend's end at a corner (see [`end_at_corner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerEnd {
    /// Whether it is the end at the bend's full length, not at its start.
    pub at_end: bool,
    /// Whether the bend ends where the two bends' tangent lines on the panel cross.
    pub meets: bool,
}

impl StandingBend {
    /// The end nearer the point `corner`: whether it is the far one, and how far off it is.
    fn end_near(&self, corner: Vec2) -> (bool, f64) {
        let at = (corner - self.origin).dot(self.dir);
        let (lo, hi) = self.longest;
        if at < (lo + hi) / 2.0 {
            (false, (at - lo).abs())
        } else {
            (true, (at - hi).abs())
        }
    }

    /// The direction from an end into the bend.
    fn into(&self, at_end: bool) -> Vec2 {
        if at_end { -self.dir } else { self.dir }
    }

    /// The panel's side of the sharp.
    fn inward(&self) -> Vec2 {
        self.dir.perp() * self.side
    }
}

/// The end of the bend `x` at the corner it makes with the bend `y` on one panel. `None` when their
/// sharps are parallel, when either bend's nearer end is farther than `reach` from the corner, and
/// when the panel doesn't fill the corner: each bend must run off into the panel's side of the
/// other. `near` is how near two points are one.
#[must_use]
pub fn end_at_corner(
    x: &StandingBend,
    y: &StandingBend,
    reach: f64,
    near: f64,
) -> Option<CornerEnd> {
    let corner = lines_meet(x.origin, x.dir, y.origin, y.dir)?;
    let tangent = |b: &StandingBend| b.origin + b.inward() * b.setback;
    let met = lines_meet(tangent(x), x.dir, tangent(y), y.dir)?;
    let ((x_end, off_x), (y_end, off_y)) = (x.end_near(corner), y.end_near(corner));
    let close = off_x <= reach && off_y <= reach;
    let fills = y.into(y_end).dot(x.inward()) > 1e-9 && x.into(x_end).dot(y.inward()) > 1e-9;
    if !(close && fills) {
        return None;
    }
    let along = (met - x.origin).dot(x.dir);
    let pick = |(start, end): (f64, f64)| if x_end { end } else { start };
    let meets = [x.beside, x.longest]
        .into_iter()
        .any(|run| (along - pick(run)).abs() <= near);
    Some(CornerEnd {
        at_end: x_end,
        meets,
    })
}

/// How far along the unit direction `dir` from `origin` the `points` run: the least and the most.
/// Without a point, infinity and minus infinity.
#[must_use]
pub fn run_along(points: impl IntoIterator<Item = Vec3>, origin: Vec3, dir: Vec3) -> (f64, f64) {
    points
        .into_iter()
        .map(|p| (p - origin).dot(dir))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        })
}

/// Sine of the angle between the meeting line `m` and the bend `dir`, in one panel's flat
/// chart. `dir` is a unit vector, as a bend's direction is. `None` when `m` has no length.
#[must_use]
pub fn meeting_lean(m: Vec2, dir: Vec2) -> Option<f64> {
    m.normalized().map(|u| u.cross(dir).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bend along +X from 0 to `end`, below the panel, and one along +Y up from the corner at
    /// (10, 0), left of which the panel lies. Their tangent lines cross at (9, 1).
    fn bends(end: f64) -> [StandingBend; 2] {
        let bend = |origin, dir, longest| StandingBend {
            origin,
            dir,
            side: 1.0,
            setback: 1.0,
            beside: longest,
            longest,
        };
        [
            bend(Vec2::ZERO, Vec2::X, (0.0, end)),
            bend(Vec2::new(10.0, 0.0), Vec2::Y, (1.0, 20.0)),
        ]
    }

    #[test]
    fn a_bend_ends_at_the_corner_or_is_set_back_from_it() {
        let end = |at: f64| {
            let [x, y] = bends(at);
            end_at_corner(&x, &y, 3.0, 1e-6)
        };
        let far = |meets| {
            Some(CornerEnd {
                at_end: true,
                meets,
            })
        };
        assert_eq!(end(9.0), far(true));
        assert_eq!(end(8.5), far(false));
        // Farther from the corner than the bends reach: no corner of theirs.
        assert_eq!(end(6.0), None);
        // The other bend's own end there is its start.
        let [x, y] = bends(9.0);
        assert_eq!(
            end_at_corner(&y, &x, 3.0, 1e-6),
            Some(CornerEnd {
                at_end: false,
                meets: true
            })
        );
    }

    #[test]
    fn either_edge_of_a_bend_may_reach_the_corner() {
        let [mut x, y] = bends(8.5);
        x.beside = (0.0, 9.0);
        assert!(end_at_corner(&x, &y, 3.0, 1e-6).is_some_and(|e| e.meets));
    }

    #[test]
    fn a_corner_the_panel_does_not_fill_is_none() {
        let [x, mut y] = bends(9.0);
        y.side = -1.0;
        assert_eq!(end_at_corner(&x, &y, 3.0, 1e-6), None);
        // Nor do two bends along one line have a corner.
        assert_eq!(end_at_corner(&x, &x, 3.0, 1e-6), None);
    }

    #[test]
    fn points_run_along_a_line_from_the_least_to_the_most() {
        let points = [4.0, -1.0, 2.0].map(|x| Vec3::new(x, 7.0, 0.0));
        let run = run_along(points, Vec3::new(1.0, 0.0, 0.0), Vec3::X);
        assert_eq!(run, (-2.0, 3.0));
    }

    #[test]
    fn a_meeting_line_square_to_a_unit_bend_leans_by_one() {
        let square = meeting_lean(Vec2::new(0.0, 2.0), Vec2::X).expect("a line has a lean");
        assert!((square - 1.0).abs() < 1e-12, "{square}");
        // 45° off the bend: the sine is 1/√2.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let slant = meeting_lean(Vec2::new(1.0, 1.0), Vec2::X).expect("a line has a lean");
        assert!((slant - half).abs() < 1e-12, "{slant}");
        assert!(meeting_lean(Vec2::ZERO, Vec2::X).is_none());
    }
}
