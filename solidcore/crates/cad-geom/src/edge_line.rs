//! A straight edge of a flat outline as a line to measure on: how far along it and off it other
//! points, edges and lines lie, and where two edges of an outline run on in one line.

use cad_values::{Seg2, Vec2};

use crate::vec_geom::Vec2Geom;

/// A straight edge with the way it runs: from its start, a unit direction and a length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLine {
    from: Vec2,
    to: Vec2,
    way: Vec2,
    length: f64,
}

/// Where a line lies beside an edge, as [`EdgeLine::beside`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beside {
    /// How far inside the edge, on its material, the line is: negative outside it.
    pub inside: f64,
    /// How far along the edge the line starts and ends, in the line's own order.
    pub along: [f64; 2],
}

impl EdgeLine {
    /// The edge from `a` to `b`; `None` where it has no length to take a direction from.
    #[must_use]
    pub fn between(a: Vec2, b: Vec2) -> Option<Self> {
        let way = (b - a).normalized()?;
        Some(Self {
            from: a,
            to: b,
            way,
            length: a.dist(b),
        })
    }

    /// The edge `length` long from `from` in the unit direction `way`.
    #[must_use]
    pub fn from_start(from: Vec2, way: Vec2, length: f64) -> Self {
        Self {
            from,
            to: from + way * length,
            way,
            length,
        }
    }

    /// How long the edge is.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.length
    }

    /// How far along the edge `p` lies, from the edge's start.
    #[must_use]
    pub fn along(&self, p: Vec2) -> f64 {
        (p - self.from).dot(self.way)
    }

    /// How far off the edge's line `p` lies, positive on its left.
    #[must_use]
    pub fn left_of(&self, p: Vec2) -> f64 {
        self.way.cross(p - self.from)
    }

    /// The ends of the stretch `lo` to `hi` along the edge. A stretch that reaches the edge's
    /// start or end has that end itself, not a point worked out from the length.
    #[must_use]
    pub fn stretch(&self, lo: f64, hi: f64) -> [Vec2; 2] {
        let start = if lo > 0.0 {
            self.from + self.way * lo
        } else {
            self.from
        };
        let end = if hi < self.length {
            self.from + self.way * hi
        } else {
            self.to
        };
        [start, end]
    }

    /// Where the straight `seg` lies along the edge, the lower place first, when both its ends are
    /// within `tol` of the edge's line; `None` for a curve or an edge off that line.
    #[must_use]
    pub fn in_line(&self, seg: &Seg2, tol: f64) -> Option<(f64, f64)> {
        let Seg2::Line { a, b } = *seg else {
            return None;
        };
        if self.left_of(a).abs() > tol || self.left_of(b).abs() > tol {
            return None;
        }
        let (a, b) = (self.along(a), self.along(b));
        Some((a.min(b), a.max(b)))
    }

    /// Where this line lies beside `edge`, whose material is on its left; this line's is on its
    /// left where `left`, else on its right. `None` where the two aren't parallel (the edge's ends
    /// differ by more than `tol` in how far off the line they are) or have their material on opposite sides,
    /// as the edge across a strip does.
    #[must_use]
    pub fn beside(&self, edge: &EdgeLine, left: bool, tol: f64) -> Option<Beside> {
        let side = if left { 1.0 } else { -1.0 };
        let (inside, other) = (
            -side * self.left_of(edge.from),
            -side * self.left_of(edge.to),
        );
        if (inside - other).abs() > tol || side * self.way.dot(edge.way) < 0.0 {
            return None;
        }
        Some(Beside {
            inside,
            along: [edge.along(self.from), edge.along(self.to)],
        })
    }
}

