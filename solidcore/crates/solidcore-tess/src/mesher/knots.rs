//! What the surface does under a triangle's side between the points the side is judged at. A
//! spline can stray anywhere between two of its knot lines and come back: a narrow bump in an
//! otherwise straight side lies between any few points of it (#36852). Within one knot span it is
//! a single polynomial piece, which the middle of a side shows; so a side that crosses knot lines
//! is looked at where it crosses each of them, and half way between.

use crate::vec::VecExt as _;
use solidcore::Vec3;
use solidcore::eval::plan::{EvalSurface, uv::closed_curve};

/// The knot lines of a spline surface, by the parameter they are at along u and along v,
/// increasing, each once; over three periods where the surface closes on itself (a side may
/// run on past the seam).
pub(crate) struct KnotLines([Vec<f64>; 2]);

impl KnotLines {
    /// The knot lines of `s`: a net's along u and v, a revolved profile's along the profile (its
    /// turn has none), and none on a plane.
    pub(crate) fn of(s: &EvalSurface) -> KnotLines {
        KnotLines(match s {
            EvalSurface::Plane { .. } => [Vec::new(), Vec::new()],
            EvalSurface::Nurbs { degree, knots, closed, .. } => {
                let [u, v] = knots;
                [lines(u, degree[0], closed[0]), lines(v, degree[1], closed[1])]
            }
            EvalSurface::Revolved { profile, swap, .. } => {
                let along = lines(&profile.knots, profile.degree, closed_curve(profile));
                if *swap { [Vec::new(), along] } else { [along, Vec::new()] }
            }
        })
    }

    /// Where on the side from `a` to `b` (in the surface's parameters) the surface `point` lies
    /// farthest from the straight line between the side's ends `from` and `to`, if by more than
    /// `tol`: of the places the side crosses a knot line and those half way between them. `None`
    /// for a side that crosses none, where its middle is asked instead.
    pub(crate) fn strays(
        &self,
        point: impl Fn([f64; 2]) -> Option<Vec3>,
        [a, b]: [[f64; 2]; 2],
        [from, to]: [Vec3; 2],
        tol: f64,
    ) -> Option<[f64; 2]> {
        let mut crossings: Vec<f64> = Vec::new();
        for (lines, (x, y)) in self.0.iter().zip(a.into_iter().zip(b)) {
            let (lo, hi) = (x.min(y), x.max(y));
            let first = lines.partition_point(|k| *k <= lo);
            let crossed = lines.iter().skip(first).take_while(|k| **k < hi);
            crossings.extend(crossed.map(|k| (k - x) / (y - x)));
        }
        if crossings.is_empty() {
            return None;
        }
        crossings.extend([0.0, 1.0]);
        crossings.sort_unstable_by(f64::total_cmp);
        let between = crossings.windows(2).filter_map(|w| match w {
            [s, t] => Some(0.5 * (s + t)),
            _ => None,
        });
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        crossings
            .iter()
            .copied()
            .chain(between)
            .filter(|t| *t > 0.0 && *t < 1.0)
            .filter_map(|t| Some((point(at(t))?.dist_to_segment(from, to), at(t))))
            .filter(|(off, _)| *off > tol)
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, q)| q)
    }
}

