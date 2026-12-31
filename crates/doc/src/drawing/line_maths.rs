//! Points against a line on a drawing's paper (#13052): where a point is along a dimension's line
//! and across it, the farthest point on one side, and whether one line already draws another. Paper
//! points are millimetres on the sheet, so these are 2D. What a dimension reads on a view (model
//! points seen in a view's plane) is [`measure`]'s.

use super::measure::{self, LinearDirection};
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

/// A line on paper: its unit direction and its normal, the unit turned a quarter left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineCoords {
    pub unit: Vec2,
    pub normal: Vec2,
}

impl LineCoords {
    /// The line a linear dimension measuring `direction` runs along on paper, `seen` being its
    /// first point to its last there: [`measure::axis`]'s direction, turned to run right,
    /// or up when it is upright, so a positive offset is above it or to its left whichever way round
    /// its points are. On a view's own axes (before its turn, #13044) its paper map only scales and
    /// shifts, so its plane's directions are paper's. None when there is no direction (an aligned
    /// line whose ends meet).
    pub fn forward(direction: LinearDirection, seen: Vec2) -> Option<LineCoords> {
        measure::axis(direction, seen).ok().map(LineCoords::turned)
    }

    /// The line along unit `dir`, turned to run right, or up when it is upright: the one turn every
    /// line on paper takes, so an ordinate set's positive side is the way its line runs.
    pub fn turned(dir: Vec2) -> LineCoords {
        let forward = if dir.x.abs() > 1e-9 { dir.x > 0.0 } else { dir.y > 0.0 };
        let unit = if forward { dir } else { -dir };
        LineCoords { unit, normal: unit.perp() }
    }

    /// How far `p` is along the line, from the paper's origin.
    pub fn along(&self, p: Vec2) -> f64 {
        p.dot(self.unit)
    }

    /// How far `p` is across the line, from the paper's origin, positive on the normal's side.
    pub fn across(&self, p: Vec2) -> f64 {
        p.dot(self.normal)
    }

    /// How far across the line the farthest of `points` lies on `side`'s side ([`side_of`]): the line
    /// a set's dimensions stand off from.
    pub fn reach(&self, points: &[Vec2], side: f64) -> f64 {
        let side = side_of(side);
        side * points.iter().map(|p| side * self.across(*p)).fold(f64::NEG_INFINITY, f64::max)
    }
}

/// The side of its line an offset puts a dimension on: 1 for 0 or more (the normal's side, above the
/// line or to its left, as [`LineCoords::forward`] turns it), -0.0 included, and -1 for less. One rule
/// for a dimension's layout and its drag.
pub fn side_of(offset: f64) -> f64 {
    if offset < 0.0 { -1.0 } else { 1.0 }
}

/// Whether `by` already draws `line`, both polylines on paper: the same line point for point
/// within `tol`, or, for two straight lines, `line` lying along `by` within its ends, all within
/// `tol`. A `by` whose ends meet has no direction, so only the same line covers it.
pub fn covers(line: &[Vec2], by: &[Vec2], tol: f64) -> bool {
    let same = || line.len() == by.len() && line.iter().zip(by).all(|(p, q)| p.dist(*q) <= tol);
    let (&[p, q], &[a, b]) = (line, by) else { return same() };
    let Some(u) = (b - a).normalized() else { return same() };
    let on = LineCoords { unit: u, normal: u.perp() };
    let within = |x: Vec2| on.across(x - a).abs() <= tol && (-tol..=a.dist(b) + tol).contains(&on.along(x - a));
    within(p) && within(q)
}

#[cfg(test)]
#[path = "line_maths_tests.rs"]
mod tests;
