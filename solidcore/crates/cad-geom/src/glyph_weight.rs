//! A letter drawn thicker than its font draws it (#27221): bold text in a font that has no bold
//! face. The outline's own control points move square to it, so every piece stays the kind of curve
//! it was and the letter keeps its shape.

use cad_values::{Loop2, Seg2, Vec2};

use crate::prelude::*;

/// The farthest a corner moves, in times the thickness: a sharp tip would run far out.
const TIP: f64 = 2.0;

/// The filled `loops` of one letter (nonzero, its holes the other way round from its outside) with
/// every side moved `by` out, holes made smaller, then squeezed so that what stood on 0 and reached
/// `height` still does (0: not squeezed). A loop with an arc in it, which no letter has, stays as it is.
#[must_use]
pub fn thickened(loops: &[Loop2], by: f64, height: f64) -> Vec<Loop2> {
    let outside = loops
        .iter()
        .map(super::profile::Loop2Geom::signed_area)
        .sum::<f64>();
    let out = if outside < 0.0 { -by } else { by };
    let grown = height + 2.0 * by;
    let squeeze = |p: Vec2| {
        if height > 0.0 && grown > 0.0 {
            Vec2::new(p.x, (p.y + by) * (height / grown))
        } else {
            p
        }
    };
    loops.iter().map(|l| moved(l, out, squeeze)).collect()
}

/// Point `i` of the closed run `points`, counted round and round.
fn round(points: &[Vec2], i: usize) -> Vec2 {
    let at = i.checked_rem(points.len()).and_then(|i| points.get(i));
    at.copied().unwrap_or(Vec2::ZERO)
}

/// `l` with each control point moved `out` to the right of the way round, then put through `then`.
fn moved(l: &Loop2, out: f64, then: impl Fn(Vec2) -> Vec2) -> Loop2 {
    let mut points: Vec<Vec2> = Vec::new();
    for s in &l.segs {
        match s {
            Seg2::Line { a, .. } => points.push(*a),
            Seg2::Cubic { p0, p1, p2, .. } => points.extend([*p0, *p1, *p2]),
            Seg2::Conic { a, apex, .. } => points.extend([*a, *apex]),
            Seg2::Bezier { n, p } => points.extend(p.iter().take(usize::from(*n))),
            Seg2::Arc { .. } => return l.clone(),
        }
    }
    let to: Vec<Vec2> = points
        .iter()
        .enumerate()
        .map(|(i, p)| then(*p + shift(&points, i, out)))
        .collect();
    // A piece ends where the next one starts, and the last where the first does.
    let at = |i: usize| round(&to, i);
    let mut next = 0;
    let mut take = |used: usize| {
        next += used;
        next - used
    };
    let segs = l.segs.iter().map(|s| match s {
        Seg2::Line { .. } => {
            let i = take(1);
            Seg2::Line {
                a: at(i),
                b: at(i + 1),
            }
        }
        Seg2::Cubic { .. } => {
            let i = take(3);
            Seg2::Cubic {
                p0: at(i),
                p1: at(i + 1),
                p2: at(i + 2),
                p3: at(i + 3),
            }
        }
        Seg2::Conic { w, .. } => {
            let i = take(2);
            Seg2::Conic {
                a: at(i),
                apex: at(i + 1),
                b: at(i + 2),
                w: *w,
            }
        }
        Seg2::Bezier { n, p } => {
            let i = take(usize::from(*n));
            let mut p = *p;
            for (k, q) in p.iter_mut().take(usize::from(*n) + 1).enumerate() {
                *q = at(i + k);
            }
            Seg2::Bezier { n: *n, p }
        }
        Seg2::Arc { .. } => *s,
    });
    Loop2 {
        segs: segs.collect(),
    }
}

