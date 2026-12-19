//! A convex section's outer loop moved inward by a wall, segment for segment, in closed form: the
//! inner outline of a constant inward wall of a uniform prism whose section it is.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                   | Upstream |
//! |------------------------|----------|
//! | [`inset_convex_loop`]  | none     |
//!
//! **What it covers.** A loop of lines and arcs, counter-clockwise, convex: every arc turns
//! counter-clockwise, and at every joint the next segment either runs on tangent to the one
//! before (the same direction) or, between two lines, turns left. Its turning adds up to one
//! whole turn, so the loop is a simple convex curve. A loop with any other segment, a joint that
//! turns right, a corner where a line meets an arc, or more than one turn is not inset (`None`),
//! and the caller takes its general route.
//!
//! **The inset.** Each line moves by the wall `t` along its left normal (into the region); each
//! arc keeps its centre and angles with radius `r - t`. At a tangent joint both segments move
//! along the same normal, so the joint moves by `t` along it and they stay tangent; at a corner
//! between two lines the new joint is where the moved lines meet. The region inside a convex loop
//! moved inward by `t` is convex too, and its boundary is each segment's moved copy wherever that
//! copy keeps a positive length: so when every moved line still runs the way it ran with more
//! than `tol` of length, and every arc keeps more than `tol` of radius, the moved segments, in
//! order, are that boundary exactly, one for one with the loop's. Where any segment would vanish
//! or turn round (a wall as thick as a narrow part of the section is wide), `None`.
//!
//! Deviations: none (no upstream counterpart). Recursion: none.

use crate::math::{det, Point2, Vec2};

use super::profile::{Loop2, Seg2};

/// How far from a whole turn the loop's turning may be, in radians: the angles are read off the
/// segments' own end tangents, each to a few ulps.
const TURN_SLACK: f64 = 1e-9;

/// How far apart two unit tangents may be and still count as one direction at a joint (the
/// sine of the angle between them).
const TANGENT_SLACK: f64 = 1e-9;

/// The most segments one loop may have.
const MAX_SEGMENTS: usize = 4096;

/// The unit vector at `angle`.
fn unit(angle: f64) -> Vec2 {
    let (sin, cos) = det::sin_cos(angle);
    Vec2::new(cos, sin)
}

