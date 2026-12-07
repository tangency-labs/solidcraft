//! Chains of exact spline curves in space: the pieces of one curve, cut where faces meet or kept
//! as a chain of Bézier pieces, joined back into that curve ([`joined_space_curves`]). A chain of
//! Bézier pieces whose joints only keep the direction (each piece over a span of 1, as a sketch
//! spline through points is kept) is given the spans along which it keeps its speed too, and then
//! loses the knots it does not need ([`crate::curve_knots::remove_knot`], certified): a natural
//! cubic spline through n points is n + 2 control points again, not 3n - 2.

use solidcore_record::brep::Curve;
use solidcore_record::Vec3;

/// An exact spline curve in space, the part `range` of its parameter between its two end points:
/// as a silhouette that is a spline is given ([`crate::hlr::Silhouette::exact`]).
pub type SpaceCurve = (Curve, [f64; 2], [Vec3; 2]);

/// `curves` chained where one ends within `tol` of where another starts or ends and runs on the
/// same way (its end tangent within a millionth of a radian), each chain as
/// one spline: its pieces cut to their ranges, turned to run on, joined end to start (a knot
/// held as many times as the degree at each joint) and then run on smoothly where the curve does
/// ([`run_on`]): the spans of one profile, on faces of their own, are that profile again, and a
/// chain of Bézier pieces is the spline it was cut from. Rational pieces, and pieces whose degrees
/// differ, are left as they are.
pub fn joined_space_curves(curves: Vec<SpaceCurve>, tol: f64) -> Vec<SpaceCurve> {
    use crate::curve_knots;
    let dist = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    // A polynomial spline cut to `range`: its knots, points and degree.
    let cut = |c: &Curve, range: [f64; 2]| -> Option<(Vec<f64>, Vec<[f64; 3]>, usize)> {
        let Curve::Spline { knots, points } = c else {
            return None;
        };
        let degree = knots.len().checked_sub(points.len() + 1)?;
        let (lo, hi) = (*knots.get(degree)?, *knots.get(points.len())?);
        let mut c = c.clone();
        let span = hi - lo;
        if range[0] > lo + 1e-12 * span {
            c = curve_knots::split_at(&c, range[0]).ok()?.1;
        }
        if range[1] < hi - 1e-12 * span {
            c = curve_knots::split_at(&c, range[1]).ok()?.0;
        }
        match c {
            Curve::Spline { knots, points } => Some((knots, points, degree)),
            _ => None,
        }
    };
    // The unit direction from `a` to `b`, and whether a chain leaving one way runs on into a piece
    // leaving its end the way `w` (within a millionth of a radian): smoothly, not round a corner.
    let way = |a: [f64; 3], b: [f64; 3]| {
        let v = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0. {
            [v[0] / l, v[1] / l, v[2] / l]
        } else {
            [f64::NAN; 3]
        }
    };
    let on = |v: [f64; 3], w: [f64; 3]| v[0] * w[0] + v[1] * w[1] + v[2] * w[2] >= 1. - 5e-13;
    let reversed = |(knots, points, d): (Vec<f64>, Vec<[f64; 3]>, usize)| {
        let (a, b) = (knots[0], knots[knots.len() - 1]);
        (
            knots.iter().rev().map(|k| a + b - k).collect::<Vec<_>>(),
            points.into_iter().rev().collect::<Vec<_>>(),
            d,
        )
    };
    let mut out = Vec::new();
    let mut open: Vec<(Vec<f64>, Vec<[f64; 3]>, usize)> = Vec::new();
    for (c, range, ends) in curves {
        match cut(&c, range) {
            Some(piece)
                if piece.1.len() >= 2
                    && piece.1[0] != piece.1[1]
                    && piece.1[piece.1.len() - 1] != piece.1[piece.1.len() - 2] =>
            {
                open.push(piece)
            }
            _ => out.push((c, range, ends)),
        }
    }
    // Chains as lists of pieces, each running on from the one before.
    let mut chains: Vec<Vec<(Vec<f64>, Vec<[f64; 3]>, usize)>> = Vec::new();
    while let Some(first) = open.pop() {
        let mut chain = vec![first];
        loop {
            let (head, tail) = (&chain[0].1, &chain[chain.len() - 1].1);
            let (start, end) = (head[0], tail[tail.len() - 1]);
            // The way the chain leaves its start (backwards) and its end, and a piece its ends.
            let (out_start, out_end) = (
                way(head[1], head[0]),
                way(tail[tail.len() - 2], tail[tail.len() - 1]),
            );
            let d = chain[0].2;
            // Where a piece goes on: after the chain's end (true) or before its start, and turned.
            let fits = |p: &[[f64; 3]]| -> Option<(bool, bool)> {
                let n = p.len();
                let (a, b) = (p[0], p[n - 1]);
                let (leave_a, leave_b) = (way(p[0], p[1]), way(p[n - 1], p[n - 2]));
                if dist(a, end) <= tol && on(out_end, leave_a) {
                    Some((true, false))
                } else if dist(b, end) <= tol && on(out_end, leave_b) {
                    Some((true, true))
                } else if dist(b, start) <= tol && on(out_start, leave_b) {
                    Some((false, false))
                } else if dist(a, start) <= tol && on(out_start, leave_a) {
                    Some((false, true))
                } else {
                    None
                }
            };
            let next = open.iter().enumerate().find_map(|(i, p)| {
                if p.2 == d {
                    fits(&p.1).map(|f| (i, f))
                } else {
                    None
                }
            });
            let Some((i, (after, turn))) = next else {
                break;
            };
            let p = open.swap_remove(i);
            let p = if turn { reversed(p) } else { p };
            if after {
                chain.push(p);
            } else {
                chain.insert(0, p);
            }
        }
        chains.push(chain);
    }
    for chain in chains {
        let mut pieces = chain.into_iter();
        let Some((mut knots, mut points, d)) = pieces.next() else {
            continue;
        };
        for (k2, p2, _) in pieces {
            let end = knots[knots.len() - 1];
            let shift = end - k2[0];
            knots.pop();
            knots.extend(k2.iter().skip(d + 1).map(|k| k + shift));
            if let (Some(last), Some(first)) = (points.last_mut(), p2.first()) {
                *last = std::array::from_fn(|i| 0.5 * (last[i] + first[i]));
            }
            points.extend(p2.into_iter().skip(1));
        }
        let curve = run_on(knots, points, d, tol);
        let Curve::Spline { knots, points } = &curve else {
            continue;
        };
        let range = [knots[d], knots[points.len()]];
        let ends = [Vec3::from(points[0]), Vec3::from(points[points.len() - 1])];
        out.push((curve, range, ends));
    }
    out
}