/// How far point `i` of the closed run `points` moves so that both sides that meet there move `out`
/// to their right. On the inside of a corner, no farther than the shorter of the two sides allows.
fn shift(points: &[Vec2], i: usize, out: f64) -> Vec2 {
    let count = points.len();
    let here = round(points, i);
    let apart = |j: &usize| round(points, *j).dist(here) > 0.0;
    let (Some(before), Some(after)) = (
        (1..count).map(|k| i + count - k).find(apart),
        (1..count).map(|k| i + k).find(apart),
    ) else {
        return Vec2::ZERO;
    };
    let (back, on) = (here - round(points, before), round(points, after) - here);
    let (back_len, on_len) = (back.len(), on.len());
    let (u, v) = (back * (1.0 / back_len), on * (1.0 / on_len));
    let (along, across) = (1.0 + u.dot(v), u.x * v.y - u.y * v.x);
    // The outline turns straight back here: the tip of a spike stays.
    if along <= 1e-9 {
        return Vec2::ZERO;
    }
    let mut out = out;
    if across * out < 0.0 {
        let room = back_len.min(on_len) * along / across.abs();
        out = out.clamp(-room, room);
    }
    let square = Vec2::new(u.y + v.y, -(u.x + v.x)) * (1.0 / along);
    let far = square.len();
    square * (out * (TIP / far.max(TIP)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loop_of(points: &[[f64; 2]]) -> Loop2 {
        let p = |i: usize| Vec2::new(points[i % points.len()][0], points[i % points.len()][1]);
        let segs = (0..points.len()).map(|i| Seg2::Line {
            a: p(i),
            b: p(i + 1),
        });
        Loop2 {
            segs: segs.collect(),
        }
    }

    fn corners(l: &Loop2) -> Vec<[f64; 2]> {
        l.segs
            .iter()
            .map(|s| match s {
                Seg2::Line { a, .. } => [a.x, a.y],
                other => panic!("a line stays a line: {other:?}"),
            })
            .collect()
    }

    fn near(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(a, b)| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9)
    }

    /// A box with a hole, drawn either way round: its outside grows, its hole shrinks.
    #[test]
    fn a_letters_outside_grows_and_its_hole_shrinks_whichever_way_round_it_is() {
        let outside = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = [[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]];
        let (big, small) = (
            [[-1.0, -1.0], [11.0, -1.0], [11.0, 11.0], [-1.0, 11.0]],
            [[4.0, 4.0], [4.0, 6.0], [6.0, 6.0], [6.0, 4.0]],
        );
        let back = |p: &[[f64; 2]]| p.iter().rev().copied().collect::<Vec<_>>();
        let got = thickened(&[loop_of(&outside), loop_of(&hole)], 1.0, 0.0);
        assert!(
            near(&corners(&got[0]), &big) && near(&corners(&got[1]), &small),
            "{got:?}"
        );
        let got = thickened(&[loop_of(&back(&outside)), loop_of(&back(&hole))], 1.0, 0.0);
        assert!(
            near(&corners(&got[0]), &back(&big)) && near(&corners(&got[1]), &back(&small)),
            "{got:?}"
        );
    }

    /// A capital stands on the baseline and is as high as it was, its upright thicker by twice `by`.
    #[test]
    fn a_thicker_letter_keeps_its_height() {
        let stem = loop_of(&[[2.0, 0.0], [4.0, 0.0], [4.0, 20.0], [2.0, 20.0]]);
        let got = thickened(&[stem], 0.5, 20.0);
        assert!(
            near(
                &corners(&got[0]),
                &[[1.5, 0.0], [4.5, 0.0], [4.5, 20.0], [1.5, 20.0]]
            ),
            "{got:?}"
        );
    }

    /// Fuzz: any closed run of pieces stays closed, of the same kinds, finite, and no point moves
    /// farther than [`TIP`] times the thickness.
    #[test]
    fn any_outline_stays_closed_and_near_itself() {
        let mut rng = crate::test_rng::Rng::new(0x2722_1001);
        for case in 0..4000 {
            let count = 1 + (rng.range(0.0, 7.0) as usize);
            // Some points fall on one another, as a font's closing pieces do.
            let mut points: Vec<Vec2> = (0..=3 * count).map(|_| rng.point(1e3)).collect();
            for i in 1..points.len() {
                if rng.range(0.0, 1.0) < 0.2 {
                    points[i] = points[i - 1];
                }
            }
            let at = |i: usize| points[i % (3 * count)];
            let segs = (0..count).map(|k| {
                if k % 2 == 0 {
                    Seg2::Cubic {
                        p0: at(3 * k),
                        p1: at(3 * k + 1),
                        p2: at(3 * k + 2),
                        p3: at(3 * k + 3),
                    }
                } else {
                    Seg2::Line {
                        a: at(3 * k),
                        b: at(3 * k + 3),
                    }
                }
            });
            let was = Loop2 {
                segs: segs.collect(),
            };
            let by = rng.range(0.0, 50.0);
            let got = &thickened(std::slice::from_ref(&was), by, 0.0)[0];
            assert_eq!(got.segs.len(), was.segs.len(), "case {case}");
            for (i, (s, w)) in got.segs.iter().zip(&was.segs).enumerate() {
                let next = &got.segs[(i + 1) % got.segs.len()];
                assert!(
                    s.end().dist(next.start()) < 1e-9,
                    "case {case}: piece {i} joins the next"
                );
                for (p, q) in [(s.start(), w.start()), (s.end(), w.end())] {
                    assert!(
                        p.x.is_finite() && p.y.is_finite() && p.dist(q) <= TIP * by + 1e-6,
                        "case {case}: {q:?} moved to {p:?} by {by}"
                    );
                }
            }
        }
    }
}
