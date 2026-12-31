//! The straight runs of a closed loop and the corners where two of them meet, a loop that is one
//! whole circle, where two parallel lines face each other, and the stretches straight edges share:
//! the plain 2D maths a flat pattern's own lines and points are named and measured by (a drawing
//! dimension on a flat pattern view, SolidCraft #19754).
//!
//! | Function | What it gives |
//! |---|---|
//! | [`straight_runs`] | a loop's straight runs (its lines, collinear ones joined), each with the way away from the material, and its corners |
//! | [`loop_circle`] | a loop's circle when the loop is one whole circle |
//! | [`same_way`] | whether two unit directions point the same way |
//! | [`parallel`] | whether two lines run the same way or opposite ways |
//! | [`foot`] | the foot of a point on a line |
//! | [`facing`] | a point on one of two parallel lines where they overlap, and its foot on the other |
//! | [`circle_marks`] | a whole circle's start, middle and end |
//! | [`band_beside`] | the rectangle between a stretch of a line and the same stretch moved to one side |
//! | [`shared_sides`] | the stretches of one set of straight edges that another shares across a direction |
//! | [`uncut_stretches`] | the parts of a straight side left between existing cuts |
//! | [`join_stretches`] | stretches on one line that overlap or meet, made one |

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::profile::{Loop2Geom, Seg2Geom};
use crate::vec_geom::Vec2Geom;

/// The cosine two unit directions are above when they point the same way: one within about
/// 4.5e-5 rad of the other.
pub const SAME_WAY: f64 = 1.0 - 1e-9;

/// How far apart, in its units, the end of one piece of a loop and the start of the next may be and
/// still be one point: a loop's pieces meet exactly, so this only absorbs rounding.
pub const MEET: f64 = 1e-6;

/// A straight run of a loop: from `a` to `b` in the loop's own order, its consecutive lines along
/// one line joined into one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StraightRun {
    /// Where the run starts.
    pub a: Vec2,
    /// Where the run ends.
    pub b: Vec2,
    /// Its unit normal, pointing away from the material.
    pub away: Vec2,
}

/// Where two straight runs of a loop meet at an angle: the point, and each run's `away` normal, the
/// run into the point first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopCorner {
    /// The point the two runs meet at.
    pub at: Vec2,
    /// Each run's normal away from the material, the run into the point first.
    pub away: [Vec2; 2],
}

/// The straight runs of `lp` and the corners where two of them meet, in the loop's order. The
/// material is inside the loop when `material_inside` (a region's outer loop), else outside it (a
/// hole). A run's lines are joined while each starts where the last ended (within [`MEET`]) and runs
/// the same way ([`SAME_WAY`]), across the loop's start too; a curved piece (an arc, a Bézier)
/// parts two runs, and has no corner with either. A line shorter than [`EPS`](crate::vec_geom::EPS) is left out.
#[must_use]
pub fn straight_runs(lp: &Loop2, material_inside: bool) -> (Vec<StraightRun>, Vec<LoopCorner>) {
    // The material is on the left of the way the loop runs when the loop runs anticlockwise round
    // it: an anticlockwise outer loop, or a clockwise hole.
    let material_left = lp.is_ccw() == material_inside;
    let away = |dir: Vec2| {
        if material_left {
            -dir.perp()
        } else {
            dir.perp()
        }
    };
    // Each piece in order: a straight run (its ends and way) or a curve (None).
    let mut pieces: Vec<Option<(Vec2, Vec2, Vec2)>> = Vec::new();
    for seg in &lp.segs {
        let Seg2::Line { a, b } = *seg else {
            pieces.push(None);
            continue;
        };
        let Some(dir) = (b - a).normalized() else {
            continue;
        };
        match pieces.last_mut() {
            Some(Some((_, end, way))) if end.dist(a) <= MEET && way.dot(dir) > SAME_WAY => *end = b,
            _ => pieces.push(Some((a, b, dir))),
        }
    }
    // The last run goes on into the first across the loop's start.
    if pieces.len() > 1
        && let (Some(Some((first_a, _, first_way))), Some(Some((last_a, last_b, last_way)))) =
            (pieces.first().copied(), pieces.last().copied())
        && last_b.dist(first_a) <= MEET
        && last_way.dot(first_way) > SAME_WAY
    {
        pieces.pop();
        if let Some(Some((a, _, _))) = pieces.first_mut() {
            *a = last_a;
        }
    }
    let runs: Vec<StraightRun> = pieces
        .iter()
        .flatten()
        .map(|&(a, b, way)| StraightRun {
            a,
            b,
            away: away(way),
        })
        .collect();
    let mut corners = Vec::new();
    let n = pieces.len();
    if n > 1 {
        for i in 0..n {
            let (Some(Some((_, end, into))), Some(Some((start, _, out)))) =
                (pieces.get(i), pieces.get((i + 1) % n))
            else {
                continue;
            };
            if end.dist(*start) <= MEET && into.dot(*out) <= SAME_WAY {
                corners.push(LoopCorner {
                    at: *start,
                    away: [away(*into), away(*out)],
                });
            }
        }
    }
    (runs, corners)
}

