//! Where a profile segment passes given points, and its polyline through them there.
//!
//! A free-form segment that crosses itself, or comes back to its own end, passes one point more
//! than once. The nearest parameter ([`Seg2Geom::closest_param`]) names one of those passes, so
//! what has to meet the segment at every one of them (the regions a weighted sketch curve closes
//! with itself) asks here. It takes every kind of segment.

use cad_values::{Seg2, Vec2};

use crate::Aabb2;
use crate::polyline::point_segment_distance;
use crate::prelude::*;
use crate::rational_piece::Along;
use crate::sketch::seg_polyline_params;

/// One pass of a segment by a point.
struct Pass {
    /// The point.
    by: Vec2,
    /// The segment's parameter nearest the point there.
    at: f64,
    /// The parameters of the chords of the segment's polyline it lies along.
    between: (f64, f64),
}

/// The polyline of `seg` with chords within `chord_tol` of it, through each point of `ends` (sorted
/// by x) that lies on it within `tol`, at every pass by it but the segment's own end; and the
/// segment's parameters at the polyline's points, one each and rising. Between two samples the
/// chords stray from the curve by far more than `tol`, so what ends on the curve there would
/// not meet them: each such end is a sample instead.
pub fn polyline_through(
    seg: &Seg2,
    ends: &[Vec2],
    chord_tol: f64,
    tol: f64,
) -> (Vec<Vec2>, Vec<f64>) {
    let poly = seg.polyline(chord_tol);
    let params = seg_polyline_params(seg, chord_tol);
    let bounds = poly
        .iter()
        .fold(Aabb2::EMPTY, |mut b, p| {
            b.add(*p);
            b
        })
        .inflated(chord_tol + tol);
    if !(bounds.min.is_finite() && bounds.max.is_finite()) {
        return (poly, params);
    }
    let from = ends.partition_point(|p| p.x < bounds.min.x);
    let mut on: Vec<Pass> = Vec::new();
    for &e in ends.get(from..).unwrap_or(&[]) {
        if e.x > bounds.max.x {
            break;
        }
        if e.y < bounds.min.y || e.y > bounds.max.y {
            continue;
        }
        on.extend(passes(seg, &poly, &params, e, chord_tol + tol, tol));
    }
    if on.is_empty() {
        return (poly, params);
    }
    on.sort_by(|a, b| a.at.total_cmp(&b.at));
    on.dedup_by(|later, first| one_pass(seg, first, later, tol));
    // Split the segment at each pass in turn and sample the pieces; the end itself joins them,
    // so the curve ending there meets the polyline at exactly its end point.
    let mut out: Vec<(Vec2, f64)> = Vec::new();
    let (mut rest, mut along) = (*seg, Along::WHOLE);
    for pass in on {
        let (lo, hi) = (along.of(pass.between.0), along.of(pass.between.1));
        let u = rest.closest_param_between(seg.point_at(pass.at), lo, hi);
        if !INSIDE.contains(&u) {
            continue;
        }
        let ((left, before), (right, after)) = split_along(&rest, along, u);
        sample(&left, before, chord_tol, &mut out);
        out.pop();
        out.push((pass.by, pass.at));
        (rest, along) = (right, after);
    }
    sample(&rest, along, chord_tol, &mut out);
    out.into_iter().unzip()
}

/// Whether the points of `seg` at the parameters `at` all lie within `tol` of `p`: samples of a
/// stretch so short that it is one place, not a round the segment makes back to `p`.
pub fn stays_by(seg: &Seg2, at: &[f64], p: Vec2, tol: f64) -> bool {
    at.iter().all(|t| seg.point_at(*t).dist(p) <= tol)
}

/// The parameter of `seg` where it passes `p` within `tol`, between `from` and `to`, else that
/// stretch and as much again on either side: which of its passes by `p` is meant. `None` where it
/// passes `p` in neither.
pub fn pass_beside(seg: &Seg2, p: Vec2, (from, to): (f64, f64), tol: f64) -> Option<f64> {
    let beside = ((2.0 * from - to).max(0.0), (2.0 * to - from).min(1.0));
    [(from, to), beside]
        .into_iter()
        .map(|(lo, hi)| seg.closest_param_between(p, lo, hi))
        .find(|t| seg.point_at(*t).dist(p) <= tol)
}

