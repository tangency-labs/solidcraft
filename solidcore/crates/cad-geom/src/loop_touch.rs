//! A loop that comes to a line and turns back there, put on the line (SolidCraft #37189). An
//! outline fitted to points is only as near a line it should touch as its fit: it turns back a few
//! millionths of a unit short of the line, or as far past it, and a boolean of the two then leaves
//! an edge of that size between them, or a corner off the line that nothing else meets.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`touching`] | the loop with each place where it only touches a line on that line |

use cad_values::{Loop2, Seg2, Vec2};

use crate::profile::{Seg2Geom, cubic_turns};
use crate::vec_geom::Vec2Geom;

/// The line from `a`, `length` long: its unit direction, its left, and how near it counts as on it.
struct Line {
    a: Vec2,
    along: Vec2,
    left: Vec2,
    length: f64,
    tol: f64,
}

impl Line {
    /// How far `p` lies to the line's left (negative to its right).
    fn off(&self, p: Vec2) -> f64 {
        (p - self.a).dot(self.left)
    }

    /// Whether `p` lies within the tolerance of the line, not past its ends.
    fn near(&self, p: Vec2) -> bool {
        let s = (p - self.a).dot(self.along);
        self.off(p).abs() <= self.tol && s >= -self.tol && s <= self.length + self.tol
    }

    /// The side of the line (1 left, -1 right) of the first of `points` that lies clear of it.
    fn side(&self, points: impl IntoIterator<Item = Vec2>) -> Option<f64> {
        let mut offs = points.into_iter().map(|p| self.off(p));
        offs.find(|d| d.abs() > self.tol).map(f64::signum)
    }

    /// `s` in pieces that end wherever it turns within the tolerance of the line, unless it does so
    /// that near one of its ends, which is then where it turns.
    fn parted(&self, s: &Seg2) -> Vec<Seg2> {
        let turn = |t: &f64| {
            let p = s.point_at(*t);
            self.near(p) && p.dist(s.start()) > self.tol && p.dist(s.end()) > self.tol
        };
        let mut turns: Vec<f64> = cubic_turns(s, self.left).into_iter().flatten().collect();
        turns.retain(turn);
        turns.sort_by(f64::total_cmp);
        turns.dedup_by(|t, u| s.point_at(*t).dist(s.point_at(*u)) <= self.tol);
        let (mut parts, mut rest, mut done) = (Vec::with_capacity(3), *s, 0.0);
        for t in turns {
            let (head, tail) = rest.split_at((t - done) / (1.0 - done));
            parts.push(head);
            (rest, done) = (tail, t);
        }
        parts.push(rest);
        parts
    }
}

/// The points that shape a line or a cubic, in order; none for a piece no point of which can move
/// alone.
fn shaping(s: &Seg2) -> Vec<Vec2> {
    match *s {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        _ => Vec::new(),
    }
}

/// `s` with its shaping points moved by `by`: those from its start up to the first that `stays`
/// when `head`, and those from its end back to the first that does when `tail`.
fn moved(s: &Seg2, by: Vec2, head: bool, tail: bool, stays: impl Fn(Vec2) -> bool) -> Seg2 {
    let points = shaping(s);
    let first = points.iter().position(|p| stays(*p));
    let last = points.iter().rposition(|p| stays(*p));
    let goes =
        |k: usize| (head && first.is_none_or(|f| k < f)) || (tail && last.is_none_or(|l| k > l));
    let to = |k: usize, p: Vec2| if goes(k) { p + by } else { p };
    match *s {
        Seg2::Line { a, b } => Seg2::Line {
            a: to(0, a),
            b: to(1, b),
        },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0: to(0, p0),
            p1: to(1, p1),
            p2: to(2, p2),
            p3: to(3, p3),
        },
        s => s,
    }
}