/// The centre and radius of the one circle `lp` is, when it is a whole circle: arcs of one centre
/// and radius (within 1e-9), all turning one way, a whole turn in all (within 1e-9 rad).
#[must_use]
pub fn loop_circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    let Some(Seg2::Arc {
        center,
        radius,
        sweep,
        ..
    }) = lp.segs.first()
    else {
        return None;
    };
    let total: f64 = lp
        .segs
        .iter()
        .filter_map(|s| {
            if let Seg2::Arc { sweep, .. } = s {
                Some(*sweep)
            } else {
                None
            }
        })
        .sum();
    let circular = lp.segs.iter().all(
        |s| matches!(s, Seg2::Arc { center: c, radius: r, sweep: a, .. } if c.dist(*center) < 1e-9 && (*r - *radius).abs() < 1e-9 && a.signum() == sweep.signum()),
    );
    (circular && (total.abs() - std::f64::consts::TAU).abs() < 1e-9).then_some((*center, *radius))
}

/// Whether unit directions `a` and `b` point the same way ([`SAME_WAY`]).
#[must_use]
pub fn same_way(a: Vec2, b: Vec2) -> bool {
    a.dot(b) > SAME_WAY
}

/// Whether the line from `a[0]` to `a[1]` and the one from `b[0]` to `b[1]` run the same way or
/// opposite ways ([`SAME_WAY`]); false when either has no length ([`EPS`](crate::vec_geom::EPS)).
#[must_use]
pub fn parallel(a: [Vec2; 2], b: [Vec2; 2]) -> bool {
    match ((a[1] - a[0]).normalized(), (b[1] - b[0]).normalized()) {
        (Some(da), Some(db)) => da.dot(db).abs() > SAME_WAY,
        _ => false,
    }
}

/// The foot of `p` on the line through `line[0]` and `line[1]`: the point of the line nearest `p`.
/// `None` when the line has no length ([`EPS`](crate::vec_geom::EPS)).
#[must_use]
pub fn foot(p: Vec2, line: [Vec2; 2]) -> Option<Vec2> {
    let along = (line[1] - line[0]).normalized()?;
    Some(line[0] + along * (p - line[0]).dot(along))
}

/// How far `p`'s [`foot`] is past an end of the piece from `line[0]` to `line[1]`: which end (0 or
/// 1) and the distance from it along the line. `None` on the piece and when it has no length.
#[must_use]
pub fn past_end(p: Vec2, line: [Vec2; 2]) -> Option<(usize, f64)> {
    let along = (line[1] - line[0]).normalized()?;
    let [before, after] = [(line[0] - p).dot(along), (p - line[1]).dot(along)];
    if before > 0.0 {
        Some((0, before))
    } else {
        (after > 0.0).then_some((1, after))
    }
}

/// `p` moved square to the line through `line[0]` and `line[1]`, as far and to the side that `by`
/// stands off that line. `None` when the line has no length.
#[must_use]
pub fn stood_off_as(p: Vec2, by: Vec2, line: [Vec2; 2]) -> Option<Vec2> {
    Some(p + (by - foot(by, line)?))
}