/// `v` turned a quarter turn counter-clockwise.
fn left(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

/// The 2D cross product `a x b`.
fn cross(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// A segment's unit tangents at its start and end, along its direction of travel, and its turn
/// (an arc's sweep; 0 for a line). `None` for any segment but a line or a counter-clockwise arc,
/// or a degenerate one.
fn tangents(s: &Seg2) -> Option<(Vec2, Vec2, f64)> {
    match *s {
        Seg2::Line { a, b } if finite(a) && finite(b) => {
            let d = (b - a).unitize().ok()?;
            Some((d, d, 0.0))
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } if finite(center)
            && radius.is_finite()
            && radius > 0.0
            && start.is_finite()
            && sweep.is_finite()
            && sweep > 0.0 =>
        {
            Some((left(unit(start)), left(unit(start + sweep)), sweep))
        }
        _ => None,
    }
}

/// Both coordinates of `p` finite.
fn finite(p: Point2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Where the line through `p` along `d` meets the line through `q` along `e`, when they cross.
fn meet(p: Point2, d: Vec2, q: Point2, e: Vec2) -> Option<Point2> {
    let den = cross(d, e);
    if den.abs() <= f64::EPSILON {
        return None;
    }
    let s = cross(q - p, e) / den;
    let x = p + d * s;
    (x.x.is_finite() && x.y.is_finite()).then_some(x)
}

/// The convex loop `lp` moved inward by the wall `t`, segment `i` of the result the moved copy of
/// segment `i` of `lp`: `None` where `lp` is not a loop the module covers, or where a segment
/// would keep no more than `tol` of length or radius, or turn round (see the module).
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // each acceptance test refuses NaN too
pub fn inset_convex_loop(lp: &Loop2, t: f64, tol: f64) -> Option<Loop2> {
    let n = lp.segs.len();
    if n == 0 || n > MAX_SEGMENTS || !(t.is_finite() && t > 0.0 && tol.is_finite() && tol > 0.0) {
        return None;
    }
    let tans: Vec<(Vec2, Vec2, f64)> = lp.segs.iter().map(tangents).collect::<Option<_>>()?;
    // Each joint `i` (where segment `i` ends and `i + 1` starts): its moved place, and the turning.
    let mut joints = Vec::new();
    let mut turning = 0.0_f64;
    for i in 0..n {
        let (s, next) = (
            lp.segs.get(i)?,
            lp.segs.get(i + 1).or_else(|| lp.segs.first())?,
        );
        let ((_, out, sweep), (into, _, _)) =
            (*tans.get(i)?, *tans.get(i + 1).or_else(|| tans.first())?);
        turning += sweep;
        let at = s.end();
        if !(at.distance(next.start()) <= tol) {
            return None;
        }
        let (sin, cos) = (cross(out, into), out.dot(into));
        if sin.abs() <= TANGENT_SLACK && cos > 0.0 {
            joints.push(at + left(out) * t);
            continue;
        }
        // A corner: only between two lines, turning left.
        let (Seg2::Line { a, .. }, Seg2::Line { b, .. }) = (*s, *next) else {
            return None;
        };
        if sin <= TANGENT_SLACK {
            return None;
        }
        turning += det::atan2(sin, cos);
        joints.push(meet(a + left(out) * t, out, b + left(into) * t, into)?);
    }
    if (turning - std::f64::consts::TAU).abs() > TURN_SLACK {
        return None;
    }
    let mut segs = Vec::new();
    for i in 0..n {
        let from = *i
            .checked_sub(1)
            .map_or_else(|| joints.last(), |p| joints.get(p))?;
        let to = *joints.get(i)?;
        let moved = match *lp.segs.get(i)? {
            Seg2::Line { a, b } => {
                let (was, now) = (b - a, to - from);
                if !(now.length() > tol && was.dot(now) > 0.0) {
                    return None;
                }
                Seg2::Line { a: from, b: to }
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let r = radius - t;
                if !(r > tol) {
                    return None;
                }
                let arc = Seg2::Arc {
                    center,
                    radius: r,
                    start,
                    sweep,
                };
                // (both its joints are tangent ones, so it ends where they moved to)
                if !(arc.start().distance(from) <= tol && arc.end().distance(to) <= tol) {
                    return None;
                }
                arc
            }
            _ => return None,
        };
        segs.push(moved);
    }
    Some(Loop2 { segs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: Point2::new(a.0, a.1),
            b: Point2::new(b.0, b.1),
        }
    }

    fn arc(c: (f64, f64), radius: f64, start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: Point2::new(c.0, c.1),
            radius,
            start,
            sweep,
        }
    }

    /// The rectangle `[0, w] x [0, h]`, counter-clockwise from the origin.
    fn rectangle(w: f64, h: f64) -> Loop2 {
        Loop2 {
            segs: vec![
                line((0.0, 0.0), (w, 0.0)),
                line((w, 0.0), (w, h)),
                line((w, h), (0.0, h)),
                line((0.0, h), (0.0, 0.0)),
            ],
        }
    }

    /// The rectangle `[0, w] x [0, h]` with its corners rounded to radius `r`.
    fn rounded(w: f64, h: f64, r: f64) -> Loop2 {
        Loop2 {
            segs: vec![
                line((r, 0.0), (w - r, 0.0)),
                arc((w - r, r), r, -FRAC_PI_2, FRAC_PI_2),
                line((w, r), (w, h - r)),
                arc((w - r, h - r), r, 0.0, FRAC_PI_2),
                line((w - r, h), (r, h)),
                arc((r, h - r), r, FRAC_PI_2, FRAC_PI_2),
                line((0.0, h - r), (0.0, r)),
                arc((r, r), r, PI, FRAC_PI_2),
            ],
        }
    }

    fn area(lp: &Loop2) -> f64 {
        lp.signed_area().unwrap().value
    }

    #[test]
    fn a_rectangle_moves_in_by_the_wall_on_every_side() {
        let inner = inset_convex_loop(&rectangle(10.0, 6.0), 1.0, 1e-9).unwrap();
        assert_eq!(inner.segs.len(), 4);
        let ends: Vec<(f64, f64)> = inner
            .segs
            .iter()
            .map(|s| (s.start().x, s.start().y))
            .collect();
        let want = [(1.0, 1.0), (9.0, 1.0), (9.0, 5.0), (1.0, 5.0)];
        for (got, want) in ends.iter().zip(want) {
            assert!(
                (got.0 - want.0).abs() < 1e-12 && (got.1 - want.1).abs() < 1e-12,
                "{ends:?}"
            );
        }
        assert!((area(&inner) - 8.0 * 4.0).abs() < 1e-9);
    }

    /// A rounded rectangle keeps its arcs' centres; each radius loses the wall, and the area is
    /// the closed form `(w - 2t)(h - 2t) - (4 - pi)(r - t)^2`.
    #[test]
    fn a_rounded_rectangle_keeps_its_centres_and_loses_the_wall_from_each_radius() {
        let (w, h, r, t) = (95.0, 66.0, 6.0, 2.0);
        let inner = inset_convex_loop(&rounded(w, h, r), t, 1e-9).unwrap();
        assert_eq!(inner.segs.len(), 8);
        for (s, o) in inner.segs.iter().zip(&rounded(w, h, r).segs) {
            if let (
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                },
                Seg2::Arc {
                    center: c0,
                    start: s0,
                    sweep: w0,
                    ..
                },
            ) = (*s, *o)
            {
                assert_eq!((center, start, sweep), (c0, s0, w0));
                assert!((radius - (r - t)).abs() < 1e-12);
            }
        }
        let want = (w - 2.0 * t) * (h - 2.0 * t) - (4.0 - PI) * (r - t) * (r - t);
        assert!(
            (area(&inner) - want).abs() < 1e-9,
            "{} against {want}",
            area(&inner)
        );
    }

    #[test]
    fn a_circle_keeps_its_centre() {
        let circle = Loop2 {
            segs: vec![arc((3.0, 4.0), 5.0, 0.3, TAU)],
        };
        let inner = inset_convex_loop(&circle, 2.0, 1e-9).unwrap();
        assert!((area(&inner) - PI * 9.0).abs() < 1e-9);
    }

    /// Where a side or an arc would vanish or turn round, nothing is inset: the caller's general
    /// route decides.
    #[test]
    fn a_wall_that_closes_a_side_or_an_arc_is_not_inset() {
        assert!(
            inset_convex_loop(&rectangle(10.0, 6.0), 3.0, 1e-9).is_none(),
            "the short sides vanish"
        );
        assert!(
            inset_convex_loop(&rectangle(10.0, 6.0), 4.0, 1e-9).is_none(),
            "they turn round"
        );
        assert!(
            inset_convex_loop(&rounded(20.0, 20.0, 3.0), 3.0, 1e-9).is_none(),
            "the arcs close"
        );
        assert!(inset_convex_loop(&rounded(20.0, 20.0, 3.0), 2.9, 1e-9).is_some());
    }

    /// Only a convex loop of lines and counter-clockwise arcs is covered: a right turn, a
    /// clockwise loop, an arc meeting a line at a corner, or a cubic is left to the general route.
    /// A circle, a line or a rounded rectangle with a NaN or infinite coordinate is not inset:
    /// every acceptance test rejects NaN (rev-51 on #33419).
    #[test]
    fn a_loop_with_a_coordinate_not_finite_is_not_inset() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let circle = Loop2 {
                segs: vec![arc((bad, 0.0), 5.0, 0.0, TAU)],
            };
            assert!(inset_convex_loop(&circle, 1.0, 1e-6).is_none(), "{bad}");
            let circle = Loop2 {
                segs: vec![arc((0.0, bad), 5.0, 0.0, TAU)],
            };
            assert!(inset_convex_loop(&circle, 1.0, 1e-6).is_none(), "{bad}");
            let mut r = rounded(20.0, 10.0, 2.0);
            if let Some(Seg2::Arc { center, .. }) =
                r.segs.iter_mut().find(|s| matches!(s, Seg2::Arc { .. }))
            {
                center.x = bad;
            }
            assert!(inset_convex_loop(&r, 1.0, 1e-6).is_none(), "{bad}");
            let mut q = rectangle(20.0, 10.0);
            if let Some(Seg2::Line { a, .. }) = q.segs.first_mut() {
                a.y = bad;
            }
            assert!(inset_convex_loop(&q, 1.0, 1e-6).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_loop_the_inset_does_not_cover_is_not_inset() {
        let l_shape = Loop2 {
            segs: vec![
                line((0.0, 0.0), (10.0, 0.0)),
                line((10.0, 0.0), (10.0, 4.0)),
                line((10.0, 4.0), (4.0, 4.0)),
                line((4.0, 4.0), (4.0, 10.0)),
                line((4.0, 10.0), (0.0, 10.0)),
                line((0.0, 10.0), (0.0, 0.0)),
            ],
        };
        assert!(
            inset_convex_loop(&l_shape, 1.0, 1e-9).is_none(),
            "a right turn"
        );
        assert!(
            inset_convex_loop(&rectangle(10.0, 6.0).reversed(), 1.0, 1e-9).is_none(),
            "clockwise"
        );
        let d_shape = Loop2 {
            segs: vec![
                line((0.0, -5.0), (0.0, 5.0)),
                arc((0.0, 0.0), 5.0, FRAC_PI_2, PI),
            ],
        };
        assert!(
            inset_convex_loop(&d_shape, 1.0, 1e-9).is_none(),
            "a line meets an arc at a corner"
        );
        let cubic = Loop2 {
            segs: vec![
                line((0.0, 0.0), (10.0, 0.0)),
                Seg2::Cubic {
                    p0: Point2::new(10.0, 0.0),
                    p1: Point2::new(10.0, 5.0),
                    p2: Point2::new(0.0, 5.0),
                    p3: Point2::new(0.0, 0.0),
                },
            ],
        };
        assert!(inset_convex_loop(&cubic, 1.0, 1e-9).is_none(), "a cubic");
        assert!(
            inset_convex_loop(&rectangle(10.0, 6.0), 0.0, 1e-9).is_none(),
            "no wall"
        );
        assert!(inset_convex_loop(&rectangle(10.0, 6.0), f64::NAN, 1e-9).is_none());
    }
}
