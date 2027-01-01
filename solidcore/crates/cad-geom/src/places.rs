//! Where along a path something stands: the crossings of a plane, the place nearest a point, and
//! the places where a distance measured along the path comes down to nothing. A path is its points
//! in order, each with how far along it is.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`point_at`] | the point a length along a path |
//! | [`plane_crossings`] | where a path crosses a plane |
//! | [`nearest_place`] | the place on a path nearest a point |
//! | [`meetings`] | where a path meets something it is a known distance from |

use crate::affine::PARALLEL_ANGLE;
use crate::vector::{add, dot, sub};

/// A point of a path and how far along the path it is.
pub type Along = (f64, [f64; 3]);

/// Two places nearer than this are one, found from the two segments that meet there.
const SAME: f64 = 1e-6;

/// How many distances [`meetings`] reads at most.
const MOST_READ: u32 = 20_000;

/// The point of the segment `[from, to]` at fraction `t` of it; past its ends, on its line.
fn on_line([a, b]: [[f64; 3]; 2], t: f64) -> [f64; 3] {
    let d = sub(b, a);
    add(a, [d[0] * t, d[1] * t, d[2] * t])
}

/// The point `s` along `path`; past either end, straight on from it. `None` for a path of fewer
/// than two points, or of no length there.
#[must_use]
pub fn point_at(path: &[Along], s: f64) -> Option<[f64; 3]> {
    let last = path.len().checked_sub(2)?;
    let k = path
        .partition_point(|p| p.0 <= s)
        .saturating_sub(1)
        .min(last);
    let (&(from, a), &(to, b)) = (path.get(k)?, path.get(k + 1)?);
    (to > from).then(|| on_line([a, b], (s - from) / (to - from)))
}

/// Where `path` crosses the plane through `origin` square to `normal`, in order along it. With
/// `runs_on` the path goes straight on past both its ends: a crossing before its start is below 0,
/// one past its end over its length. A stretch within [`PARALLEL_ANGLE`] of the plane runs beside
/// it (or in it) and does not cross it.
#[must_use]
pub fn plane_crossings(
    path: &[Along],
    origin: [f64; 3],
    normal: [f64; 3],
    runs_on: bool,
) -> Vec<f64> {
    let size = dot(normal, normal).sqrt();
    let height = |p: [f64; 3]| dot(sub(p, origin), normal) / size;
    let last = path.len().saturating_sub(2);
    let mut out: Vec<f64> = Vec::new();
    for (k, pair) in path.windows(2).enumerate() {
        let [(from, a), (to, b)] = pair else {
            continue;
        };
        let (low, length) = (height(*a), to - from);
        let rise = height(*b) - low;
        if !rise.is_finite() || rise.abs() <= PARALLEL_ANGLE * length {
            continue;
        }
        let s = from - low / rise * length;
        let before = s < from - SAME && !(runs_on && k == 0);
        let past = s > to + SAME && !(runs_on && k == last);
        if !before && !past && out.iter().all(|other| (s - other).abs() > SAME) {
            out.push(s);
        }
    }
    out
}

/// How far along `path` its point nearest `p` is; `None` for a path of fewer than two points.
#[must_use]
pub fn nearest_place(path: &[Along], p: [f64; 3]) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for pair in path.windows(2) {
        let [(from, a), (to, b)] = pair else {
            continue;
        };
        let d = sub(*b, *a);
        let t = dot(sub(p, *a), d) / dot(d, d).max(f64::MIN_POSITIVE);
        let t = t.clamp(0.0, 1.0);
        let off = sub(p, on_line([*a, *b], t));
        let off = dot(off, off);
        if best.is_none_or(|(least, _)| off < least) {
            best = Some((off, from + (to - from) * t));
        }
    }
    best.map(|(_, s)| s)
}