/// Whether two passes, `later` further along `seg` than `first`, are one, by two ends within `tol` of
/// each other. Each end lies within `tol` of the curve, so on one stretch the curve between them is
/// some 3 `tol` long, and no point of it further than 4 `tol` from the first. Between two passes it
/// runs away and comes back, though its middle may lie near too (a third branch by the same
/// place), so all of it is read, in chords within `tol` of it.
fn one_pass(seg: &Seg2, first: &Pass, later: &Pass, tol: f64) -> bool {
    first.by.dist(later.by) <= tol
        && (later.at <= first.at
            || seg
                .part(first.at, later.at)
                .polyline(tol)
                .iter()
                .all(|p| p.dist(first.by) <= 4.0 * tol))
}

/// The parameters inside a segment, away from its ends by more than a rounding. Of a rational piece
/// this leaves out the more of its curve the further apart its weights are: with inner weights `r`
/// times an end one, some `n r 10⁻⁹` of the first leg of its control polygon at that end (0.03 mm of
/// a cubic's leg of 10 mm at `r = 10⁶`). A point there is no pass. It is the least that
/// [`Seg2Geom::split_at`] splits off, so a finer test here alone would give a part it cannot.
const INSIDE: std::ops::Range<f64> = 1e-9..1.0 - 1e-9;

/// Adds the polyline of `piece`, which runs `along` the whole segment, to `out`: all but its
/// start where `out` ends there already.
fn sample(piece: &Seg2, along: Along, chord_tol: f64, out: &mut Vec<(Vec2, f64)>) {
    let known = usize::from(!out.is_empty());
    let params = seg_polyline_params(piece, chord_tol);
    let points = piece.polyline(chord_tol).into_iter().zip(params);
    out.extend(points.skip(known).map(|(p, u)| (p, along.at(u))));
}

/// The two parts of `piece` split at its `u`, each with how it runs along the whole that `piece`
/// runs `along`. A conic's parts are scaled so their end weights stay 1: with the weight
/// `k = (1 − u)² + 2 w u (1 − u) + u²` at the split, weight `i` of the first by `k^(−i/2)` and of the
/// second by `k^(i/2)`, beside a common factor.
fn split_along(piece: &Seg2, along: Along, u: f64) -> ((Seg2, Along), (Seg2, Along)) {
    let (left, right) = piece.split_at(u);
    let (mut before, mut after) = along.split(u);
    if let Seg2::Conic { w, .. } = *piece {
        let v = 1.0 - u;
        let r = (v * v + 2.0 * w * u * v + u * u).sqrt();
        (before, after) = (before.scaled(1.0 / r), after.scaled(r));
    }
    ((left, before), (right, after))
}

/// A pass, its distance from the point and its first and last chord.
struct Found {
    pass: Pass,
    off: f64,
    chords: (usize, usize),
}

