//! Maths on the line beside a joint along which a part is asked where it lies: on a flat face beside
//! a straight joint, or a circle round a joint on a flat face or on the round wall standing on it.
//! Where an edge lying in the face crosses that line, an opening in the part may start or end; the
//! pieces between such places, and the ones held put together again. Points are `[x, y, z]`.

use std::f64::consts::TAU;

use crate::det::DetMath;
use crate::vector::{add, cross, dot, sub};

/// How many pieces a curved edge is read in for where it crosses a line.
const STEPS: u32 = 64;

/// A line beside a joint, on one part's face. A unit direction is given as one.
#[derive(Clone, Copy, Debug)]
pub enum Track {
    /// On a flat face, `off` across (along the unit `way`, in the face) from the straight joint
    /// through `root` along the unit `along`. A place on it is its distance along from `root`.
    Straight {
        /// A point of the joint.
        root: [f64; 3],
        /// The joint's unit direction.
        along: [f64; 3],
        /// The unit way across the joint, in the face.
        way: [f64; 3],
        /// How far across the line lies.
        off: f64,
    },
    /// On a flat face of unit normal `n`, the circle of `radius` about `centre`. A place on it is
    /// its angle about `n` from the unit `y` (square to `n`), 0 to 2π.
    OnFlat {
        /// The circle's centre.
        centre: [f64; 3],
        /// The face's unit normal.
        n: [f64; 3],
        /// The unit way to angle 0.
        y: [f64; 3],
        /// The circle's radius.
        radius: f64,
    },
    /// On a round wall of `radius` about the axis through `centre` along the unit `n`, the circle
    /// `up` along it from `centre`; a place as on [`Track::OnFlat`].
    OnWall {
        /// A point of the wall's axis.
        centre: [f64; 3],
        /// The axis' unit direction.
        n: [f64; 3],
        /// The unit way to angle 0.
        y: [f64; 3],
        /// The wall's radius.
        radius: f64,
        /// How far along the axis the circle lies.
        up: f64,
    },
}