/// The two straight edges of the closed loop `segs` that meet at `p`, within `tol`, and run on in
/// one line there: the place of the first in `segs` (the other comes next, round the loop) and the
/// one edge they make. `None` where no two do, as at a corner or where a curve ends.
#[must_use]
pub fn runs_on_at(segs: &[Seg2], p: Vec2, tol: f64) -> Option<(usize, Seg2)> {
    let n = segs.len();
    (0..n).find_map(|at| {
        let next = (at + 1) % n;
        let (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) = (*segs.get(at)?, *segs.get(next)?)
        else {
            return None;
        };
        let (way, on) = ((b - a).normalized()?, (d - c).normalized()?);
        let straight = way.cross(on).abs() <= tol && way.dot(on) > 0.0;
        (at != next && straight && b.dist(p) <= tol && c.dist(p) <= tol)
            .then_some((at, Seg2::Line { a, b: d }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: v(a.0, a.1),
            b: v(b.0, b.1),
        }
    }

    /// From (10, 5) along +y, 20 long: +x is its right, so a point 3 that way is -3 left of it.
    #[test]
    fn places_are_measured_along_the_edge_and_to_its_left() {
        let e = EdgeLine::between(v(10.0, 5.0), v(10.0, 25.0)).unwrap();
        assert_eq!(e.length(), 20.0);
        assert_eq!(
            (e.along(v(13.0, 12.0)), e.left_of(v(13.0, 12.0))),
            (7.0, -3.0)
        );
        assert_eq!((e.along(v(6.0, 0.0)), e.left_of(v(6.0, 0.0))), (-5.0, 4.0));
        assert_eq!(e, EdgeLine::from_start(v(10.0, 5.0), v(0.0, 1.0), 20.0));
        assert_eq!(EdgeLine::between(v(1.0, 1.0), v(1.0, 1.0)), None);
    }

    /// A stretch to either end has the end's own coordinates, also where the length rounds.
    #[test]
    fn a_stretch_that_reaches_an_end_has_that_end_itself() {
        let (a, b) = (v(0.1, 0.2), v(0.7, 1.3));
        let e = EdgeLine::between(a, b).unwrap();
        assert_eq!(e.stretch(0.0, e.length()), [a, b]);
        let flat = EdgeLine::between(v(0.0, 0.0), v(200.0, 0.0)).unwrap();
        assert_eq!(flat.stretch(40.0, 200.0), [v(40.0, 0.0), v(200.0, 0.0)]);
        assert_eq!(flat.stretch(0.0, 40.0), [v(0.0, 0.0), v(40.0, 0.0)]);
    }

    #[test]
    fn only_a_straight_edge_on_the_line_is_in_line() {
        let e = EdgeLine::between(v(0.0, 0.0), v(100.0, 0.0)).unwrap();
        let on = |s: Seg2| e.in_line(&s, 1e-6);
        assert_eq!(on(line((150.0, 0.0), (120.0, 0.0))), Some((120.0, 150.0)));
        assert_eq!(on(line((-5.0, 5e-7), (10.0, 0.0))), Some((-5.0, 10.0)));
        assert_eq!(on(line((0.0, 2e-6), (10.0, 0.0))), None);
        assert_eq!(on(line((10.0, 0.0), (10.0, 8.0))), None);
        let arc = Seg2::Arc {
            center: v(5.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        assert_eq!(on(arc), None);
    }

    /// The bottom edge of a plate runs along +x with the plate on its left. A line 3 below it is 3
    /// outside (-3), whichever way it runs so long as its own material is above it; the same line with
    /// its material below faces the other way, as the edge across the plate does.
    #[test]
    fn a_line_is_beside_an_edge_with_its_material_on_the_same_side() {
        let edge = EdgeLine::between(v(0.0, 0.0), v(200.0, 0.0)).unwrap();
        let with = EdgeLine::from_start(v(80.0, -3.0), v(1.0, 0.0), 40.0);
        let against = EdgeLine::from_start(v(120.0, -3.0), v(-1.0, 0.0), 40.0);
        let found = |along| {
            Some(Beside {
                inside: -3.0,
                along,
            })
        };
        assert_eq!(with.beside(&edge, true, 1e-6), found([80.0, 120.0]));
        assert_eq!(against.beside(&edge, false, 1e-6), found([120.0, 80.0]));
        assert_eq!(with.beside(&edge, false, 1e-6), None);
        assert_eq!(against.beside(&edge, true, 1e-6), None);
        // 5 up into the plate, as a bend that starts inside the edge.
        let inside = EdgeLine::from_start(v(80.0, 5.0), v(1.0, 0.0), 40.0);
        assert_eq!(
            inside.beside(&edge, true, 1e-6).map(|b| b.inside),
            Some(5.0)
        );
        // Not parallel: 200 along the edge it is 0.02 farther off.
        let slant = EdgeLine::between(v(0.0, -3.0), v(200.0, -3.02)).unwrap();
        assert_eq!(slant.beside(&edge, true, 1e-6), None);
    }

    /// A 200 x 100 plate whose bottom edge is parted at x = 40: the two parts are one edge again,
    /// also where the loop starts between them. A corner is never one.
    #[test]
    fn two_edges_run_on_where_they_meet_in_one_line() {
        let whole = line((0.0, 0.0), (200.0, 0.0));
        let mut segs = vec![
            line((0.0, 0.0), (40.0, 0.0)),
            line((40.0, 0.0), (200.0, 0.0)),
            line((200.0, 0.0), (200.0, 100.0)),
            line((200.0, 100.0), (0.0, 100.0)),
            line((0.0, 100.0), (0.0, 0.0)),
        ];
        assert_eq!(runs_on_at(&segs, v(40.0, 0.0), 1e-9), Some((0, whole)));
        assert_eq!(runs_on_at(&segs, v(200.0, 0.0), 1e-9), None);
        assert_eq!(runs_on_at(&segs, v(50.0, 0.0), 1e-9), None);
        segs.rotate_left(1);
        assert_eq!(runs_on_at(&segs, v(40.0, 0.0), 1e-9), Some((4, whole)));
        // Doubling back on itself is no one edge, and one edge alone meets nothing.
        let back = [whole, line((200.0, 0.0), (50.0, 0.0))];
        assert_eq!(runs_on_at(&back, v(200.0, 0.0), 1e-9), None);
        assert_eq!(runs_on_at(&[whole], v(200.0, 0.0), 1e-9), None);
        assert_eq!(runs_on_at(&[], v(0.0, 0.0), 1e-9), None);
    }
}