/// Where parallel lines `a` and `b` face each other: a point on `a`, in the middle of the stretch of
/// `a` that `b` overlaps (`b`'s ends taken square onto `a`), else `a`'s end nearer that of `b`'s; and
/// its foot on `b`'s line. `None` unless both have length and they are [`parallel`].
#[must_use]
pub fn facing(a: [Vec2; 2], b: [Vec2; 2]) -> Option<[Vec2; 2]> {
    if !parallel(a, b) {
        return None;
    }
    let along = (a[1] - a[0]).normalized()?;
    let length = (a[1] - a[0]).dot(along);
    let [t0, t1] = [(b[0] - a[0]).dot(along), (b[1] - a[0]).dot(along)];
    let (low, high) = (t0.min(t1).max(0.0), t0.max(t1).min(length));
    let t = if low <= high {
        f64::midpoint(low, high)
    } else if t0.max(t1) < 0.0 {
        0.0
    } else {
        length
    };
    let on_a = a[0] + along * t;
    Some([on_a, foot(on_a, b)?])
}

/// A whole circle's start, middle and end, as an arc from angle 0 round once anticlockwise has
/// them: the point on its +x side, the one on its −x side, and the first again.
#[must_use]
pub fn circle_marks(center: Vec2, radius: f64) -> [Vec2; 3] {
    let arc = Seg2::Arc {
        center,
        radius,
        start: 0.0,
        sweep: std::f64::consts::TAU,
    };
    [arc.start(), arc.mid(), arc.end()]
}

/// The rectangle between the stretch `along` (from, to) of the line that starts at `start` and runs
/// the unit direction `way`, and the same stretch moved by `aside`: its outer loop anticlockwise.
#[must_use]
pub fn band_beside(start: Vec2, way: Vec2, along: (f64, f64), aside: Vec2) -> Region2 {
    let (from, to) = (start + way * along.0, start + way * along.1);
    Region2 {
        outer: Loop2::polygon(&[from, to, to + aside, from + aside]).ccw(),
        holes: Vec::new(),
    }
}

/// The stretches of the edges `mine` that the edges `others` share, of those of `mine` that run
/// across the unit direction `e` (the cosine between them under `square`), each as its two ends.
/// Two edges share what of them lies on one line, within `on_line`, when that is longer than
/// `on_line`.
#[must_use]
pub fn shared_sides(
    mine: &[(Vec2, Vec2)],
    others: &[(Vec2, Vec2)],
    e: Vec2,
    on_line: f64,
    square: f64,
) -> Vec<[Vec2; 2]> {
    let mut out = Vec::new();
    for &(p, q) in mine {
        let Some(d) = (q - p).normalized() else {
            continue;
        };
        if d.dot(e).abs() >= square {
            continue;
        }
        for &(u, v) in others {
            if d.cross(u - p).abs() > on_line || d.cross(v - p).abs() > on_line {
                continue;
            }
            let (s, t) = ((u - p).dot(d), (v - p).dot(d));
            let (from, to) = (s.min(t).max(0.0), s.max(t).min(p.dist(q)));
            if to - from > on_line {
                out.push([p + d * from, p + d * to]);
            }
        }
    }
    out
}

/// Parts of the straight side from `a` to `b` left after removing existing slits, in side order.
/// [`shared_sides`] measures across the side's normal using `square`. Both slit ends must be
/// within `on_line` of the line and the clipped overlap must be strictly longer than `on_line`.
/// With no such overlap the whole finite, nonzero side survives. Otherwise only gaps longer
/// than `on_line` survive, including at either end.
#[must_use]
pub fn uncut_stretches(
    [a, b]: [Vec2; 2],
    slits: &[[Vec2; 2]],
    on_line: f64,
    square: f64,
) -> Vec<[Vec2; 2]> {
    let side = Seg2::Line { a, b };
    if !side.length().is_finite() || a == b {
        return Vec::new();
    }
    // Measure across the side's normal so shared_sides clips each collinear slit to
    // the finite side and returns both ends in the side's direction.
    let others: Vec<_> = slits
        .iter()
        .filter_map(|&[p, q]| (p.is_finite() && q.is_finite()).then_some((p, q)))
        .collect();
    let mut covered = shared_sides(
        &[(a, b)],
        &others,
        side.start_tangent().perp(),
        on_line,
        square,
    );
    if covered.is_empty() {
        return vec![[a, b]];
    }
    // Keep the clipped ends themselves. Seg2Geom::uncovered_by splits curves with a
    // minimum parameter step, which can lengthen a short gap on a long straight side.
    covered.sort_by(|[p, _], [q, _]| a.dist(*p).total_cmp(&a.dist(*q)));
    let mut left = Vec::new();
    let mut at = a;
    for [from, to] in covered {
        let along = a.dist(at);
        if a.dist(from) > along && at.dist(from) > on_line {
            left.push([at, from]);
        }
        if a.dist(to) > along {
            at = to;
        }
    }
    if at.dist(b) > on_line {
        left.push([at, b]);
    }
    left
}