/// `v` times `k`, component by component.
fn times(v: [f64; 3], k: f64) -> [f64; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// `p` about the axis through `centre` along `n`: its angle from `y`, its distance from the axis
/// and its height along it.
fn turned(p: [f64; 3], centre: [f64; 3], n: [f64; 3], y: [f64; 3]) -> [f64; 3] {
    let w = sub(p, centre);
    let height = dot(w, n);
    let (a, b) = (dot(w, y), dot(w, cross(n, y)));
    [
        b.det_atan2(a).rem_euclid(TAU),
        (a * a + b * b).sqrt(),
        height,
    ]
}

/// Whether a place lies on the near side of the line.
fn near_side(at: &[f64; 3]) -> bool {
    at[1] < 0.0
}

impl Track {
    /// `p` as its place along the line, how far it lies across it (in the face) and how far off the
    /// face.
    #[must_use]
    pub fn place(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Track::Straight {
                root,
                along,
                way,
                off,
            } => {
                let w = sub(p, root);
                [dot(w, along), dot(w, way) - off, dot(w, cross(along, way))]
            }
            Track::OnFlat {
                centre,
                n,
                y,
                radius,
            } => {
                let [angle, far, height] = turned(p, centre, n, y);
                [angle, far - radius, height]
            }
            Track::OnWall {
                centre,
                n,
                y,
                radius,
                up,
            } => {
                let [angle, far, height] = turned(p, centre, n, y);
                [angle, height - up, far - radius]
            }
        }
    }

    /// The point of the line at place `t`.
    #[must_use]
    pub fn at(&self, t: f64) -> [f64; 3] {
        let round = |centre: [f64; 3], n: [f64; 3], y: [f64; 3], radius: f64| {
            let out = add(times(y, t.det_cos()), times(cross(n, y), t.det_sin()));
            add(centre, times(out, radius))
        };
        match *self {
            Track::Straight {
                root,
                along,
                way,
                off,
            } => add(root, add(times(along, t), times(way, off))),
            Track::OnFlat {
                centre,
                n,
                y,
                radius,
            } => round(centre, n, y, radius),
            Track::OnWall {
                centre,
                n,
                y,
                radius,
                up,
            } => add(round(centre, n, y, radius), times(n, up)),
        }
    }

    /// Whether the edge read at `points` lies in the line's face, within `tol`. An edge that only
    /// ends on the face does not.
    #[must_use]
    pub fn holds(&self, points: &[[f64; 3]], tol: f64) -> bool {
        points.len() > 1 && points.iter().all(|&p| self.place(p)[2].abs() <= tol)
    }

    /// Whether the edge read at `points` may cross the line: it does between two of them, or both
    /// lie so near it that it may between. `straight`: the edge is a line; else it runs within
    /// `chord` of the lines between its points.
    #[must_use]
    pub fn may_cross(&self, points: &[[f64; 3]], straight: bool, chord: f64) -> bool {
        let level = straight && matches!(self, Track::Straight { .. });
        let slack = if straight { 0.0 } else { 2.0 * chord };
        points.windows(2).any(|w| {
            let &[p, q] = w else { return false };
            let (a, b) = (self.place(p), self.place(q));
            let d = sub(q, p);
            // (a place across the line changes no faster than the point moves)
            near_side(&a) != near_side(&b)
                || (!level && a[1].abs() + b[1].abs() <= dot(d, d).sqrt() + slack)
        })
    }

    /// The places where an edge crosses the line, in the edge's order: `curve` gives its points over
    /// `interval`. `straight` as for [`Track::may_cross`]. `None` where the curve gives no point.
    /// A curved edge is read at 64 steps and at its nearest place between them.
    #[must_use]
    pub fn crossings(
        &self,
        straight: bool,
        [a, b]: [f64; 2],
        curve: impl Fn(f64) -> Option<[f64; 3]>,
    ) -> Option<Vec<f64>> {
        let at = |t: f64| curve(t).map(|p| self.place(p));
        let steps = if straight { 2 } else { STEPS };
        let mut read = (0..=steps)
            .map(|i| {
                let t = a + (b - a) * f64::from(i) / f64::from(steps);
                Some((t, at(t)?))
            })
            .collect::<Option<Vec<(f64, [f64; 3])>>>()?;
        // where it comes nearest the line between places on one side of it, it may cross it twice
        // (a line across a ring, both ends outside)
        let mut between = Vec::new();
        for (i, (_, here)) in read.iter().enumerate() {
            let (Some(before), Some(after)) = (
                read.get(i.saturating_sub(1)),
                read.get((i + 1).min(read.len() - 1)),
            ) else {
                continue;
            };
            let side = near_side(here);
            let far = |place: &[f64; 3]| if side { -place[1] } else { place[1] };
            let nearest = [before, after]
                .iter()
                .all(|(_, place)| near_side(place) == side && far(here) <= far(place));
            if nearest {
                let t = lowest([before.0, after.0], |t| at(t).map(|p| far(&p)))?;
                let place = at(t)?;
                if near_side(&place) != side {
                    between.push((t, place));
                }
            }
        }
        read.extend(between);
        read.sort_by(|p, q| {
            if a <= b {
                p.0.total_cmp(&q.0)
            } else {
                q.0.total_cmp(&p.0)
            }
        });
        let mut out = Vec::new();
        for w in read.windows(2) {
            let &[(mut lo, first), (mut hi, last)] = w else {
                continue;
            };
            if near_side(&first) == near_side(&last) {
                continue;
            }
            for _ in 0..60 {
                let middle = 0.5 * (lo + hi);
                if near_side(&at(middle)?) == near_side(&first) {
                    lo = middle;
                } else {
                    hi = middle;
                }
            }
            out.push(at(hi)?[0]);
        }
        Some(out)
    }

    /// How long the edge read at `points` runs along the line, where all of it lies on it within
    /// `tol`; `None` for any other edge.
    #[must_use]
    pub fn length_along(&self, points: &[[f64; 3]], tol: f64) -> Option<f64> {
        let places: Vec<[f64; 3]> = points.iter().map(|&p| self.place(p)).collect();
        if places.len() < 2 || places.iter().any(|p| p[1].abs() > tol || p[2].abs() > tol) {
            return None;
        }
        let steps = places.windows(2).map(|w| match w {
            [p, q] => (q[0] - p[0]).abs(),
            _ => 0.0,
        });
        Some(match *self {
            Track::Straight { .. } => steps.sum(),
            // (a step over the place the angles start at: the short way round)
            Track::OnFlat { radius, .. } | Track::OnWall { radius, .. } => {
                radius * steps.map(|s| s.min(TAU - s)).sum::<f64>()
            }
        })
    }
}