/// The distinct knots of `knots` over the interval of a spline of `degree`, its ends too, and
/// those a period either side where it is `closed`.
fn lines(knots: &[f64], degree: usize, closed: bool) -> Vec<f64> {
    let inner = knots.get(degree..knots.len().saturating_sub(degree)).unwrap_or(&[]);
    let mut once = inner.to_vec();
    once.dedup();
    let (Some(&first), Some(&last)) = (once.first(), once.last()) else {
        return Vec::new();
    };
    if !closed {
        return once;
    }
    let period = last - first;
    let mut out: Vec<f64> = [-period, 0.0, period]
        .iter()
        .flat_map(|shift| once.iter().map(move |k| k + shift))
        .collect();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::eval::plan::EvalCurve;

    /// A side is looked at in every knot span it crosses, whichever way it runs and past a seam,
    /// and one that crosses no knot line, or whose surface runs along its chord however unevenly, is
    /// taken as it is.
    #[test]
    fn a_side_strays_only_between_knot_lines_it_crosses() {
        let at = |lines: &KnotLines, height: fn(f64) -> f64, side: [[f64; 2]; 2]| {
            let point = |q: [f64; 2]| Some(Vec3::new(q[0], height(q[0]), q[1]));
            lines.strays(point, side, side.map(|q| Vec3::new(q[0], 0.0, q[1])), 0.01)
        };
        let knots: Vec<f64> = [0.0].into_iter().chain((0..=10).map(f64::from)).chain([10.0]).collect();
        let open = KnotLines([lines(&knots, 1, false), Vec::new()]);
        // A tooth on [2, 4], 1 high at 3: beside the middle of a side from 0 to 10.
        let tooth = |x: f64| (1.0 - (x - 3.0).abs()).max(0.0);
        assert_eq!(at(&open, tooth, [[0.0, 0.0], [10.0, 5.0]]), Some([3.0, 1.5]));
        assert_eq!(at(&open, tooth, [[10.0, 5.0], [0.0, 0.0]]), Some([3.0, 1.5]));
        assert_eq!(at(&open, tooth, [[4.0, 0.0], [10.0, 5.0]]), None);
        assert_eq!(at(&open, tooth, [[2.1, 0.0], [2.9, 5.0]]), None, "within one span");
        // The same tooth a period on, seen where the surface closes.
        let again = |x: f64| (1.0 - (x - 13.0).abs()).max(0.0);
        assert_eq!(at(&open, again, [[9.0, 0.0], [19.0, 0.0]]), None);
        let closed = KnotLines([lines(&knots, 1, true), Vec::new()]);
        assert_eq!(at(&closed, again, [[9.0, 0.0], [19.0, 0.0]]), Some([13.0, 0.0]));
        // Along its chord, but at another pace: not off it.
        let uneven = |q: [f64; 2]| Some(Vec3::new(0.1 * q[0] * q[0], 0.0, 0.0));
        assert_eq!(open.strays(uneven, [[0.0, 0.0], [10.0, 0.0]], [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 0.01), None);
    }

    /// A turned profile's knots are along the profile, whichever parameter that is.
    #[test]
    fn a_turned_profile_has_knot_lines_along_it_alone() {
        let turned = |swap: bool| {
            KnotLines::of(&EvalSurface::Revolved {
                profile: EvalCurve { degree: 1, knots: vec![0.0, 0.0, 1.0, 3.0, 3.0], ctrl: vec![[3.0, 0.0, 0.0, 1.0], [3.0, 0.0, 1.0, 1.0], [4.0, 0.0, 3.0, 1.0]] },
                origin: Vec3::ZERO.into(),
                axis: Vec3::Z.into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
                swap,
            })
            .0
        };
        assert_eq!(turned(false), [vec![0.0, 1.0, 3.0], vec![]]);
        assert_eq!(turned(true), [vec![], vec![0.0, 1.0, 3.0]]);
    }

    /// A turned profile closed on itself (a square ring here) is looked at past its seam too: a
    /// side across a corner strays there the same a period on, whichever parameter the profile is.
    #[test]
    fn a_closed_turned_profile_has_knot_lines_past_its_seam() {
        for swap in [false, true] {
            let ring = EvalSurface::Revolved {
                profile: EvalCurve {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
                    ctrl: vec![
                        [3.0, 0.0, 0.0, 1.0],
                        [4.0, 0.0, 0.0, 1.0],
                        [4.0, 0.0, 1.0, 1.0],
                        [3.0, 0.0, 1.0, 1.0],
                        [3.0, 0.0, 0.0, 1.0],
                    ],
                },
                origin: Vec3::ZERO.into(),
                axis: Vec3::Z.into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
                swap,
            };
            let along = |t: f64| if swap { [0.0, t] } else { [t, 0.0] };
            let point = |q: [f64; 2]| ring.derivs(q[0], q[1]).map(crate::vec::k3).map(|d| d.0);
            let strays = |from: f64, to: f64| {
                let side = [along(from), along(to)];
                let ends = side.map(|q| point(q).expect("on the ring"));
                KnotLines::of(&ring).strays(point, side, ends, 0.01)
            };
            assert_eq!(strays(0.5, 1.5), Some(along(1.0)));
            assert_eq!(strays(4.5, 5.5), Some(along(5.0)), "a period on");
            assert_eq!(strays(-3.5, -2.5), Some(along(-3.0)), "a period back");
            assert_eq!(strays(3.5, 4.5), Some(along(4.0)), "over the seam");
        }
    }
}
