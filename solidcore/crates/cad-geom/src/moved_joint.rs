//! The joint of two pieces of one smooth curve, moved along it ([`moved_joint`]).

use cad_values::{Seg2, Vec2};

use crate::prelude::*;

/// How far over its end a piece is followed at most, as a share of it.
const FARTHEST: f64 = 0.25;

/// How far apart (radians) the two pieces may run at the new joint, to be one smooth curve there.
const ONE_WAY: f64 = 1e-7;

/// The pieces `before` and `after` of one curve, where the first ends and the second starts, with
/// their joint moved to `to` on one of them: that one is cut there and the other goes on to it.
/// Together they are the same curve as before. An ellipse's quarters go on exactly, as they are one
/// conic.
///
/// `None` where the other piece does not get within `tol` of `to` or runs another way there: the two
/// are not one curve that far. A line, an arc and a Bézier past its end by more than a quarter of
/// it give `None` too.
#[must_use]
pub fn moved_joint(before: &Seg2, after: &Seg2, to: Vec2, tol: f64) -> Option<(Seg2, Seg2)> {
    if (to - after.start()).dot(after.start_tangent()) < 0.0 {
        let (b, a) = moved_on(&after.reversed(), &before.reversed(), to, tol)?;
        return Some((a.reversed(), b.reversed()));
    }
    moved_on(before, after, to, tol)
}

/// [`moved_joint`] with `to` on `after`.
fn moved_on(before: &Seg2, after: &Seg2, to: Vec2, tol: f64) -> Option<(Seg2, Seg2)> {
    let shorter = after.part(after.closest_param(to), 1.0);
    let longer = gone_on(before, to)?;
    let near = shorter.start().dist(to) <= tol && longer.end().dist(to) <= tol;
    let one_way = longer.end_tangent().cross(shorter.start_tangent()).abs() <= ONE_WAY;
    (near && one_way).then_some((longer, shorter))
}

/// `seg` with its end moved on along its own curve to the place nearest `to`.
fn gone_on(seg: &Seg2, to: Vec2) -> Option<Seg2> {
    let mut t = 1.0;
    for _ in 0..8 {
        let d = seg.derivative(t);
        t += (to - seg.point_at(t)).dot(d) / d.len2();
        if !(1.0..=1.0 + FARTHEST).contains(&t) {
            return None;
        }
    }
    // De Casteljau's construction past the end, each control point with its weight.
    let mut level: Vec<(Vec2, f64)> = match *seg {
        Seg2::Line { .. } | Seg2::Arc { .. } => return None,
        Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].map(|p| (p, 1.0)).to_vec(),
        Seg2::Conic { a, apex, b, w } => vec![(a, 1.0), (apex * w, w), (b, 1.0)],
        Seg2::Bezier { n, ref p } => p
            .iter()
            .take(usize::from(n) + 1)
            .map(|p| (*p, 1.0))
            .collect(),
    };
    let mut controls = Vec::with_capacity(8);
    while let Some(first) = level.first() {
        controls.push(*first);
        level = level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(p, q)| (p.0 * (1.0 - t) + q.0 * t, p.1 * (1.0 - t) + q.1 * t))
            .collect();
    }
    if let Seg2::Conic { a, .. } = *seg {
        let [_, (apex, w), (b, end)] = controls[..] else {
            return None;
        };
        return (w > 0.0 && end > 0.0).then(|| Seg2::Conic {
            a,
            apex: apex / w,
            b: b / end,
            w: w / end.sqrt(),
        });
    }
    let points: Vec<Vec2> = controls.into_iter().map(|(p, _)| p).collect();
    crate::profile::bezier(&points)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// A quarter of the ellipse of half axes `a` and `b` that starts at the angle `t`.
    fn quarter(a: f64, b: f64, t: f64) -> Seg2 {
        let (s0, c0) = t.det_sin_cos();
        Seg2::Conic {
            a: Vec2::new(a * c0, b * s0),
            apex: Vec2::new(a * (c0 - s0), b * (s0 + c0)),
            b: Vec2::new(-a * s0, b * c0),
            w: std::f64::consts::FRAC_1_SQRT_2,
        }
    }

    /// Two quarters of an ellipse with their joint moved either way by up to 0.3 mm: every point of
    /// both still fits `(x/a)^2 + (y/b)^2 = 1`, and moved back they are the quarters again.
    #[test]
    fn the_joint_of_an_ellipses_quarters_moves_along_it() {
        let (a, b) = (14.67, 11.289);
        let (before, after) = (
            quarter(a, b, -std::f64::consts::FRAC_PI_2),
            quarter(a, b, 0.0),
        );
        let old = after.start();
        for along in [0.3, 0.00087, 1e-5, -0.02, -0.3] {
            let t = along / b;
            let to = Vec2::new(a * t.det_cos(), b * t.det_sin());
            let (p, q) = moved_joint(&before, &after, to, 1e-9).unwrap();
            assert_eq!((p.start(), q.end()), (before.start(), after.end()));
            assert!(
                p.end().dist(to) < 1e-12 && q.start().dist(to) < 1e-12,
                "{along}"
            );
            for s in [p, q] {
                for i in 0..=16 {
                    let at = s.point_at(f64::from(i) / 16.0);
                    let off = (at.x / a).det_hypot(at.y / b) - 1.0;
                    assert!(off.abs() < 1e-13, "{along}: {off:e}");
                }
            }
            let (p, q) = moved_joint(&p, &q, old, 1e-9).unwrap();
            assert!(
                p.mid().dist(before.mid()) < 1e-12 && q.mid().dist(after.mid()) < 1e-12,
                "{along}"
            );
        }
    }

    /// A cubic cut in two is one curve on both sides of the cut. Two that meet at an angle are not,
    /// nor are a line and what follows it.
    #[test]
    fn only_pieces_of_one_curve_move_their_joint() {
        let p = Vec2::new;
        let whole = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(2.0, 3.0),
            p2: p(5.0, 3.0),
            p3: p(7.0, -1.0),
        };
        let (before, after) = whole.split_at(0.4);
        for t in [0.395, 0.41] {
            let to = whole.point_at(t);
            let (a, b) = moved_joint(&before, &after, to, 1e-9).unwrap();
            assert!(a.end().dist(to) < 1e-12 && b.start().dist(to) < 1e-12);
            assert!(a.mid().dist(whole.point_at(0.5 * t)) < 1e-12);
        }
        let turned = Seg2::Cubic {
            p0: before.end(),
            p1: p(3.0, 9.0),
            p2: p(4.0, 9.0),
            p3: p(7.0, 9.0),
        };
        assert!(moved_joint(&before, &turned, turned.point_at(0.01), 1e-9).is_none());
        let line = Seg2::Line {
            a: p(-1.0, 0.0),
            b: before.start(),
        };
        assert!(moved_joint(&line, &before, before.point_at(0.01), 1e-9).is_none());
    }
}