/// A place in `[lo, hi]` where `f` is lowest, where it falls and then rises there; the first found
/// where it is under 0.
fn lowest([mut lo, mut hi]: [f64; 2], f: impl Fn(f64) -> Option<f64>) -> Option<f64> {
    for _ in 0..48 {
        let third = (hi - lo) / 3.0;
        let (a, b) = (lo + third, hi - third);
        let (at_a, at_b) = (f(a)?, f(b)?);
        if at_a < 0.0 {
            return Some(a);
        }
        if at_b < 0.0 {
            return Some(b);
        }
        if at_a <= at_b {
            hi = b;
        } else {
            lo = a;
        }
    }
    Some(0.5 * (lo + hi))
}

/// The pieces of a line between the places `cuts` (in any order): from one of `ends` to the other,
/// a cut within `least` of an end left out; without `ends` round a circle, from the first cut to
/// itself a turn on (the whole circle from 0 where there is none).
#[must_use]
pub fn pieces(mut cuts: Vec<f64>, ends: Option<[f64; 2]>, least: f64) -> Vec<[f64; 2]> {
    if let Some([from, to]) = ends {
        cuts.retain(|c| *c > from + least && *c < to - least);
        cuts.extend([from, to]);
    }
    cuts.sort_by(f64::total_cmp);
    if ends.is_none() {
        let first = cuts.first().copied().unwrap_or(0.0);
        if cuts.is_empty() {
            cuts.push(first);
        }
        cuts.push(first + TAU);
    }
    cuts.windows(2)
        .filter_map(|w| match *w {
            [a, b] if b > a => Some([a, b]),
            _ => None,
        })
        .collect()
}