/// The polynomial spline of `knots` and `points` of degree `d`, the same curve with the fewest
/// knots it keeps within `tol`. Where pieces meet at a knot held `d` times (a chain of Bézier
/// pieces, as a sketch spline through points is kept, each piece over a span of 1) the curve may
/// turn smoothly and yet change speed, so no knot there can go. Each piece's span is scaled so
/// that both sides of such a joint leave it at one speed where they leave it the same way (within
/// about a microradian): a change of parameter, not of the curve. Then each joint's knot is taken
/// out where [`crate::curve_knots::remove_knot`] certifies the move within its share of `tol`
/// (`tol` over the degree times the number of joints), so that all moves together stay within
/// `tol`. A natural cubic spline through n points kept as n - 1 Bézier pieces (3n - 2 points) is
/// its n + 2 points again; where the curve has a corner or a jump in curvature the knots stay.
fn run_on(knots: Vec<f64>, points: Vec<[f64; 3]>, d: usize, tol: f64) -> Curve {
    use crate::curve_knots;
    let n = points.len();
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    // The joints: the index of the first copy of each interior knot held d times.
    let mut joints = Vec::new();
    let mut i = d + 1;
    while i < n {
        let j = (i..n).find(|&j| knots[j] != knots[i]).unwrap_or(n);
        if j - i == d && d > 0 {
            joints.push(i);
        }
        i = j;
    }
    // The scale of each run between joints, so that a joint leaves both ways at one speed.
    let mut scale = vec![1.0];
    for &i in &joints {
        let k = i - 1; // the joint's point
        let c = scale[scale.len() - 1];
        let (back, ahead) = (sub(points[k], points[k - 1]), sub(points[k + 1], points[k]));
        let (lb, la) = (len(back), len(ahead));
        let (sb, sa) = (knots[k + d] - knots[k], knots[k + d + 1] - knots[k + 1]);
        let dot = (back[0] * ahead[0] + back[1] * ahead[1] + back[2] * ahead[2]) / (lb * la);
        let ratio = (la / sa) / (lb / sb);
        scale.push(if dot >= 1. - 5e-13 && ratio.is_finite() && ratio > 0. {
            c * ratio
        } else {
            c
        });
    }
    // Knots through the scales, run by run from the first knot.
    let mut new = Vec::with_capacity(knots.len());
    let (mut run, mut from, mut to) = (0usize, knots[0], knots[0]);
    for (idx, &t) in knots.iter().enumerate() {
        if joints.get(run).is_some_and(|&j| idx >= j) {
            to += scale[run] * (knots[joints[run]] - from);
            from = knots[joints[run]];
            run += 1;
        }
        new.push(to + scale[run] * (t - from));
    }
    let at: Vec<f64> = joints.iter().map(|&j| new[j]).collect();
    let mut curve = Curve::Spline { knots: new, points };
    // At most `d` copies go at each joint, each move certified within an equal share of `tol`, so
    // all of them together stay within `tol`: a knot the curve does not need goes (its move is
    // rounding), not one whose going would change the shape by more than its share.
    let share = tol / (d * at.len()).max(1) as f64;
    for t in at {
        while let Ok((next, _)) = curve_knots::remove_knot(&curve, t, share) {
            curve = next;
        }
    }
    curve
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Vec2;

    /// A point of the spline of degree `d` at `t` (de Boor).
    fn spline_at(knots: &[f64], points: &[[f64; 3]], d: usize, t: f64) -> [f64; 3] {
        let n = points.len();
        let s = (d..n)
            .rev()
            .find(|&s| knots[s] <= t)
            .unwrap_or(d)
            .min(n - 1);
        let mut q: Vec<[f64; 3]> = (0..=d).map(|j| points[s - d + j]).collect();
        for r in 1..=d {
            for j in (r..=d).rev() {
                let i = s - d + j;
                let a = (t - knots[i]) / (knots[i + d + 1 - r] - knots[i]);
                q[j] = std::array::from_fn(|k| q[j - 1][k] * (1. - a) + q[j][k] * a);
            }
        }
        q[d]
    }

    #[test]
    fn a_chain_of_bezier_pieces_is_the_spline_it_was_cut_from() {
        // A natural spline through 12 points kept as 11 Bézier pieces over spans of 1 each
        // (34 points), as a sketch spline is revolved: the same curve with 14 points.
        let fit: Vec<Vec2> = (0..12)
            .map(|i| {
                let x = i as f64 * (1. + 0.3 * (i % 3) as f64);
                Vec2::new(x, 5. * (0.4 * x).sin() + 0.1 * x * x)
            })
            .collect();
        let pieces = crate::fit_projection::fit_beziers(&fit, false).unwrap();
        let mut points = vec![[pieces[0][0].x, pieces[0][0].y, 0.]];
        let mut knots = vec![0.; 4];
        for (i, b) in pieces.iter().enumerate() {
            points.extend(b[1..].iter().map(|p| [p.x, p.y, 0.]));
            knots.extend([(i + 1) as f64; 3]);
        }
        knots.push(pieces.len() as f64);
        assert_eq!(points.len(), 34);
        let chain = (
            Curve::Spline {
                knots: knots.clone(),
                points: points.clone(),
            },
            [0., 11.],
            [Vec3::from(points[0]), Vec3::from(points[33])],
        );
        let out = joined_space_curves(vec![chain], 1e-9);
        assert_eq!(out.len(), 1);
        let (
            Curve::Spline {
                knots: k,
                points: p,
            },
            range,
            ends,
        ) = &out[0].clone()
        else {
            panic!("a spline")
        };
        assert_eq!(p.len(), 14, "knots {k:?}");
        assert_eq!(ends[0], Vec3::from(points[0]));
        let (e, q) = (ends[1], points[33]);
        assert!(
            ((e.x - q[0]).powi(2) + (e.y - q[1]).powi(2) + (e.z - q[2]).powi(2)).sqrt() <= 1e-12
        );
        // Every point of each piece is on the new curve: the scaled knots map piece i's
        // parameter s in [0, 1] onto [k_i, k_i+1] of the new curve, its interior knots.
        let mut at: Vec<f64> = k.clone();
        at.dedup();
        assert_eq!(at.len(), 12);
        assert_eq!([at[0], at[11]], *range);
        for i in 0..11 {
            for j in 0..=20 {
                let s = j as f64 / 20.;
                let a = spline_at(&knots, &points, 3, i as f64 + s);
                let b = spline_at(k, p, 3, at[i] + (at[i + 1] - at[i]) * s);
                let gap =
                    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                assert!(gap <= 1e-9, "piece {i} at {s}: {gap}");
            }
        }
        // A corner keeps its knots: the chain turned back on itself at its middle joint.
        let mut bent = points.clone();
        let mid = points[15][1];
        for q in bent.iter_mut().skip(16) {
            q[1] = 2. * mid - q[1];
        }
        let chain = (
            Curve::Spline {
                knots,
                points: bent,
            },
            [0., 11.],
            [Vec3::from(points[0]), Vec3::ZERO],
        );
        let (Curve::Spline { points: p, .. }, ..) = &joined_space_curves(vec![chain], 1e-9)[0]
        else {
            panic!("a spline")
        };
        assert_eq!(
            p.len(),
            8 + 9 - 1,
            "5 pieces before the corner (8 points) and 6 after it (9), the corner's point shared"
        );
    }
}
