//! Where a function of one parameter is least: by golden-section search between two parameters,
//! and in every dip of a range.
//!
//! A search along the function's own values comes to the bottom of a dip however shallow it is,
//! where a search that steps by the slope hardly moves.

/// The parameter in `[lo, hi]` where `f` is least, and its value there, by golden-section search in
/// `steps` steps, each of which keeps 0.618 of the bracket: a minimum of `f` in the bracket, the
/// least where it has only one. `None` where `f` gives none.
pub fn narrowed(
    f: &dyn Fn(f64) -> Option<f64>,
    mut lo: f64,
    mut hi: f64,
    steps: usize,
) -> Option<(f64, f64)> {
    let g = (5.0_f64.sqrt() - 1.0) / 2.0;
    let (mut a, mut b) = (hi - g * (hi - lo), lo + g * (hi - lo));
    let (mut fa, mut fb) = (f(a)?, f(b)?);
    for _ in 0..steps {
        if fa <= fb {
            hi = b;
            (b, fb) = (a, fa);
            a = hi - g * (hi - lo);
            fa = f(a)?;
        } else {
            lo = a;
            (a, fa) = (b, fb);
            b = lo + g * (hi - lo);
            fb = f(b)?;
        }
    }
    Some(if fa <= fb { (a, fa) } else { (b, fb) })
}

/// Golden-section steps in a dip: 0.618^80 is 2e-17, so a bracket is narrowed to a double's
/// resolution, also where `f` comes to its least at a corner, as a distance does where it is 0.
const DIP_STEPS: usize = 80;

/// The bottoms of the dips `f` has over `[lo, hi]`, each with its value: `f` is read at `samples`
/// even steps, and narrowed between the neighbours of each reading that neither of them is below.
/// The ends of the range count, where `f` falls towards them. Two dips closer than a step may be
/// read as one, and a place where `f` gives none is left out.
#[must_use]
pub fn dips(f: &dyn Fn(f64) -> Option<f64>, [lo, hi]: [f64; 2], samples: u32) -> Vec<(f64, f64)> {
    let step = (hi - lo) / f64::from(samples.max(1));
    let at = |k: u32| {
        if k >= samples {
            hi
        } else {
            lo + step * f64::from(k)
        }
    };
    let value = |t: f64| f(t).filter(|v| v.is_finite());
    let read: Vec<Option<f64>> = (0..=samples).map(|k| value(at(k))).collect();
    let above = |k: Option<u32>, v: f64| {
        let next = k.and_then(|k| read.get(k as usize).copied().flatten());
        next.is_none_or(|next| next >= v)
    };
    let mut out = Vec::new();
    for (k, v) in (0..=samples).zip(&read) {
        let Some(v) = *v else { continue };
        if !above(k.checked_sub(1), v) || !above(k.checked_add(1), v) {
            continue;
        }
        let here = (at(k), v);
        let found = narrowed(
            &value,
            at(k.saturating_sub(1)),
            at(k.saturating_add(1)),
            DIP_STEPS,
        );
        out.push(found.filter(|found| found.1 < here.1).unwrap_or(here));
    }
    out
}

/// How far below the last of `falling`, three values read evenly apart, they still come where each
/// step is the same part of the one before, as those of a search that closes in on a dip are in
/// the end: a fall by `a` and then by `b` leaves `b² / (a - b)`. 0 where the last step is no more
/// than `noise`, up or down, and `None` where they do not slow down. A guess from the values alone,
/// not a bound.
#[must_use]
pub fn left_to_fall(falling: [f64; 3], noise: f64) -> Option<f64> {
    let (a, b) = (falling[0] - falling[1], falling[1] - falling[2]);
    if b.abs() <= noise {
        return Some(0.0);
    }
    (b > 0.0 && a > b && a.is_finite()).then(|| b * b / (a - b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// 3 - cos(t) falls to 2 at 0 and at a whole turn, the ends of the range, and 3 + 1e-6 cos(t)
    /// to 3 - 1e-6 at half a turn, however shallow that is.
    #[test]
    fn a_dip_is_found_at_an_end_and_where_it_is_shallow() {
        let turn = [0.0, std::f64::consts::TAU];
        let ends = dips(&|t| Some(3.0 - t.det_cos()), turn, 32);
        assert_eq!(ends.len(), 2, "{ends:?}");
        for ((t, v), want) in ends.into_iter().zip(turn) {
            assert!(
                (t - want).abs() < 1e-6 && (v - 2.0).abs() < 1e-14,
                "{t} {v}"
            );
        }
        let shallow = dips(&|t| Some(3.0 + 1e-6 * t.det_cos()), turn, 32);
        assert_eq!(shallow.len(), 1, "{shallow:?}");
        let (t, v) = shallow[0];
        assert!((t - std::f64::consts::PI).abs() < 1e-4, "{t}");
        assert!((v - (3.0 - 1e-6)).abs() < 1e-15, "{v}");
    }

    /// |t - 0.3| over 0..1 comes to 0 at a corner: found there to a double's resolution.
    #[test]
    fn a_corner_is_found_where_it_is() {
        let at = dips(&|t| Some((t - 0.3).abs()), [0.0, 1.0], 32);
        assert_eq!(at.len(), 1, "{at:?}");
        assert!((at[0].0 - 0.3).abs() < 1e-15 && at[0].1 < 1e-15, "{at:?}");
    }

    /// 1 + 0.9^k at k = 0, 10 and 20 still comes down by 0.9^20. One that falls faster, rises or
    /// is not known has no such end.
    #[test]
    fn what_is_left_of_a_slowing_fall() {
        let at = |k: i32| 1.0 + 0.9_f64.det_powi(k);
        let left = left_to_fall([at(0), at(10), at(20)], 0.0).unwrap();
        assert!((left - 0.9_f64.det_powi(20)).abs() < 1e-14, "{left}");
        assert_eq!(left_to_fall([3.0, 2.0, 2.0], 0.0), Some(0.0));
        assert_eq!(left_to_fall([2.0, 2.0, 2.01], 0.1), Some(0.0));
        assert_eq!(left_to_fall([3.0, 2.9, 2.0], 0.1), None);
        assert_eq!(left_to_fall([3.0, 2.0, 2.5], 0.1), None);
        assert_eq!(left_to_fall([f64::INFINITY, 2.0, 1.5], 0.1), None);
    }

    /// (t² - 1)² has two dips of 0, at -1 and 1; where it is not known below 0, only the second.
    #[test]
    fn every_dip_is_given_and_an_unknown_stretch_left_out() {
        let f = |t: f64| (t * t - 1.0) * (t * t - 1.0);
        let both = dips(&|t| Some(f(t)), [-2.0, 2.0], 32);
        let places: Vec<f64> = both.iter().map(|d| d.0).collect();
        assert!(
            places.len() == 2 && (places[0] + 1.0).abs() < 1e-7 && (places[1] - 1.0).abs() < 1e-7
        );
        let one = dips(&|t| (t > 0.5).then(|| f(t)), [-2.0, 2.0], 32);
        assert!(one.len() == 1 && (one[0].0 - 1.0).abs() < 1e-7, "{one:?}");
        assert!(dips(&|_| None, [0.0, 1.0], 32).is_empty());
        assert!(dips(&|_| Some(f64::NAN), [0.0, 1.0], 32).is_empty());
    }
}