/// The stretches the `pieces` that are `held` make, neighbours put together, the ones no longer than
/// `least` left out. `closed`: the last piece runs on into the first, a turn on.
#[must_use]
pub fn stretches(pieces: &[[f64; 2]], held: &[bool], closed: bool, least: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut open = false;
    for (&[a, b], &on) in pieces.iter().zip(held) {
        match out.last_mut() {
            Some(last) if on && open => last[1] = b,
            _ if on => out.push([a, b]),
            _ => {}
        }
        open = on;
    }
    if closed && out.len() > 1 && held.first() == Some(&true) && held.last() == Some(&true) {
        let first = out.remove(0);
        if let Some(last) = out.last_mut() {
            last[1] = first[1] + TAU;
        }
    }
    out.retain(|[a, b]| b - a > least);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 3], b: [f64; 3]) -> impl Fn(f64) -> Option<[f64; 3]> {
        move |t| Some(add(a, times(sub(b, a), t)))
    }

    fn close(got: &[f64], want: &[f64], tol: f64) {
        assert!(
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < tol),
            "{got:?}, not {want:?}"
        );
    }

    /// Beside a joint along x, 0.1 off it in y: a slanted edge from (10, -5) to (20, 5) crosses y =
    /// 0.1 at x = 15.1; one along the joint crosses nothing.
    #[test]
    fn a_line_crosses_a_straight_track_once() {
        let track = Track::Straight {
            root: [0.0; 3],
            along: [1.0, 0.0, 0.0],
            way: [0.0, 1.0, 0.0],
            off: 0.1,
        };
        let (a, b) = ([10.0, -5.0, 0.0], [20.0, 5.0, 0.0]);
        assert!(track.holds(&[a, b], 0.05) && track.may_cross(&[a, b], true, 0.1));
        close(
            &track.crossings(true, [0.0, 1.0], line(a, b)).unwrap(),
            &[15.1],
            1e-9,
        );
        assert!(!track.may_cross(&[[0.0; 3], [120.0, 0.0, 0.0]], true, 0.1));
        assert!(!track.holds(&[a, [10.0, -5.0, 8.0]], 0.05));
        assert!(
            (track
                .length_along(&[[0.0; 3], [50.0, 0.0, 0.0]], 0.2)
                .unwrap()
                - 50.0)
                .abs()
                < 1e-12
        );
    }

    /// Round a circle of 25 the line x = 5, from y = -60 to 60, both its ends outside: crossed at
    /// asin(5 / 25) from y each way, the angles counted about z from y (towards -x): 2π less it and π
    /// more it. A circle of radius 6 about (0, 25) crosses it where |p| = 25 on both: at 2 asin(3 / 25)
    /// from y each way.
    #[test]
    fn a_line_and_a_circle_cross_a_ring_twice() {
        let track = Track::OnFlat {
            centre: [0.0; 3],
            n: [0.0, 0.0, 1.0],
            y: [0.0, 1.0, 0.0],
            radius: 25.0,
        };
        let (a, b) = ([5.0, -60.0, 0.0], [5.0, 60.0, 0.0]);
        assert!(track.may_cross(&[a, b], true, 0.1));
        let across = 0.2_f64.det_asin();
        let mut got = track.crossings(true, [0.0, 1.0], line(a, b)).unwrap();
        got.sort_by(f64::total_cmp);
        close(&got, &[std::f64::consts::PI + across, TAU - across], 1e-9);
        let hole = |t: f64| Some([6.0 * t.det_sin(), 25.0 + 6.0 * t.det_cos(), 0.0]);
        let mut got = track.crossings(false, [0.0, TAU], hole).unwrap();
        got.sort_by(f64::total_cmp);
        let half = 2.0 * 0.12_f64.det_asin();
        close(&got, &[half, TAU - half], 1e-9);
        for t in [0.3, 2.0, 5.5] {
            assert!((track.place(track.at(t))[0] - t).abs() < 1e-12);
        }
    }

    /// Openings at 20 to 40 and 80 to 100 of a joint 120 long leave three stretches; a cut at its end
    /// makes no piece. Round a ring one opening leaves one stretch, over the place the angles start at.
    #[test]
    fn the_held_pieces_go_together_between_the_openings() {
        let cuts = vec![100.0, 20.0, 0.0, 40.0, 60.0, 80.0, 119.95];
        let of = pieces(cuts, Some([0.0, 120.0]), 0.1);
        assert_eq!(of.len(), 6);
        let held = [true, false, true, true, false, true];
        assert_eq!(
            stretches(&of, &held, false, 0.1),
            [[0.0, 20.0], [40.0, 80.0], [100.0, 120.0]]
        );
        let of = pieces(vec![1.5, 1.0, 4.0], None, 0.001);
        close(
            &stretches(&of, &[false, true, true], true, 0.001).concat(),
            &[1.5, 1.0 + TAU],
            1e-12,
        );
        let of = pieces(vec![1.0, 1.5], None, 0.001);
        assert_eq!(
            stretches(&of, &[true, true], true, 0.001),
            [[1.0, 1.0 + TAU]]
        );
        assert_eq!(pieces(Vec::new(), None, 0.001), [[0.0, TAU]]);
    }
}