/// `stretches` with those that lie on one line (within `on_line`) and overlap or meet end to end
/// made one.
#[must_use]
pub fn join_stretches(mut stretches: Vec<[Vec2; 2]>, on_line: f64) -> Vec<[Vec2; 2]> {
    let join = |[p, q]: [Vec2; 2], [u, v]: [Vec2; 2]| -> Option<[Vec2; 2]> {
        let d = (q - p).normalized()?;
        if d.cross(u - p).abs() > on_line || d.cross(v - p).abs() > on_line {
            return None;
        }
        let (len, s, t) = (p.dist(q), (u - p).dot(d), (v - p).dot(d));
        if s.max(t) < -on_line || s.min(t) > len + on_line {
            return None;
        }
        Some([p + d * s.min(t).min(0.0), p + d * s.max(t).max(len)])
    };
    let mut out = Vec::new();
    while let Some(mut stretch) = stretches.pop() {
        loop {
            let before = stretches.len();
            stretches.retain(|&other| match join(stretch, other) {
                Some(longer) => {
                    stretch = longer;
                    false
                }
                None => true,
            });
            if stretches.len() == before {
                break;
            }
        }
        out.push(stretch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(points: &[(f64, f64)]) -> Loop2 {
        Loop2::polygon(
            &points
                .iter()
                .map(|&(x, y)| Vec2::new(x, y))
                .collect::<Vec<_>>(),
        )
    }

    /// A 100 × 60 rectangle anticlockwise from the origin: four runs, each facing out of it, and a
    /// corner at each vertex, the bottom edge's normal (−y) then the right edge's (+x) at (100, 0).
    #[test]
    fn a_rectangles_runs_face_out_and_meet_at_its_corners() {
        let lp = polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)]);
        let (runs, corners) = straight_runs(&lp, true);
        let aways: Vec<Vec2> = runs.iter().map(|r| r.away).collect();
        assert_eq!(
            aways,
            [
                Vec2::new(0.0, -1.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(-1.0, 0.0)
            ]
        );
        assert_eq!(corners.len(), 4);
        let at = corners
            .iter()
            .find(|c| c.at == Vec2::new(100.0, 0.0))
            .unwrap();
        assert_eq!(at.away, [Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0)]);
        // Clockwise, the same rectangle's runs still face out of it.
        let (runs, _) = straight_runs(&lp.reversed(), true);
        assert!(runs.iter().all(|r| aways.contains(&r.away)), "{runs:?}");
        // As a hole, they face into it, away from the material round it.
        let (runs, _) = straight_runs(&lp, false);
        assert_eq!(runs[0].away, Vec2::new(0.0, 1.0));
    }

    /// The bottom edge split at x 40 and again at the loop's start (x 70 to 100, then 0 to 40) is
    /// one run of the bottom edge, joined across the loop's start, and no corner on it.
    #[test]
    fn lines_along_one_line_are_one_run_across_the_loops_start() {
        let lp = polygon(&[
            (40.0, 0.0),
            (100.0, 0.0),
            (100.0, 60.0),
            (0.0, 60.0),
            (0.0, 0.0),
        ]);
        let (runs, corners) = straight_runs(&lp, true);
        assert_eq!(runs.len(), 4, "{runs:?}");
        assert!(
            runs.iter()
                .any(|r| r.a == Vec2::new(0.0, 0.0) && r.b == Vec2::new(100.0, 0.0)),
            "{runs:?}"
        );
        assert_eq!(corners.len(), 4);
        assert!(corners.iter().all(|c| c.at != Vec2::new(40.0, 0.0)));
    }

    /// A slot (two lines and two half circles): two runs, no corner, as an arc parts them.
    #[test]
    fn an_arc_parts_two_runs_with_no_corner() {
        use std::f64::consts::PI;
        let lp = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: Vec2::new(0.0, 0.0),
                    b: Vec2::new(20.0, 0.0),
                },
                Seg2::Arc {
                    center: Vec2::new(20.0, 5.0),
                    radius: 5.0,
                    start: -PI / 2.0,
                    sweep: PI,
                },
                Seg2::Line {
                    a: Vec2::new(20.0, 10.0),
                    b: Vec2::new(0.0, 10.0),
                },
                Seg2::Arc {
                    center: Vec2::new(0.0, 5.0),
                    radius: 5.0,
                    start: PI / 2.0,
                    sweep: PI,
                },
            ],
        };
        let (runs, corners) = straight_runs(&lp, true);
        assert_eq!(runs.len(), 2);
        assert!(corners.is_empty(), "{corners:?}");
        assert_eq!(loop_circle(&lp), None);
    }

    /// A circle as two half arcs is one circle; a half circle closed by a line is none.
    #[test]
    fn two_half_arcs_are_one_circle() {
        use std::f64::consts::PI;
        let c = Vec2::new(30.0, 40.0);
        let halves = Loop2 {
            segs: [0.0, PI]
                .map(|start| Seg2::Arc {
                    center: c,
                    radius: 5.0,
                    start,
                    sweep: PI,
                })
                .to_vec(),
        };
        assert_eq!(loop_circle(&halves), Some((c, 5.0)));
        let half = Loop2 {
            segs: vec![
                Seg2::Arc {
                    center: c,
                    radius: 5.0,
                    start: 0.0,
                    sweep: PI,
                },
                Seg2::Line {
                    a: Vec2::new(25.0, 40.0),
                    b: Vec2::new(35.0, 40.0),
                },
            ],
        };
        assert_eq!(loop_circle(&half), None);
    }

    /// The point (3, 4) stands on the x axis at (3, 0); lines along x either way are parallel, a
    /// slanted one isn't.
    /// From X = 10 to 70 mm: X = -960 is 970 before the start, 1040 is 970 past the end (#44756).
    #[test]
    fn a_point_past_a_line_says_which_end_and_how_far() {
        let line = [Vec2::new(10.0, 0.0), Vec2::new(70.0, 0.0)];
        assert_eq!(past_end(Vec2::new(-960.0, 0.0), line), Some((0, 970.0)));
        assert_eq!(past_end(Vec2::new(1040.0, 0.0), line), Some((1, 970.0)));
        assert_eq!(
            past_end(Vec2::new(1040.0, 5.0), [line[1], line[0]]),
            Some((0, 970.0))
        );
        for on in [10.0, 40.0, 70.0] {
            assert_eq!(past_end(Vec2::new(on, 3.0), line), None);
        }
        assert_eq!(
            past_end(Vec2::new(3.0, 4.0), [Vec2::ZERO, Vec2::ZERO]),
            None
        );
        assert_eq!(past_end(Vec2::new(f64::NAN, 4.0), line), None);
    }

    #[test]
    fn a_foot_is_square_under_its_point() {
        let x_axis = [Vec2::ZERO, Vec2::new(10.0, 0.0)];
        assert_eq!(foot(Vec2::new(3.0, 4.0), x_axis), Some(Vec2::new(3.0, 0.0)));
        assert_eq!(foot(Vec2::new(3.0, 4.0), [Vec2::ZERO, Vec2::ZERO]), None);
        assert!(parallel(
            x_axis,
            [Vec2::new(5.0, 2.0), Vec2::new(-1.0, 2.0)]
        ));
        assert!(!parallel(x_axis, [Vec2::ZERO, Vec2::new(10.0, 1.0)]));
        assert!(
            same_way(Vec2::new(1.0, 0.0), Vec2::new(1.0, 0.0))
                && !same_way(Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0))
        );
    }

    /// The point (7, -2) takes the 4 up that (3, 4) stands off the x axis, and nothing along it.
    #[test]
    fn a_point_stands_off_a_line_as_another_does() {
        let x_axis = [Vec2::ZERO, Vec2::new(10.0, 0.0)];
        let (p, by) = (Vec2::new(7.0, -2.0), Vec2::new(3.0, 4.0));
        assert_eq!(stood_off_as(p, by, x_axis), Some(Vec2::new(7.0, 2.0)));
        assert_eq!(stood_off_as(p, by, [Vec2::ZERO, Vec2::ZERO]), None);
    }

    /// Two lines 20 apart overlapping from x 30 to 60 face each other at x 45; apart along their
    /// way, they face at the end of the first nearer the second. Slanted to each other, none.
    #[test]
    fn parallel_lines_face_each_other_where_they_overlap() {
        let a = [Vec2::new(0.0, 0.0), Vec2::new(60.0, 0.0)];
        assert_eq!(
            facing(a, [Vec2::new(90.0, 20.0), Vec2::new(30.0, 20.0)]),
            Some([Vec2::new(45.0, 0.0), Vec2::new(45.0, 20.0)])
        );
        assert_eq!(
            facing(a, [Vec2::new(80.0, 20.0), Vec2::new(90.0, 20.0)]),
            Some([Vec2::new(60.0, 0.0), Vec2::new(60.0, 20.0)])
        );
        assert_eq!(
            facing(a, [Vec2::new(-30.0, -5.0), Vec2::new(-10.0, -5.0)]),
            Some([Vec2::new(0.0, 0.0), Vec2::new(0.0, -5.0)])
        );
        assert_eq!(facing(a, [Vec2::new(0.0, 5.0), Vec2::new(10.0, 6.0)]), None);
    }

    /// A circle of radius 5 at (30, 40) starts and ends at (35, 40), half way round at (25, 40).
    #[test]
    fn a_circles_marks_are_either_side_of_its_centre() {
        let [start, mid, end] = circle_marks(Vec2::new(30.0, 40.0), 5.0);
        assert!(
            start.dist(Vec2::new(35.0, 40.0)) < 1e-12 && end.dist(start) < 1e-12,
            "{start:?} {end:?}"
        );
        assert!(mid.dist(Vec2::new(25.0, 40.0)) < 1e-12, "{mid:?}");
    }

    /// The stretch 2..5 of a line up from (1, 0), moved 4 to either side: 3 x 4 = 12, anticlockwise
    /// whichever side it lies on.
    #[test]
    fn a_band_beside_a_line_is_the_rectangle_on_that_side() {
        let band = |aside: f64| {
            band_beside(
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 1.0),
                (2.0, 5.0),
                Vec2::new(aside, 0.0),
            )
        };
        for (aside, inside) in [(4.0, Vec2::new(3.0, 3.0)), (-4.0, Vec2::new(-1.0, 3.0))] {
            let r = band(aside);
            assert!((r.outer.signed_area() - 12.0).abs() < 1e-12, "{aside}");
            assert!(r.outer.contains(inside), "{aside}");
        }
    }

    /// Of an edge up x = 0 and one along x, only the first runs across +x: another on its line
    /// from y 4 to 20 shares it from 4 to its end at 10. One off the line, or only touching its
    /// end, shares nothing.
    #[test]
    fn edges_across_a_direction_share_what_lies_on_one_line() {
        let p = Vec2::new;
        let mine = [(p(0.0, 0.0), p(0.0, 10.0)), (p(0.0, 0.0), p(10.0, 0.0))];
        let shared = |others: &[(Vec2, Vec2)]| shared_sides(&mine, others, p(1.0, 0.0), 1e-7, 0.1);
        assert_eq!(
            shared(&[(p(0.0, 20.0), p(0.0, 4.0)), (p(0.0, 0.0), p(10.0, 0.0))]),
            [[p(0.0, 4.0), p(0.0, 10.0)]]
        );
        assert!(shared(&[(p(1.0, 0.0), p(1.0, 10.0)), (p(0.0, 10.0), p(0.0, 12.0))]).is_empty());
    }

    const ON_LINE: f64 = 1e-7;

    fn remaining(side: [Vec2; 2], slits: &[[Vec2; 2]]) -> Vec<[Vec2; 2]> {
        uncut_stretches(side, slits, ON_LINE, 0.1)
    }

    #[test]
    fn uncut_stretches_follow_the_side_through_overlapping_slits() {
        let cut = |a, b| [Vec2::new(4.0, a), Vec2::new(4.0, b)];
        let side = cut(0.0, 10.0);
        assert!(remaining(side, &[cut(11.0, -1.0)]).is_empty());
        assert!(remaining(side, &[cut(0.0, 4.0), cut(10.0, 4.0)]).is_empty());
        assert_eq!(remaining(side, &[cut(3.0, -1.0)]), [cut(3.0, 10.0)]);
        assert_eq!(remaining(side, &[cut(7.0, 11.0)]), [cut(0.0, 7.0)]);
        assert_eq!(
            remaining(side, &[cut(8.0, 2.0)]),
            [cut(0.0, 2.0), cut(8.0, 10.0)]
        );
        let slits = [cut(4.0, 2.0), cut(7.0, 9.0), cut(3.0, 5.0), cut(8.0, 7.0)];
        assert_eq!(
            remaining(cut(10.0, 0.0), &slits),
            [cut(10.0, 9.0), cut(7.0, 5.0), cut(2.0, 0.0)]
        );
    }

    #[test]
    fn uncut_stretches_ignore_crossings_contacts_and_separate_lines() {
        let p = Vec2::new;
        let side = [p(0.0, 0.0), p(8.0, 0.0)];
        let slits = [
            [p(3.0, -1.0), p(3.0, 1.0)],
            [p(8.0, 0.0), p(10.0, 0.0)],
            [p(-4.0, 0.0), p(-2.0, 0.0)],
            [p(2.0, 2.0 * ON_LINE), p(6.0, 2.0 * ON_LINE)],
            [p(4.0, 0.0), p(4.0, 0.0)],
            [p(f64::NAN, 0.0), p(5.0, 0.0)],
        ];
        assert_eq!(remaining(side, &slits), [side]);
        assert!(remaining([p(1.0, 0.0), p(1.0, 0.0)], &[]).is_empty());
    }

    #[test]
    fn uncut_stretches_clip_a_reversed_slit_on_a_sloping_side() {
        let p = Vec2::new;
        // Two 3-4-5 triangles along the side, the second covered by a longer slit.
        let left = remaining([p(1.0, 2.0), p(7.0, 10.0)], &[[p(10.0, 14.0), p(4.0, 6.0)]]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0][0], p(1.0, 2.0));
        assert!(left[0][1].dist(p(4.0, 6.0)) < ON_LINE);
    }

    #[test]
    fn uncut_stretches_keep_short_gaps_on_long_sides() {
        // A gap five times ON_LINE on a 1 m side is below the curve splitter's 1e-9 parameter step.
        let tip = Vec2::new(5e-7, 0.0);
        let end = Vec2::new(1000.0, 0.0);
        assert_eq!(
            remaining([Vec2::ZERO, end], &[[end, tip]]),
            [[Vec2::ZERO, tip]]
        );
    }

    #[test]
    fn uncut_stretches_require_overlap_and_gaps_longer_than_the_tolerance() {
        let cut = |a, b| [Vec2::new(a, 0.0), Vec2::new(b, 0.0)];
        let side = cut(0.0, 1.0);
        // Measure from zero so subtracting nearly equal coordinates cannot shift the boundary.
        for length in [0.5 * ON_LINE, ON_LINE] {
            assert_eq!(remaining(side, &[cut(-1.0, length)]), [side]);
            assert!(remaining(side, &[cut(length, 1.0)]).is_empty());
        }
        let longer = ON_LINE.next_up();
        assert_eq!(remaining(side, &[cut(-1.0, longer)]), [cut(longer, 1.0)]);
        assert_eq!(remaining(side, &[cut(longer, 1.0)]), [cut(0.0, longer)]);
    }

    #[test]
    fn uncut_stretches_include_slits_at_the_line_tolerance() {
        let side = [Vec2::ZERO, Vec2::new(1.0, 0.0)];
        let slit = |y| [Vec2::new(0.0, y), Vec2::new(1.0, y)];
        assert!(remaining(side, &[slit(ON_LINE)]).is_empty());
        assert_eq!(remaining(side, &[slit(ON_LINE.next_up())]), [side]);
    }

    /// Stretches of the x axis that overlap or meet end to end are one; one past a gap, and one
    /// on a parallel line, stay apart.
    #[test]
    fn stretches_on_one_line_that_meet_are_one() {
        let p = Vec2::new;
        let line = |a: f64, b: f64, y: f64| [p(a, y), p(b, y)];
        assert_eq!(
            join_stretches(
                vec![
                    line(8.0, 9.0, 0.0),
                    line(2.0, 5.0, 0.0),
                    line(0.0, 1.0, 1.0),
                    line(0.0, 2.0, 0.0),
                    line(4.0, 6.0, 0.0),
                ],
                1e-7
            ),
            [
                line(0.0, 6.0, 0.0),
                line(0.0, 1.0, 1.0),
                line(8.0, 9.0, 0.0)
            ]
        );
    }
}