/// The passes of `seg` by `e` within `tol`, in order along it. `poly` and `params` are its polyline,
/// which lies within `reach - tol` of it. Chords one after another that `e` lies by are one pass, and
/// one that takes in the segment's own end is none where that end lies within `tol`.
fn passes(seg: &Seg2, poly: &[Vec2], params: &[f64], e: Vec2, reach: f64, tol: f64) -> Vec<Pass> {
    let nearest = seg.closest_param(e);
    if seg.point_at(nearest).dist(e) > tol {
        return Vec::new();
    }
    let mut found: Vec<Found> = Vec::new();
    for (j, (chord, stretch)) in poly.windows(2).zip(params.windows(2)).enumerate() {
        let (&[a, b], &[from, to]) = (chord, stretch) else {
            continue;
        };
        // The nearest one counts wherever its chord lies: a polyline that stopped at its most
        // chords may stray further than `reach`.
        if !(from..=to).contains(&nearest) && point_segment_distance(e, a, b) > reach {
            continue;
        }
        let at = seg.closest_param_between(e, from, to);
        let off = seg.point_at(at).dist(e);
        if off > tol {
            continue;
        }
        match found.last_mut() {
            Some(last) if last.chords.1 + 1 == j => {
                last.chords.1 = j;
                last.pass.between.1 = to;
                if off < last.off {
                    (last.pass.at, last.off) = (at, off);
                }
            }
            _ => found.push(Found {
                pass: Pass {
                    by: e,
                    at,
                    between: (from, to),
                },
                off,
                chords: (j, j),
            }),
        }
    }
    let last_chord = poly.len().saturating_sub(2);
    let (start, end) = (seg.start(), seg.end());
    found
        .into_iter()
        .filter(|f| {
            let q = seg.point_at(f.pass.at);
            let own = (f.chords.0 == 0 && q.dist(start) <= tol)
                || (f.chords.1 == last_chord && q.dist(end) <= tol);
            !own && INSIDE.contains(&f.pass.at)
        })
        .map(|f| f.pass)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::MAX_BEZIER_CTRL;

    use crate::profile::bezier;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// The cubic whose coordinates are `x = 30 t` and `y = 100 t (1 − t)(1 − 2t)`, weighted 1, `w`,
    /// `w²`, `w³` where `w` is not 1: the same curve, its point at `u` the plain one's at
    /// `w u / ((1 − u) + w u)`.
    fn wave(w: f64) -> Seg2 {
        // Bernstein coefficients of 100 (t − 3t² + 2t³): 0, 100/3, −100/3, 0.
        let ctrl = [
            v(0.0, 0.0),
            v(10.0, 100.0 / 3.0),
            v(20.0, -100.0 / 3.0),
            v(30.0, 0.0),
        ];
        weighted(&ctrl, w)
    }

    fn weighted(ctrl: &[Vec2], w: f64) -> Seg2 {
        if w == 1.0 {
            return bezier(ctrl).unwrap();
        }
        let (mut p, mut weights) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        for (i, q) in ctrl.iter().enumerate() {
            (p[i], weights[i]) = (*q, crate::det::powi(w, i as i32));
        }
        let n = (ctrl.len() - 1) as u8;
        Seg2::Rational { n, p, w: weights }
    }

    /// The closed quintic `(1, 0.2) b + (−0.6, 2.2) t b` with `b = 1500 t (1 − t)(t − ¼)(t − 0.7)`: at
    /// `t = 0, ¼, 0.7` and 1 it is at the origin, and nowhere else.
    fn through_its_end(w: f64) -> Seg2 {
        // Power coefficients of b, then of each coordinate, then the Bernstein ones
        // `c_i = Σ_j C(i, j) / C(5, j) a_j`.
        let b = [0.0, 262.5, -1687.5, 2925.0, -1500.0, 0.0];
        let at =
            |k: usize, one: f64, more: f64| one * b[k] + if k > 0 { more * b[k - 1] } else { 0.0 };
        let choose =
            |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
        let bernstein = |one: f64, more: f64, i: usize| -> f64 {
            (0..=i)
                .map(|j| choose(i, j) / choose(5, j) * at(j, one, more))
                .sum()
        };
        let ctrl: Vec<Vec2> = (0..=5)
            .map(|i| v(bernstein(1.0, -0.6, i), bernstein(0.2, 2.2, i)))
            .collect();
        assert!(ctrl[5].len() < 1e-9, "closed: {ctrl:?}");
        let mut ctrl = ctrl;
        ctrl[5] = Vec2::ZERO;
        weighted(&ctrl, w)
    }

    /// The parameter `u` of the curve weighted by `w` where the plain one has `t`:
    /// `t = w u / ((1 − u) + w u)` the other way.
    fn carried(t: f64, w: f64) -> f64 {
        t / (t + w * (1.0 - t))
    }

    /// Each parameter is that of its polyline point, for every kind, also where the weights crowd
    /// a rational piece so far that it is halved: `C(t_i)` is point `i`, and they rise from 0 to 1.
    #[test]
    fn the_parameters_of_a_polyline_are_its_points() {
        let arc = Seg2::Arc {
            center: v(1.0, 2.0),
            radius: 30.0,
            start: 0.3,
            sweep: -2.0,
        };
        let conic = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(20.0, 30.0),
            b: v(50.0, 0.0),
            w: 3.0,
        };
        let line = Seg2::Line {
            a: v(0.0, 0.0),
            b: v(3.0, 4.0),
        };
        let kinds = [
            arc,
            conic,
            line,
            wave(1.0),
            wave(3.0),
            wave(200.0),
            through_its_end(0.01),
        ];
        for (k, seg) in kinds.iter().enumerate() {
            let (points, at) = (seg.polyline(1e-3), seg_polyline_params(seg, 1e-3));
            assert_eq!(points.len(), at.len(), "{k}");
            assert_eq!((at.first(), at.last()), (Some(&0.0), Some(&1.0)), "{k}");
            assert!(at.windows(2).all(|w| w[0] < w[1]), "{k}");
            for (p, t) in points.iter().zip(&at) {
                assert!(seg.point_at(*t).dist(*p) < 1e-8, "{k} at {t}: {p:?}");
            }
        }
    }

    /// A part's parameters: halves of halves of a piece scaled on the way land where the arithmetic
    /// puts them, and [`Along::of`] is [`Along::at`] the other way.
    #[test]
    fn a_part_runs_along_the_whole() {
        // Scaled by 3, u = ½ is t = 3/4; the second half of that runs from 3/4 to 1, and its
        // own middle is the scaled piece's ¾: t = 3 · ¾ / (¼ + 3 · ¾) = 0.9.
        let whole = Along::WHOLE.scaled(3.0);
        assert!((whole.at(0.5) - 0.75).abs() < 1e-15);
        let (first, second) = whole.split(0.5);
        assert!((second.at(0.0) - 0.75).abs() < 1e-15 && (second.at(0.5) - 0.9).abs() < 1e-15);
        // the first half's middle is the scaled piece's ¼: ¾ / (¾ + ¾)
        assert!((first.at(0.5) - 0.5).abs() < 1e-15);
        for part in [whole, first, second, second.scaled(7.0)] {
            for u in [0.0, 0.1, 0.5, 0.99, 1.0] {
                assert!((part.of(part.at(u)) - u).abs() < 1e-13, "{part:?} {u}");
            }
        }
    }

    /// A point the curve passes three times is told apart by the stretch asked about: the origin on
    /// a curve through it at ¼ and 0.7 beside its two ends. Asked about the whole curve, the
    /// answer is the nearest parameter's to the bit.
    #[test]
    fn the_closest_point_in_a_stretch_is_the_pass_there() {
        for w in [1.0, 2.0, 0.3] {
            let s = through_its_end(w);
            for t in [0.0, 0.25, 0.7, 1.0] {
                let u = carried(t, w);
                let got =
                    s.closest_param_between(Vec2::ZERO, (u - 0.01).max(0.0), (u + 0.013).min(1.0));
                assert!((got - u).abs() < 1e-9, "{w} {t}: {got} against {u}");
            }
            for p in [v(3.0, 4.0), v(-2.0, 1.0), Vec2::ZERO] {
                assert_eq!(s.closest_param_between(p, 0.0, 1.0), s.closest_param(p));
            }
        }
    }

    /// The curve through the origin at ¼ and 0.7: asked beside either, the pass found is that one,
    /// also from the stretch next to it, and none from a stretch further on. Samples a hair round
    /// one pass stay by the origin; those from one pass to the other don't.
    #[test]
    fn a_pass_is_found_beside_its_stretch() {
        for w in [1.0, 2.0, 0.3] {
            let s = through_its_end(w);
            for t in [0.25, 0.7] {
                let u = carried(t, w);
                for stretch in [(u - 0.01, u + 0.01), (u + 0.001, u + 0.011)] {
                    let got = pass_beside(&s, Vec2::ZERO, stretch, 1e-6);
                    assert!(
                        got.is_some_and(|got| (got - u).abs() < 1e-8),
                        "{w} {t}: {got:?}"
                    );
                }
                assert_eq!(
                    pass_beside(&s, Vec2::ZERO, (u + 0.02, u + 0.03), 1e-6),
                    None
                );
            }
            let [a, b] = [0.25, 0.7].map(|t| carried(t, w));
            assert!(stays_by(&s, &[a - 1e-9, a, a + 1e-9], Vec2::ZERO, 1e-5));
            assert!(!stays_by(&s, &[a, 0.5 * (a + b), b], Vec2::ZERO, 1e-5));
        }
    }

    /// The polyline of a closed curve that passes its own end at ¼ and 0.7 goes through it there, not
    /// within a chord of it, plain and weighted; its two own ends are no passes. Every point keeps
    /// its parameter.
    #[test]
    fn a_polyline_goes_through_the_curves_own_end_at_each_pass() {
        for w in [1.0, 2.0, 0.3] {
            let s = through_its_end(w);
            let (points, at) = polyline_through(&s, &[Vec2::ZERO], 1e-3, 1e-5);
            assert_eq!(points.len(), at.len());
            assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
            for (p, t) in points.iter().zip(&at) {
                assert!(s.point_at(*t).dist(*p) < 1e-8, "{w} at {t}: {p:?}");
            }
            let through: Vec<f64> = points
                .iter()
                .zip(&at)
                .filter(|(p, _)| p.len() < 1e-9)
                .map(|(_, t)| *t)
                .collect();
            let want = [0.0, 0.25, 0.7, 1.0].map(|t| carried(t, w));
            assert_eq!(through.len(), want.len(), "{w}: {through:?}");
            assert!(
                through.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
                "{w}: {through:?} {want:?}"
            );
        }
    }

    /// The quartic of controls (−93.75, 468.7498875), (39.0625, −312.49998125), (0, 338.5417104…),
    /// mirrored, with weights 1, 2, 2, 2, 1: it passes the origin at t = ¼ and ¾, and halfway
    /// between them it is only 2·10⁻⁵ from it, though it goes 5 away in between (at ⅜ it is at
    /// (3.206, −4.007)). Both passes are samples, also with a second end a hair from the first.
    #[test]
    fn passes_are_two_where_the_curve_comes_near_halfway_between_them() {
        let ctrl = [
            v(-93.75, 468.7498875),
            v(39.0625, -312.49998125),
            v(0.0, 338.54171041666666),
            v(-39.0625, -312.49998125),
            v(93.75, 468.7498875),
        ];
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[..5].copy_from_slice(&ctrl);
        w[..5].copy_from_slice(&[1.0, 2.0, 2.0, 2.0, 1.0]);
        let s = Seg2::Rational { n: 4, p, w };
        let middle = s.point_at(0.5).len();
        assert!((1.9e-5..2.1e-5).contains(&middle), "{middle}");
        assert!(s.point_at(0.375).dist(v(3.206, -4.0075)) < 1e-3);
        for ends in [vec![Vec2::ZERO], vec![Vec2::ZERO, v(4e-6, 0.0)]] {
            let (points, at) = polyline_through(&s, &ends, 1e-3, 1e-5);
            assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
            let through: Vec<f64> = points
                .iter()
                .zip(&at)
                .filter(|(p, _)| p.len() < 1e-5)
                .map(|(_, t)| *t)
                .collect();
            assert!(
                matches!(through[..], [a, b] if (a - 0.25).abs() < 1e-6 && (b - 0.75).abs() < 1e-6),
                "{ends:?}: {through:?}"
            );
        }
    }

    /// Two ends a hair apart on one stretch are one sample; one point the curve passes twice is two;
    /// and an end that lies off the curve, or on its own end, adds nothing. A conic's samples keep
    /// their parameters though its parts are scaled.
    #[test]
    fn ends_on_a_curve_are_samples_once_a_pass() {
        let s = wave(1.0);
        let plain = s.polyline(1e-3).len();
        // t = 0.3: x = 9, y = 100 · 0.3 · 0.7 · 0.4 = 8.4
        let on = v(9.0, 8.4);
        let count = |ends: &[Vec2]| {
            let (points, _) = polyline_through(&s, ends, 1e-3, 1e-5);
            points.iter().filter(|p| p.dist(on) < 1e-5).count()
        };
        assert_eq!(count(&[on]), 1);
        assert_eq!(count(&[on, on + v(4e-6, 0.0)]), 1);
        let off = [v(0.0, 0.0), v(9.0, 8.5), v(30.0, 0.0)];
        assert_eq!(polyline_through(&s, &off, 1e-3, 1e-5).0.len(), plain);

        let conic = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(20.0, 30.0),
            b: v(50.0, 0.0),
            w: 3.0,
        };
        let ends = [
            conic.point_at(0.2),
            conic.point_at(0.6),
            conic.point_at(0.9),
        ];
        let (points, at) = polyline_through(&conic, &ends, 1e-3, 1e-5);
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
        for (p, t) in points.iter().zip(&at) {
            assert!(conic.point_at(*t).dist(*p) < 1e-8, "at {t}: {p:?}");
        }
        for (e, t) in ends.iter().zip([0.2, 0.6, 0.9]) {
            assert!(
                points
                    .iter()
                    .zip(&at)
                    .any(|(p, u)| p == e && (u - t).abs() < 1e-9),
                "{t}"
            );
        }
    }
}