/// Where between `from` and `to` along a path it meets something, in order: each place where
/// `distance`, how far the path at `s` is from it, comes down to `touch`, and there where it is
/// least. A distance changes by no more than the path goes on, so what is farther off is passed
/// over by as much. `None` where `distance` cannot be read, or the path runs on just beside it for
/// too long to tell.
pub fn meetings(
    [from, to]: [f64; 2],
    touch: f64,
    mut distance: impl FnMut(f64) -> Option<f64>,
) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    let mut s = from;
    let mut met: Option<(f64, f64)> = None;
    let mut read = 0;
    while s <= to {
        read += 1;
        if read > MOST_READ {
            return None;
        }
        let off = distance(s)?;
        if off <= touch {
            if met.is_none_or(|(least, _)| off < least) {
                met = Some((off, s));
            }
            s += 0.5 * touch;
            continue;
        }
        if let Some((_, near)) = met.take() {
            out.push(least([near - touch, near + touch], &mut distance)?);
        }
        s += (off - touch).max(0.5 * touch);
    }
    if let Some((_, near)) = met {
        out.push(least([near - touch, near + touch], &mut distance)?);
    }
    Some(out.into_iter().map(|s| s.clamp(from, to)).collect())
}

/// The place between `lo` and `hi` where `distance`, which falls to it and rises after it, is
/// least.
fn least([mut lo, mut hi]: [f64; 2], distance: &mut impl FnMut(f64) -> Option<f64>) -> Option<f64> {
    // (a third less each time: a tenth of a millimetre is under a hundred-thousandth of one)
    for _ in 0..24 {
        let third = (hi - lo) / 3.0;
        if distance(lo + third)? <= distance(hi - third)? {
            hi -= third;
        } else {
            lo += third;
        }
    }
    Some(0.5 * (lo + hi))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 100 along x, then 50 up along y.
    fn corner() -> Vec<Along> {
        vec![
            (0.0, [0.0; 3]),
            (100.0, [100.0, 0.0, 0.0]),
            (150.0, [100.0, 50.0, 0.0]),
        ]
    }

    fn close(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len(), "{got:?}, not {want:?}");
        for (a, b) in got.iter().zip(want) {
            assert!((a - b).abs() < 1e-5, "{got:?}, not {want:?}");
        }
    }

    /// The plane x = 30 is crossed at 30; the plane x + y = 120 leaning at the second leg at
    /// 100 + 20; the plane x = 100 at the corner, once; y = 60 only past the end, at 160; x = -5
    /// only before the start; the plane z = 3 beside the path never.
    #[test]
    fn a_path_crosses_planes_and_runs_on_past_its_ends() {
        let path = corner();
        let x = [1.0, 0.0, 0.0];
        let at = |origin, normal, on| plane_crossings(&path, origin, normal, on);
        close(&at([30.0, 7.0, 7.0], [2.0, 0.0, 0.0], false), &[30.0]);
        close(&at([120.0, 0.0, 0.0], [1.0, 1.0, 0.0], false), &[120.0]);
        close(&at([100.0, 0.0, 0.0], x, false), &[100.0]);
        close(&at([0.0, 60.0, 0.0], [0.0, 1.0, 0.0], false), &[]);
        close(&at([0.0, 60.0, 0.0], [0.0, 1.0, 0.0], true), &[160.0]);
        close(&at([-5.0, 0.0, 0.0], x, true), &[-5.0]);
        close(&at([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], true), &[]);
        assert_eq!(point_at(&path, 120.0), Some([100.0, 20.0, 0.0]));
        assert_eq!(point_at(&path, 160.0), Some([100.0, 60.0, 0.0]));
        assert_eq!(point_at(&path, -5.0), Some([-5.0, 0.0, 0.0]));
        assert_eq!(nearest_place(&path, [90.0, 20.0, 4.0]), Some(120.0));
        assert_eq!(nearest_place(&path, [-9.0, 1.0, 0.0]), Some(0.0));
    }

    /// A post of radius 10 at x = 50 stands on the first leg, 6 beside it: its wall is met
    /// at 50 - 8 and 50 + 8 (6, 8, 10). A post 11 beside the leg is not met.
    #[test]
    fn a_path_meets_a_round_wall_going_in_and_coming_out() {
        let path = corner();
        let wall = |beside: f64| {
            let path = path.clone();
            move |s: f64| {
                let p = point_at(&path, s)?;
                Some((crate::det::hypot(p[0] - 50.0, p[1] - beside) - 10.0).abs())
            }
        };
        let met = |beside| meetings([0.0, 100.0], 0.05, wall(beside)).unwrap();
        close(&met(6.0), &[42.0, 58.0]);
        close(&met(11.0), &[]);
        assert_eq!(meetings([0.0, 1.0], 0.05, |_| None), None);
    }
}
