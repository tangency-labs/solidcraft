//! Where the moved segments of a planar profile loop meet again at a corner (#32786): an arc
//! meeting a line, or two arcs of different circles, no longer meet at their old ends once each is
//! moved square to itself, so the corner goes to where their moved carriers cross, nearest the
//! old corner, and each arc is cut there.

use cad_values::{Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::prelude::*;

/// The incoming end and outgoing start at a corner of two coplanar straight edges moved to
/// their right by `moves`, about the unit `normal`. The edges run in loop order and meet at
/// `previous[1] = next[0]`. Crossing carriers give one point twice. Edges on one line moved
/// different distances keep both moved ends: a new straight edge must join them.
///
/// Two edges are on one line when each one's far end is within `tol` of the other's carrier.
/// Exact parallelism would not do: the halves of a split side in a turned plane differ by
/// rounding, and their moved carriers then cross nowhere near the corner. `None` for a
/// zero-length edge or a non-finite result.
#[must_use]
pub fn moved_line_corner(
    previous: [Vec3; 2],
    next: [Vec3; 2],
    normal: Vec3,
    moves: [f64; 2],
    tol: f64,
) -> Option<[Vec3; 2]> {
    let ([a, z], [b, w], [previous_move, next_move]) = (previous, next, moves);
    let (u, v) = (z - a, w - b);
    let (d, e) = (u.normalized()?, v.normalized()?);
    let previous_shift = d.cross(normal) * previous_move;
    let p = a + previous_shift;
    let q = b + e.cross(normal) * next_move;
    let c = d.cross(e);
    let cc = c.dot(c);
    let ends = if cc < 1e-24 || cc * u.dot(u).max(v.dot(v)) <= tol * tol {
        if (previous_move - next_move).abs() > tol {
            [z + previous_shift, q]
        } else {
            [q; 2]
        }
    } else {
        [p + d * ((q - p).cross(e).dot(c) / cc); 2]
    };
    ends.iter().all(|p| p.is_finite()).then_some(ends)
}

/// The carrier a segment is moved onto: the circle of its moved arc, or its line moved `d` to its
/// right (its moved end nearest the corner, and its unit direction).
enum Carrier {
    Circle(Vec2, f64),
    Line(Vec2, Vec2),
}

/// `s`'s carrier once moved: `moved`'s circle where it is an arc, else `s`'s line moved `d` to
/// its right; `None` for a free curve, or a line of no length. A line is held at its end nearest
/// `corner`: the crossing is worked out from that point, and an end far away would lose it to
/// cancellation (a line from (-1e9, -1e9) to a circle of radius 0.0011 was 1.7e-7 off).
fn carrier(s: &Seg2, moved: Option<&Seg2>, d: f64, corner: Vec2) -> Option<Carrier> {
    match (s, moved) {
        (_, Some(Seg2::Arc { center, radius, .. })) => Some(Carrier::Circle(*center, *radius)),
        (Seg2::Line { a, b }, None) => {
            let len = a.dist(*b);
            (len > 0.0).then(|| {
                let t = (*b - *a) * (1.0 / len);
                let end = if a.dist(corner) <= b.dist(corner) {
                    *a
                } else {
                    *b
                };
                Carrier::Line(end + Vec2::new(t.y, -t.x) * d, t)
            })
        }
        _ => None,
    }
}

/// Where the moved carriers of two segments meeting at `corner` cross, nearest `corner`: each is
/// the circle of its moved arc (`prev_moved`, `next_moved`), or its line moved `d` to its right.
/// `None` for a free curve, two lines (their corner is a line crossing, found elsewhere), or
/// carriers that don't cross.
#[must_use]
pub fn moved_corner(
    prev: &Seg2,
    prev_moved: Option<&Seg2>,
    next: &Seg2,
    next_moved: Option<&Seg2>,
    corner: Vec2,
    d: f64,
) -> Option<Vec2> {
    // How far the carriers may sit off where they should, from rounding alone: every point here
    // is made of the corner, the centres, the radii and the move `d` by a few operations, each off
    // by at most an ulp of the largest of them, so a gap below 16 ulps of their sum is a touch
    // (a line moved 99.99 onto a circle of radius 0.01 about a corner 100 away lands 1e-14 off,
    // while its distance to the circle is 1e-15).
    let size = |v: Vec2| v.x.abs() + v.y.abs();
    let reach =
        |c: Vec2, r: f64| 16.0 * f64::EPSILON * (size(corner) + size(c) + r.abs() + d.abs());
    let nearest = |p: Vec2, q: Vec2| {
        if p.dist(corner) <= q.dist(corner) {
            p
        } else {
            q
        }
    };
    match (
        carrier(prev, prev_moved, d, corner)?,
        carrier(next, next_moved, d, corner)?,
    ) {
        (Carrier::Circle(c, r), Carrier::Line(p, t))
        | (Carrier::Line(p, t), Carrier::Circle(c, r)) => {
            // In the circle's own frame: `h` runs from the centre square to the line (t a unit
            // vector), and the crossings lie `sqrt(r^2 - |h|^2)` either side of its foot. Not
            // `b^2 - (|w|^2 - r^2)`, which loses the crossing to cancellation when the line's
            // point `p` lies far from a small circle.
            let w = p - c;
            let h = w - t * w.dot(t);
            let foot = c + h;
            let disc = r * r - h.dot(h);
            // a line touching the circle may land outside it by rounding (`reach`)
            (h.dot(h).sqrt() <= r + reach(c, r)).then(|| {
                let root = if disc > 0.0 { disc.sqrt() } else { 0.0 };
                nearest(foot - t * root, foot + t * root)
            })
        }
        (Carrier::Circle(c0, r0), Carrier::Circle(c1, r1)) => {
            // circles touching may land apart by rounding (`reach`)
            circles_cross(c0, r0, c1, r1, reach(c0, r0) + reach(c1, r1), corner)
        }
        (Carrier::Line(..), Carrier::Line(..)) => None,
    }
}

/// Where the circles about `c0` (radius `r0`) and `c1` (radius `r1`) cross, nearest `near`;
/// circles whose centres are up to `slack` farther apart than an outer touch, or closer than an
/// inner one, touch (at the point between them). `None` for concentric circles, circles farther
/// apart, or a non-finite answer.
///
/// Worked out from the smaller circle's centre, with `l^2 - r^2` of the larger one taken as
/// `(l - r)(l + r)`: the plain `(l^2 + r0^2 - r1^2) / 2l` loses the small circle to cancellation
/// when the other is far larger (radii 1e6 and 0.002 gave a point 0.001 off the small circle).
#[must_use]
pub fn circles_cross(c0: Vec2, r0: f64, c1: Vec2, r1: f64, slack: f64, near: Vec2) -> Option<Vec2> {
    let (cs, rs, cl, rl) = if r0.abs() <= r1.abs() {
        (c0, r0, c1, r1)
    } else {
        (c1, r1, c0, r0)
    };
    let l = cs.dist(cl);
    // (also a NaN distance)
    if l.is_nan() || l <= 1e-12 {
        return None;
    }
    // the allowance is on the centres' distance, as the circles' own test: apart by more than
    // the radii's sum, or less than their difference, they miss
    let (big, small) = (rl.abs(), rs.abs());
    if l > big + small + slack || l < big - small - slack {
        return None;
    }
    let u = (cl - cs) * (1.0 / l);
    let x = ((l - rl) * (l + rl) + rs * rs) / (2.0 * l);
    let h2 = rs * rs - x * x;
    let half = if h2 > 0.0 { h2.sqrt() } else { 0.0 };
    let (m, n) = (cs + u * x, Vec2::new(-u.y, u.x) * half);
    let (p, q) = (m + n, m - n);
    let pick = if p.dist(near) <= q.dist(near) { p } else { q };
    (pick.x.is_finite() && pick.y.is_finite()).then_some(pick)
}

/// `arc` cut to run from `a` to `b` on its circle, turning the same way; `None` for a segment that
/// is not an arc, or a cut that keeps no arc or turns it round (no section of its loop).
#[must_use]
pub fn arc_between(arc: &Seg2, a: Vec2, b: Vec2) -> Option<Seg2> {
    let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *arc
    else {
        return None;
    };
    let turn = std::f64::consts::TAU;
    if !(center.x.is_finite()
        && center.y.is_finite()
        && start.is_finite()
        && sweep.is_finite()
        && sweep != 0.0
        && sweep.abs() < turn
        && a.x.is_finite()
        && a.y.is_finite()
        && b.x.is_finite()
        && b.y.is_finite()
        && a != center
        && b != center)
    {
        return None;
    }
    let s0 = (a.y - center.y).det_atan2(a.x - center.x);
    let s1 = (b.y - center.y).det_atan2(b.x - center.x);
    // Unwrap each endpoint relative to the original arc [0, orig] along `sign`: points on
    // the arc keep their position in [0, orig]; points in the exterior gap represent a
    // backward extension of `start` (`turn - u0 < PI`) or a forward extension of `end`
    // (`u1 - orig < PI`). Reversed trims on the arc give `p1 < p0`, over-extensions across
    // the gap give `p1 - p0 >= turn`, and extensions that shift the gap past its original
    // midpoint stay valid as long as `p1 - p0 < turn - 1e-9`.
    let sign = sweep.signum();
    let orig = sweep.abs();
    let half = std::f64::consts::PI;
    let u0 = ((s0 - start) * sign).rem_euclid(turn);
    let u1 = ((s1 - start) * sign).rem_euclid(turn);
    let p0 = if u0 <= orig {
        u0
    } else if turn - u0 < half {
        u0 - turn
    } else {
        return None;
    };
    let p1 = if u1 <= orig || u1 - orig < half {
        u1
    } else {
        return None;
    };
    let span = p1 - p0;
    (span > 1e-9 && span < turn - 1e-9).then_some(Seg2::Arc {
        center,
        radius,
        start: s0,
        sweep: sign * span,
    })
}

/// A corner a tapered loop's walls open out at, closed as the draft's corner mode builds it
/// (#32786): the incoming segment's end and the outgoing one's start, each moved `d` to its right,
/// and the pieces that join them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenCorner {
    /// The incoming segment's end, moved.
    pub end: Vec2,
    /// The outgoing segment's start, moved.
    pub start: Vec2,
    /// From `end` to `start`, in order: one arc (round), or the two runs along the end tangents
    /// to where they cross (tangent; one line where the tangents are parallel).
    pub pieces: [Option<Seg2>; 2],
}