/// `lp` with each place where it comes within `tol` of the line from `a` to `b` and turns back put
/// on the line: a cubic that turns there is split where it turns, and that corner goes square onto
/// the line, taking with it the points of the pieces beside it up to the first that lies farther
/// than `tol` from the line. So nothing moves by more than `tol`, and a smooth touch stays smooth.
///
/// A loop with no cubic that near the line comes back as it was, as does any place where a loop
/// crosses the line, runs along it in a straight edge, passes its ends, or meets it in an arc, a
/// conic or a higher Bézier (whose points can't move alone).
#[must_use]
pub fn touching(lp: &Loop2, [a, b]: [Vec2; 2], tol: f64) -> Loop2 {
    let Some(along) = (b - a).normalized() else {
        return lp.clone();
    };
    let line = Line {
        a,
        along,
        left: along.perp(),
        length: a.dist(b),
        tol,
    };
    // A cubic lies in the hull of its points: clear of the line when they all are, on one side.
    let reaches = |s: &Seg2| {
        let offs = || shaping(s).into_iter().map(|p| line.off(p));
        matches!(s, Seg2::Cubic { .. }) && offs().any(|d| d <= tol) && offs().any(|d| d >= -tol)
    };
    if !lp.segs.iter().any(reaches) {
        return lp.clone();
    }
    let mut segs: Vec<Seg2> = lp.segs.iter().flat_map(|s| line.parted(s)).collect();
    // The pieces with a point clear of the line, and those no point of which can move alone: the
    // loop may touch the line between two of them that follow each other round it.
    let stays = |p: Vec2| line.off(p).abs() > tol;
    let clear: Vec<usize> = (0..segs.len())
        .filter(|k| {
            segs.get(*k)
                .map(shaping)
                .is_none_or(|p| p.is_empty() || p.into_iter().any(stays))
        })
        .collect();
    let mut touched = false;
    for (k, &from) in clear.iter().enumerate() {
        let Some(&to) = clear.get(k + 1).or_else(|| clear.first()) else {
            break;
        };
        let n = segs.len();
        // The pieces from `from` to `to`, both counted (the whole loop round when they are one).
        let count = (to + n - from - 1) % n + 2;
        let run: Vec<usize> = (from..from + count).map(|i| i % n).collect();
        let pieces: Vec<Seg2> = run.iter().filter_map(|i| segs.get(*i).copied()).collect();
        let (Some(before), Some(after), Some(between)) =
            (pieces.first(), pieces.last(), pieces.get(1..count - 1))
        else {
            continue;
        };
        let sides = (
            line.side(shaping(before).into_iter().rev()),
            line.side(shaping(after)),
        );
        let (Some(side), true) = (sides.0, sides.0 == sides.1) else {
            continue;
        };
        let curved = between.iter().all(|s| matches!(s, Seg2::Cubic { .. }));
        let corners = || pieces.iter().skip(1).map(Seg2::start);
        // The corner that comes nearest the line, or passes it by the most.
        let Some(at) =
            corners().min_by(|p, q| (side * line.off(*p)).total_cmp(&(side * line.off(*q))))
        else {
            continue;
        };
        if !curved || !corners().all(|p| line.near(p)) {
            continue;
        }
        let by = line.left * -line.off(at);
        for (place, i) in run.iter().enumerate() {
            let (head, tail) = (place > 0, place + 1 < count);
            if let Some(s) = segs.get_mut(*i) {
                *s = moved(s, by, head, tail, stays);
            }
        }
        touched = true;
    }
    if touched { Loop2 { segs } } else { lp.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Loop2Geom;

    const TOL: f64 = 2e-5;
    /// The line the loops come to, along x, and they from below it.
    const LINE: [Vec2; 2] = [Vec2 { x: -50.0, y: 0.0 }, Vec2 { x: 50.0, y: 0.0 }];

    /// A circle of radius 7 as cubics of 30° each (within 1e-6 of it), the first from `turn` past
    /// its top, its top `gap` short of the line.
    fn circle(gap: f64, turn: f64) -> Loop2 {
        let (step, r) = (std::f64::consts::TAU / 12.0, 7.0);
        let k = r * 4.0 / 3.0 * crate::det::tan(step / 4.0);
        let centre = Vec2::new(0.0, -r - gap);
        let at = |i: i32| {
            let t = turn + f64::from(i) * step;
            let way = Vec2::new(-crate::det::sin(t), crate::det::cos(t));
            (centre + way * r, way.perp() * k)
        };
        let segs = (0..12).map(|i| {
            let ((a, ta), (b, tb)) = (at(i), at(i + 1));
            let b = if i == 11 { at(0).0 } else { b };
            Seg2::Cubic {
                p0: a,
                p1: a + ta,
                p2: b - tb,
                p3: b,
            }
        });
        Loop2 {
            segs: segs.collect(),
        }
    }

    /// The corners of `lp` on the line to a rounding, and how far past it its box reaches.
    fn on_line(lp: &Loop2) -> (Vec<Vec2>, f64) {
        let corners = lp.segs.iter().map(Seg2::start);
        let on = corners.filter(|p| p.y.abs() < 1e-12).collect();
        (
            on,
            lp.segs
                .iter()
                .map(|s| s.bounds().max.y)
                .fold(f64::NEG_INFINITY, f64::max),
        )
    }

    /// A circle that stops short of the line, or passes it, by less than the tolerance touches it
    /// at its top and nowhere else, whether it has a corner there, near there or none, and whichever
    /// piece the loop starts from. Its pieces still meet, and its area is the circle's to the move.
    #[test]
    fn a_circle_nearly_touching_a_line_touches_it_once() {
        for gap in [0.0, 1e-9, 4e-6, 1.5e-5, -4e-6, -1.5e-5] {
            for turn in [0.0, 1e-7, 1e-3, -1e-3, 0.1, -0.26, 2.0] {
                let was = circle(gap, turn);
                let now = touching(&was, LINE, TOL);
                let (on, top) = on_line(&now);
                assert_eq!(on.len(), 1, "gap {gap} turn {turn}: {on:?}");
                assert!(
                    on.iter().all(|p| p.x.abs() < 2.0 * TOL),
                    "gap {gap} turn {turn}: {on:?}"
                );
                assert!(top < 1e-12, "gap {gap} turn {turn}: {top}");
                let next = now.segs.iter().cycle().skip(1);
                assert!(
                    now.segs
                        .iter()
                        .zip(next)
                        .all(|(s, n)| s.end().dist(n.start()) < 1e-12)
                );
                // The pieces that move are at most a sixth of the circle each side of the top.
                let moved = (now.signed_area() - was.signed_area()).abs();
                assert!(moved <= 7.0 * TOL * 2.0, "gap {gap} turn {turn}: {moved}");
            }
        }
    }

    /// A loop that crosses the line, or stays clear of it, by more than the tolerance is left as it
    /// is, and so is one that touches the line's carrier past its end.
    #[test]
    fn a_loop_that_crosses_or_clears_the_line_is_left() {
        for gap in [1e-3, 3e-5, -3e-5, -1e-3, -7.0] {
            let lp = circle(gap, 0.1);
            assert_eq!(touching(&lp, LINE, TOL), lp, "gap {gap}");
        }
        let aside = [Vec2::new(1.0, 0.0), Vec2::new(50.0, 0.0)];
        let lp = circle(4e-6, 0.1);
        assert_eq!(touching(&lp, aside, TOL), lp);
    }

    /// A loop with a straight edge along the line keeps it: it lies on the line, not against it.
    #[test]
    fn a_loop_with_an_edge_along_the_line_is_left() {
        let v = Vec2::new;
        let lp = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(3.0, 1e-6),
                    b: v(-3.0, 0.0),
                },
                Seg2::Cubic {
                    p0: v(-3.0, 0.0),
                    p1: v(-3.0, -4.0),
                    p2: v(3.0, -4.0),
                    p3: v(3.0, 1e-6),
                },
            ],
        };
        assert_eq!(touching(&lp, LINE, TOL), lp);
    }

    /// A corner between a cubic and a line that ends a hair past the line goes back onto it, square
    /// to it, and nothing else moves.
    #[test]
    fn a_corner_a_hair_past_the_line_goes_onto_it() {
        let v = Vec2::new;
        let lp = |y: f64| Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(-3.0, -5.0),
                    b: v(1.0, y),
                },
                Seg2::Cubic {
                    p0: v(1.0, y),
                    p1: v(2.0, -2.0),
                    p2: v(2.0, -4.0),
                    p3: v(-3.0, -5.0),
                },
            ],
        };
        assert_eq!(touching(&lp(1e-5), LINE, TOL), lp(0.0));
    }
}