/// Closes the corner between an incoming segment ending at `p` with unit tangent `tin` and an
/// outgoing one starting at `q` with unit tangent `tout`, both moved `d` to their right, at a
/// corner the walls open out at (`tin x tout` has the sign of `d`). `round`: an arc of radius
/// `|d|` about `q`, as a cone about the corner gives at one height; otherwise each moved segment
/// runs on along its end tangent until the two meet, as flat faces do.
#[must_use]
pub fn opening_corner(p: Vec2, tin: Vec2, q: Vec2, tout: Vec2, d: f64, round: bool) -> OpenCorner {
    let right = |t: Vec2| Vec2::new(t.y, -t.x);
    let (end, start) = (p + right(tin) * d, q + right(tout) * d);
    let turn = tin.cross(tout);
    let pieces = if round {
        let from = end - q;
        [
            Some(Seg2::Arc {
                center: q,
                radius: d.abs(),
                start: from.y.det_atan2(from.x),
                sweep: turn.det_atan2(tin.dot(tout)),
            }),
            None,
        ]
    } else if turn.abs() < 1e-12 {
        [Some(Seg2::Line { a: end, b: start }), None]
    } else {
        // end + t tin = start - u tout: t = ((start - end) x tout) / (tin x tout).
        let m = end + tin * ((start - end).cross(tout) / turn);
        [
            Some(Seg2::Line { a: end, b: m }),
            Some(Seg2::Line { a: m, b: start }),
        ]
    };
    OpenCorner { end, start, pieces }
}

/// The sharp corner a round stands in for (#34077): where the line `before` and the line `after`
/// meet once run on, when `arc` joins them, turning off each by at most `smooth` (radians), and
/// the meeting lies on from `before`'s end and back from `after`'s start. `None` for any other
/// run: a neighbour that is not a line, a joint that kinks, parallel lines, or lines that meet
/// behind their ends.
#[must_use]
pub fn round_sharp(before: &Seg2, arc: &Seg2, after: &Seg2, smooth: f64) -> Option<Vec2> {
    let (Seg2::Line { a: p, b: q }, Seg2::Arc { .. }, Seg2::Line { a: r, b: s }) =
        (*before, *arc, *after)
    else {
        return None;
    };
    let (u, v) = ((q - p).normalized()?, (s - r).normalized()?);
    if u.angle_between(arc.start_tangent()) > smooth || arc.end_tangent().angle_between(v) > smooth
    {
        return None;
    }
    let sharp = crate::plate_layout::lines_meet(q, u, r, v)?;
    ((sharp - q).dot(u) > 0.0 && (r - sharp).dot(v) > 0.0).then_some(sharp)
}

/// Which way a counter-clockwise loop runs past the rounded corner at each end of its line from
/// `a` to `b`: whether the next line past the round goes to the loop's inside of that line
/// (square to it or at a slant), or back out. At `a`, then at `b`; `None` at an end with no
/// rounded corner, and at both where no line of `segs` runs from `a` to `b` within `tol`.
#[must_use]
pub fn past_rounds(segs: &[Seg2], a: Vec2, b: Vec2, tol: f64) -> [Option<bool>; 2] {
    let n = segs.len();
    let on =
        |s: &Seg2| matches!(*s, Seg2::Line { a: p, b: q } if p.dist(a) <= tol && q.dist(b) <= tol);
    let Some(k) = segs.iter().position(on) else {
        return [None, None];
    };
    let inward = (b - a).perp();
    let past = |back: bool| {
        let at = |m: usize| segs.get(if back { (k + n - m) % n } else { (k + m) % n });
        if matches!(at(1)?, Seg2::Line { .. }) {
            return None;
        }
        let line = (2..n)
            .filter_map(at)
            .find(|s| matches!(s, Seg2::Line { .. }))?;
        let way = if back {
            line.start() - line.end()
        } else {
            line.end() - line.start()
        };
        Some(way.dot(inward) > 0.0)
    };
    [past(true), past(false)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two consecutive halves of the bottom side of a 20 by 10 sheet, moved 3 to the right
    /// of their +X directions. Moving only one half requires a join 3 long at the split;
    /// moving both keeps their shared corner at (10, -3, 0).
    #[test]
    fn parallel_lines_moved_apart_keep_both_ends() {
        let left = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        let right = [left[1], Vec3::new(20.0, 0.0, 0.0)];
        for (moves, wanted) in [
            ([3.0, 0.0], [Vec3::new(10.0, -3.0, 0.0), left[1]]),
            ([0.0, 3.0], [left[1], Vec3::new(10.0, -3.0, 0.0)]),
            ([3.0, 3.0], [Vec3::new(10.0, -3.0, 0.0); 2]),
            ([0.0, 0.0], [left[1]; 2]),
        ] {
            assert_eq!(
                moved_line_corner(left, right, Vec3::Z, moves, 1e-6),
                Some(wanted),
                "moves {moves:?}"
            );
        }
    }

    /// The far end of the second half is 1e-13 to either side of the first half's line, as
    /// rounding leaves it in a turned plane: still one line, so both moved ends stay, within
    /// that rounding. 0.01 aside is a real corner: the unmoved line y = 0.001 (x - 10) and the
    /// line y = -3 cross at x = 10 - 3000.
    #[test]
    fn halves_of_a_side_off_by_rounding_are_on_one_line() {
        let left = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        for off in [1e-13, -1e-13] {
            let right = [left[1], Vec3::new(20.0, off, 0.0)];
            let [end, start] = moved_line_corner(left, right, Vec3::Z, [3.0, 0.0], 1e-6).unwrap();
            assert!((end - Vec3::new(10.0, -3.0, 0.0)).dot(Vec3::X).abs() < 1e-12);
            assert!(
                (end.y + 3.0).abs() < 1e-12 && start == left[1],
                "{end:?} {start:?}"
            );
        }
        let right = [left[1], Vec3::new(20.0, 0.01, 0.0)];
        let [end, start] = moved_line_corner(left, right, Vec3::Z, [3.0, 0.0], 1e-6).unwrap();
        assert!(end == start && (end.x + 2990.0).abs() < 1e-6, "{end:?}");
    }

    /// Unequal consecutive lengths, turned into the YZ plane, use the same construction.
    /// A perpendicular corner still meets at one point on both moved carriers.
    #[test]
    fn moved_line_corners_follow_the_plane_and_keep_crossings() {
        let incoming = [Vec3::ZERO, Vec3::new(0.0, 10.0, 0.0)];
        let next = [incoming[1], Vec3::new(0.0, 30.0, 0.0)];
        assert_eq!(
            moved_line_corner(incoming, next, Vec3::X, [3.0, 0.0], 1e-6),
            Some([Vec3::new(0.0, 10.0, -3.0), incoming[1]])
        );
        let next = [incoming[1], Vec3::new(0.0, 10.0, 10.0)];
        assert_eq!(
            moved_line_corner(incoming, next, Vec3::X, [3.0, 2.0], 1e-6),
            Some([Vec3::new(0.0, 12.0, -3.0); 2])
        );
    }

    /// A square corner turning left, (1, 0) then (0, 1), at the origin, the walls moved 1 to the
    /// right (outwards, so they open out): the incoming end moves to (0, -1) and the outgoing start
    /// to (1, 0). Round joins them by the quarter arc of radius 1 about the corner, from -90 deg
    /// through +90 deg; Tangent runs the line y = -1 on and the line x = 1 back to where they
    /// cross, (1, -1).
    #[test]
    fn an_opening_corner_is_closed_round_or_by_its_tangents() {
        let (o, tin, tout) = (
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
        );
        let round = opening_corner(o, tin, o, tout, 1.0, true);
        assert_eq!(
            (round.end, round.start),
            (Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0))
        );
        let [Some(arc), None] = round.pieces else {
            panic!("{round:?}")
        };
        assert!(
            matches!(arc, Seg2::Arc { radius, .. } if radius == 1.0),
            "{arc:?}"
        );
        assert!(
            arc.start().dist(round.end) < 1e-15 && arc.end().dist(round.start) < 1e-15,
            "{arc:?}"
        );
        let flat = opening_corner(o, tin, o, tout, 1.0, false);
        let [Some(Seg2::Line { a, b }), Some(Seg2::Line { a: c, b: e })] = flat.pieces else {
            panic!("{flat:?}")
        };
        assert_eq!(
            (a, b, c, e),
            (
                flat.end,
                Vec2::new(1.0, -1.0),
                Vec2::new(1.0, -1.0),
                flat.start
            )
        );
    }

    /// A circle of radius 1e6 about (-1e6, 0) and one of radius 0.002 about (0, -0.001) cross
    /// 0.001 from the small one's centre (#32786 review): the point lies on both circles, within
    /// their rounding. The plain formula lost `l^2 - r^2` of the large one and gave a point
    /// 0.001 off the small circle.
    #[test]
    fn circles_of_very_different_radii_cross_on_both() {
        let (c0, r0) = (Vec2::new(-1e6, 0.0), 1e6);
        let (c1, r1) = (Vec2::new(0.0, -0.001), 0.002);
        let p = circles_cross(c0, r0, c1, r1, 0.0, Vec2::new(0.0, 0.0)).unwrap();
        assert!(
            (p.dist(c1) - r1).abs() < 1e-12,
            "{} off the small circle",
            p.dist(c1) - r1
        );
        assert!(
            (p.dist(c0) - r0).abs() < 1e-9,
            "{} off the large circle",
            p.dist(c0) - r0
        );
        assert_eq!(
            circles_cross(c1, r1, c0, r0, 0.0, Vec2::new(0.0, 0.0)),
            Some(p)
        );
    }

    /// Circles of radius 1 and 2 touch when their centres lie 1 or 3 apart, and the allowance is
    /// on that distance, as kernel-solidcore's all-arc sections took it (#32786 review): 0.75e-9
    /// inside an inner touch is a touch with a slack of 1e-9, and 1.25e-9 past an outer one is a
    /// miss. A slack on the crossing's offset from the small centre turned both the other way.
    #[test]
    fn circles_touch_within_the_slack_on_their_centres_distance() {
        let o = Vec2::new(0.0, 0.0);
        let inner = circles_cross(o, 2.0, Vec2::new(1.0 - 0.75e-9, 0.0), 1.0, 1e-9, o);
        assert!(
            inner.is_some_and(|p| (p.dist(o) - 2.0).abs() < 1e-8),
            "{inner:?}"
        );
        assert_eq!(
            circles_cross(o, 2.0, Vec2::new(3.0 + 1.25e-9, 0.0), 1.0, 1e-9, o),
            None
        );
        assert!(circles_cross(o, 2.0, Vec2::new(3.0 + 0.75e-9, 0.0), 1.0, 1e-9, o).is_some());
        assert_eq!(
            circles_cross(o, 2.0, Vec2::new(1.0 - 1.25e-9, 0.0), 1.0, 1e-9, o),
            None
        );
    }

    /// An arc of TAU - 0.4 (radius 0.11, from 0.2) cut between its circle's crossings with its
    /// moved chord, (-0.0893, +-0.0642), keeps the short arc of 1.246 on the same side (#32786
    /// review): its sweep shrank by more than PI, which the old test refused. The same points
    /// the other way round give the arc over the other side, which is still refused.
    #[test]
    fn a_long_arc_cut_much_shorter_is_kept_and_one_turned_round_is_not() {
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 0.11,
            start: 0.2,
            sweep: std::f64::consts::TAU - 0.4,
        };
        let (a, b) = (
            Vec2::new(-0.089_334_22, 0.064_182_53),
            Vec2::new(-0.089_334_22, -0.064_182_53),
        );
        let Some(Seg2::Arc { sweep, .. }) = arc_between(&arc, a, b) else {
            panic!("the shortened arc must be kept");
        };
        assert!((sweep - 1.246_008_24).abs() < 1e-6, "{sweep}");
        assert!(arc_between(&arc, b, a).is_none());
    }

    /// A half disc of radius 11 on the x axis, its arc moved in by 1 (radius 10) and its diameter
    /// moved up by 1 (y = 1): the corners go to where the circle crosses the line, x = ±sqrt(99),
    /// not to the old ends' (±10, 0). Two arcs of different circles meet where the circles cross.
    #[test]
    fn a_moved_arc_and_line_meet_where_circle_and_line_cross() {
        let o = Vec2::new(0.0, 0.0);
        let arc = Seg2::Arc {
            center: o,
            radius: 11.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        let moved = Seg2::Arc {
            center: o,
            radius: 10.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        // the diameter from (-11, 0) to (11, 0): its right is -y, so a move of -1 lifts it to y = 1
        let line = Seg2::Line {
            a: Vec2::new(-11.0, 0.0),
            b: Vec2::new(11.0, 0.0),
        };
        let at =
            moved_corner(&arc, Some(&moved), &line, None, Vec2::new(-11.0, 0.0), -1.0).unwrap();
        assert!(
            (at.x + 99f64.sqrt()).abs() < 1e-12 && (at.y - 1.0).abs() < 1e-12,
            "{at:?}"
        );
        let at = moved_corner(&line, None, &arc, Some(&moved), Vec2::new(11.0, 0.0), -1.0).unwrap();
        assert!(
            (at.x - 99f64.sqrt()).abs() < 1e-12 && (at.y - 1.0).abs() < 1e-12,
            "{at:?}"
        );
        // a line from far away to a small circle (the review of #32789): from (-100000, 0) to
        // (0.001, 0), moved 0.0001 to its right (y = -0.0001), meets the circle of radius 0.0011
        // at x = sqrt(0.0011^2 - 0.0001^2); the old `b^2 - (|w|^2 - r^2)` gave 0.00138
        let small = Seg2::Arc {
            center: o,
            radius: 0.0011,
            start: 0.0,
            sweep: 1.0,
        };
        let far = Seg2::Line {
            a: Vec2::new(-100_000.0, 0.0),
            b: Vec2::new(0.001, 0.0),
        };
        let at = moved_corner(
            &far,
            None,
            &small,
            Some(&small),
            Vec2::new(0.001, 0.0),
            0.0001,
        )
        .unwrap();
        let x = (0.0011f64 * 0.0011 - 0.0001 * 0.0001).sqrt();
        assert!(
            (at.x - x).abs() < 1e-12 && (at.y + 0.0001).abs() < 1e-15,
            "{at:?}, expected ({x}, -0.0001)"
        );
        // a diagonal line from far away (the second review): from (-1e9, -1e9) to (s, s) on y = x,
        // moved 0.0001 to its right, meets the same circle at the foot of the origin on it plus
        // sqrt(r^2 - d^2) along it; anchored at its far end it was 1.7e-7 off
        let s = 0.000_707_106_781;
        let diag = Seg2::Line {
            a: Vec2::new(-1e9, -1e9),
            b: Vec2::new(s, s),
        };
        let at = moved_corner(&diag, None, &small, Some(&small), Vec2::new(s, s), 0.0001).unwrap();
        let u = std::f64::consts::FRAC_1_SQRT_2;
        let along = (0.0011f64 * 0.0011 - 0.0001 * 0.0001).sqrt();
        let want = Vec2::new(0.0001 * u + u * along, -0.0001 * u + u * along);
        assert!(at.dist(want) < 1e-15, "{at:?}, expected {want:?}");
        // nearly touching, from the third review: an arc of radius 100 about the origin, moved
        // -99.99 to radius 0.01, after a line from (99.980001000025, -0.9998) to its start (100, 0)
        // moved the same; the line lands 1e-14 off the circle by rounding, a touch, not a miss
        let big = Seg2::Arc {
            center: o,
            radius: 100.0,
            start: 0.0,
            sweep: 1.0,
        };
        let shrunk = Seg2::Arc {
            center: o,
            radius: 100.0 - 99.99,
            start: 0.0,
            sweep: 1.0,
        };
        let chord = Seg2::Line {
            a: Vec2::new(99.980_001_000_025, -0.9998),
            b: Vec2::new(100.0, 0.0),
        };
        let at = moved_corner(
            &chord,
            None,
            &big,
            Some(&shrunk),
            Vec2::new(100.0, 0.0),
            -99.99,
        )
        .expect("the moved line touches the shrunk circle");
        assert!((at.dist(o) - (100.0 - 99.99)).abs() < 1e-12, "{at:?}");
        // a line touching the circle (y = -0.0011) still meets it, at its foot
        let at = moved_corner(
            &far,
            None,
            &small,
            Some(&small),
            Vec2::new(0.001, 0.0),
            0.0011,
        )
        .unwrap();
        assert!(at.x.abs() < 1e-9 && (at.y + 0.0011).abs() < 1e-15, "{at:?}");
        // circles of radius 5 about (0, 0) and (6, 0) cross at x = 3, y = ±4: the one nearest (3, 5)
        let c1 = Seg2::Arc {
            center: Vec2::new(6.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: 1.0,
        };
        let c0 = Seg2::Arc {
            center: o,
            radius: 5.0,
            start: 0.0,
            sweep: 1.0,
        };
        let at = moved_corner(&c0, Some(&c0), &c1, Some(&c1), Vec2::new(3.0, 5.0), 0.0).unwrap();
        assert!(
            (at.x - 3.0).abs() < 1e-12 && (at.y - 4.0).abs() < 1e-12,
            "{at:?}"
        );
        // two lines are not this corner's; a line that misses the circle has none
        assert!(moved_corner(&line, None, &line, None, o, 1.0).is_none());
        assert!(moved_corner(&arc, Some(&moved), &line, None, o, -20.0).is_none());
    }

    /// The moved arc cut between the corners keeps its turn: from sqrt(99) round to -sqrt(99)
    /// through the top, counter-clockwise; a cut to one point keeps nothing.
    #[test]
    fn an_arc_cut_between_two_points_keeps_its_turn() {
        let o = Vec2::new(0.0, 0.0);
        let moved = Seg2::Arc {
            center: o,
            radius: 10.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        let (a, b) = (
            Vec2::new(99f64.sqrt(), 1.0),
            Vec2::new(-(99f64.sqrt()), 1.0),
        );
        let Some(Seg2::Arc {
            start,
            sweep,
            radius,
            ..
        }) = arc_between(&moved, a, b)
        else {
            panic!("no arc");
        };
        let half = 1.0f64.det_atan2(99f64.sqrt());
        assert!(
            (start - half).abs() < 1e-12
                && (sweep - (std::f64::consts::PI - 2.0 * half)).abs() < 1e-12
        );
        assert!((radius - 10.0).abs() < 1e-15);
        assert!(arc_between(&moved, a, a).is_none());
        let line = Seg2::Line { a, b };
        assert!(arc_between(&line, a, b).is_none());
    }

    /// A quarter round of radius 5 from (0, 5) to (5, 0), between the line down from (0, 40) and
    /// the line on to (40, 0), stands in for the sharp at the origin. Kinked, between parallel
    /// lines (a half turn), or beside an arc, it stands in for none.
    #[test]
    fn a_round_between_two_lines_stands_in_for_the_sharp_they_meet_at() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
            a: Vec2::new(a.0, a.1),
            b: Vec2::new(b.0, b.1),
        };
        let arc = |c: (f64, f64), start: f64, sweep: f64| Seg2::Arc {
            center: Vec2::new(c.0, c.1),
            radius: 5.0,
            start,
            sweep,
        };
        let round = arc((5.0, 5.0), PI, FRAC_PI_2);
        let (down, on) = (line((0.0, 40.0), (0.0, 5.0)), line((5.0, 0.0), (40.0, 0.0)));
        let sharp = round_sharp(&down, &round, &on, 1e-6).expect("a sharp");
        assert!(sharp.dist(Vec2::new(0.0, 0.0)) < 1e-12, "{sharp:?}");
        let kinked = line((-10.0, 5.0), (0.0, 5.0));
        assert_eq!(round_sharp(&kinked, &round, &on, 1e-6), None);
        let half = arc((10.0, 5.0), -FRAC_PI_2, PI);
        let (out, back) = (
            line((0.0, 0.0), (10.0, 0.0)),
            line((10.0, 10.0), (0.0, 10.0)),
        );
        assert_eq!(round_sharp(&out, &half, &back, 1e-6), None);
        assert_eq!(round_sharp(&round, &round, &on, 1e-6), None);
    }

    #[test]
    fn arc_between_keeps_asymmetric_sub_arcs_and_rejects_reversed_near_zero_cuts() {
        let pt = |angle: f64| Vec2::new(angle.det_cos(), angle.det_sin());
        let o = Vec2::new(0.0, 0.0);
        // 240° CCW arc trimmed asymmetrically to [0°, 40°] and [200°, 240°].
        let wide_ccw = Seg2::Arc {
            center: o,
            radius: 1.0,
            start: 0.0,
            sweep: 240.0_f64.to_radians(),
        };
        let Some(Seg2::Arc { sweep: s_first, .. }) =
            arc_between(&wide_ccw, pt(0.0), pt(40.0_f64.to_radians()))
        else {
            panic!("first 40° sub-arc of 240° CCW arc must be kept");
        };
        assert!((s_first - 40.0_f64.to_radians()).abs() < 1e-12, "{s_first}");
        let Some(Seg2::Arc { sweep: s_last, .. }) = arc_between(
            &wide_ccw,
            pt(200.0_f64.to_radians()),
            pt(240.0_f64.to_radians()),
        ) else {
            panic!("last 40° sub-arc of 240° CCW arc must be kept");
        };
        assert!((s_last - 40.0_f64.to_radians()).abs() < 1e-12, "{s_last}");
        assert!(arc_between(&wide_ccw, pt(40.0_f64.to_radians()), pt(0.0)).is_none());

        // 240° CW arc trimmed asymmetrically to [0°, -40°].
        let wide_cw = Seg2::Arc {
            center: o,
            radius: 1.0,
            start: 0.0,
            sweep: -240.0_f64.to_radians(),
        };
        let Some(Seg2::Arc { sweep: s_cw, .. }) =
            arc_between(&wide_cw, pt(0.0), pt(-40.0_f64.to_radians()))
        else {
            panic!("first 40° sub-arc of 240° CW arc must be kept");
        };
        assert!((s_cw + 40.0_f64.to_radians()).abs() < 1e-12, "{s_cw}");
        assert!(arc_between(&wide_cw, pt(-40.0_f64.to_radians()), pt(0.0)).is_none());

        // Slightly reversed near-zero cut near the start of a long arc must be rejected.
        let long_arc = Seg2::Arc {
            center: o,
            radius: 1.0,
            start: 0.0,
            sweep: 4.0,
        };
        assert!(arc_between(&long_arc, pt(0.1), pt(0.1 - 1e-12)).is_none());

        // Extension past original endpoints of a 90° arc.
        let quarter = Seg2::Arc {
            center: o,
            radius: 1.0,
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let Some(Seg2::Arc { sweep: s_ext, .. }) = arc_between(
            &quarter,
            pt(-15.0_f64.to_radians()),
            pt(105.0_f64.to_radians()),
        ) else {
            panic!("extended arc must be kept");
        };
        assert!((s_ext - 120.0_f64.to_radians()).abs() < 1e-12, "{s_ext}");
        assert!(
            arc_between(
                &quarter,
                pt(105.0_f64.to_radians()),
                pt(-15.0_f64.to_radians())
            )
            .is_none()
        );

        // Moving-gap extension: a 350° CCW unit arc closed through (0.4, 0) and offset by
        // d = 0.1 extends `start` past the original 355° gap midpoint (-5.216°) while `end`
        // extends to -5.327°, leaving a valid ~359.889° CCW arc.
        let almost_full = Seg2::Arc {
            center: o,
            radius: 1.0,
            start: 0.0,
            sweep: 350.0_f64.to_radians(),
        };
        let almost_full_moved = Seg2::Arc {
            center: o,
            radius: 1.1,
            start: 0.0,
            sweep: 350.0_f64.to_radians(),
        };
        let apex = Vec2::new(0.4, 0.0);
        let line_in = Seg2::Line {
            a: apex,
            b: almost_full.start(),
        };
        let line_out = Seg2::Line {
            a: almost_full.end(),
            b: apex,
        };
        let a_ext = moved_corner(
            &line_in,
            None,
            &almost_full,
            Some(&almost_full_moved),
            almost_full.start(),
            0.1,
        )
        .unwrap();
        let b_ext = moved_corner(
            &almost_full,
            Some(&almost_full_moved),
            &line_out,
            None,
            almost_full.end(),
            0.1,
        )
        .unwrap();
        let Some(Seg2::Arc {
            sweep: s_moving, ..
        }) = arc_between(&almost_full_moved, a_ext, b_ext)
        else {
            panic!("moving-gap extension past original midpoint must be kept");
        };
        assert!(
            (s_moving - 359.88877262_f64.to_radians()).abs() < 1e-6,
            "{s_moving}"
        );
        assert!(arc_between(&almost_full_moved, b_ext, a_ext).is_none());
        // Over-extending past a full turn across the gap must still be rejected.
        assert!(
            arc_between(
                &almost_full_moved,
                pt(-6.0_f64.to_radians()) * 1.1,
                pt(-5.0_f64.to_radians()) * 1.1,
            )
            .is_none()
        );
    }

    /// A 10 x 4 plate with its right corners rounded by 1; then its top corner's round runs on
    /// into a step that goes back out.
    #[test]
    fn a_line_says_which_way_the_loop_runs_past_its_rounds() {
        let p = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let round = |x, y, start| Seg2::Arc {
            center: p(x, y),
            radius: 1.0,
            start,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let mut plate = vec![
            line(p(0.0, 0.0), p(9.0, 0.0)),
            round(9.0, 1.0, -std::f64::consts::FRAC_PI_2),
            line(p(10.0, 1.0), p(10.0, 3.0)),
            round(9.0, 3.0, 0.0),
            line(p(9.0, 4.0), p(0.0, 4.0)),
            line(p(0.0, 4.0), p(0.0, 0.0)),
        ];
        let right = (p(10.0, 1.0), p(10.0, 3.0));
        assert_eq!(
            past_rounds(&plate, right.0, right.1, 1e-9),
            [Some(true), Some(true)]
        );
        assert_eq!(
            past_rounds(&plate, p(0.0, 4.0), p(0.0, 0.0), 1e-9),
            [None, None]
        );
        assert_eq!(
            past_rounds(&plate, p(0.0, 1.0), p(5.0, 1.0), 1e-9),
            [None, None]
        );
        plate[4] = line(p(9.0, 4.0), p(12.0, 4.5));
        plate[5] = line(p(12.0, 4.5), p(0.0, 0.0));
        assert_eq!(
            past_rounds(&plate, right.0, right.1, 1e-9),
            [Some(true), Some(false)]
        );
    }
}
