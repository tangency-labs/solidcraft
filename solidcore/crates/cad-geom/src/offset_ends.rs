//! Where an open offset curve is cut back at its free ends when it runs nearer to its source than
//! the offset distance there (#33927). Past a fold over a bend tighter than the distance right at
//! the end of an open curve (a spline whose last control points nearly meet, say), the plain
//! offset's tail comes back over the source without crossing the rest of the offset, so no
//! self-crossing trims it: [`cut_back_free_ends`] moves each end to the last point, found by
//! bisection between samples, that is still the distance from all of the source.
//!
//! The offset is given as its parameter range `0..=span`, increasing samples on it and a
//! clearance test `nearer(u)`: whether the offset's point at `u` is nearer to the source than the
//! distance (`None` when the caller could not tell). The caller owns the curves and the test.

/// Halvings [`cut_back_free_ends`] narrows each cut down by, at most.
pub const BISECTIONS: usize = 64;

/// The ends `(lo, hi)` an open offset on `0..=span` keeps, sampled at the increasing `samples`,
/// when either free end is nearer to the source than the distance (`nearer` says so at `0` or at
/// `span`): each such end is moved to the kept side of the boundary between the sample nearest
/// that end that is still kept and its neighbour toward the end, narrowed by bisection.
///
/// Every sample between the two cuts must be kept too: an offset that runs nearer to the source
/// somewhere between its ends (the source's other end coming back near its middle, say) is not
/// mended by cutting its ends, so it is not cut at all (`None`).
///
/// A sample `nearer` cannot judge counts as nearer. `None` when neither end is nearer, when
/// `nearer` cannot judge an end or a bisection point, when no sample is kept, when a sample
/// between the cuts is nearer, or when nothing would be left (`hi <= lo`).
pub fn cut_back_free_ends(
    span: f64,
    samples: &[f64],
    nearer: impl Fn(f64) -> Option<bool>,
) -> Option<(f64, f64)> {
    if samples.len() < 2 {
        return None;
    }
    // Each sample judged once: the end search and the check between the cuts both read it.
    let judged: Vec<bool> = samples
        .iter()
        .map(|u| !nearer(*u).unwrap_or(true))
        .collect();
    let kept = |k: &usize| judged.get(*k).copied().unwrap_or(false);
    // The point between a kept parameter and a nearer one where the offset stops being kept.
    let cut = |mut kept: f64, mut nearer_at: f64| -> Option<f64> {
        for _ in 0..BISECTIONS {
            let mid = (kept + nearer_at) / 2.0;
            if mid == kept || mid == nearer_at {
                break;
            }
            if nearer(mid)? {
                nearer_at = mid;
            } else {
                kept = mid;
            }
        }
        Some(kept)
    };
    let (mut lo, mut hi) = (0.0, span);
    if nearer(span)? {
        let k = (0..samples.len()).rev().find(kept)?;
        hi = cut(
            *samples.get(k)?,
            samples.get(k + 1).copied().unwrap_or(span),
        )?;
    }
    if nearer(0.0)? {
        let k = (0..samples.len()).find(kept)?;
        lo = cut(
            *samples.get(k)?,
            samples.get(k.checked_sub(1)?).copied().unwrap_or(0.0),
        )?;
    }
    if !(hi > lo && (lo > 0.0 || hi < span)) {
        return None;
    }
    // Between the cuts the offset must be the distance from all of the source at every sample.
    let between_kept = samples
        .iter()
        .zip(&judged)
        .all(|(u, kept)| !(*u > lo && *u < hi) || *kept);
    between_kept.then_some((lo, hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source that runs along the x axis from `(0, 0)` to `(len, 0)` and ends in a half-circle
    /// hook of radius `r` turning left (centre `(len, r)`), with its offset `d > r` on the left:
    /// the hook is far tighter than the distance, so the offset folds there and its tail runs back
    /// over the source without crossing the rest of the offset.
    fn sq(x: f64) -> f64 {
        x * x
    }

    struct Hook {
        len: f64,
        r: f64,
        d: f64,
    }

    impl Hook {
        fn span(&self) -> f64 {
            self.len + std::f64::consts::PI * self.r
        }

        /// The source point and its left unit normal at parameter `u` (arc length).
        fn source(&self, u: f64) -> ([f64; 2], [f64; 2]) {
            if u <= self.len {
                return ([u, 0.0], [0.0, 1.0]);
            }
            let a = (u - self.len) / self.r - std::f64::consts::FRAC_PI_2;
            let (s, c) = crate::det::sin_cos(a);
            ([self.len + self.r * c, self.r + self.r * s], [-c, -s])
        }

        fn offset(&self, u: f64) -> [f64; 2] {
            let (p, n) = self.source(u);
            [p[0] + self.d * n[0], p[1] + self.d * n[1]]
        }

        /// The exact distance from `q` to the source: the straight run, then the hook's right half.
        fn clearance(&self, q: [f64; 2]) -> f64 {
            let x = q[0].clamp(0.0, self.len);
            let line = (sq(q[0] - x) + sq(q[1])).sqrt();
            let (dx, dy) = (q[0] - self.len, q[1] - self.r);
            let to_centre = (dx * dx + dy * dy).sqrt();
            let arc = if dx >= 0.0 {
                (to_centre - self.r).abs()
            } else {
                let top = (dx * dx + sq(q[1] - 2.0 * self.r)).sqrt();
                let bottom = (dx * dx + sq(q[1])).sqrt();
                top.min(bottom)
            };
            line.min(arc)
        }

        fn nearer(&self, u: f64) -> bool {
            self.clearance(self.offset(u)) < self.d * (1.0 - 1e-9) - 1e-12
        }

        fn samples(&self, count: usize) -> Vec<f64> {
            (0..=count)
                .map(|k| self.span() * k as f64 / count as f64)
                .collect()
        }
    }

    #[test]
    fn a_hook_tighter_than_the_distance_is_cut_back_where_the_offset_stops_being_the_distance() {
        for (r, d) in [(0.002, 0.5), (0.05, 0.5), (0.1, 0.4), (0.2, 0.5)] {
            let hook = Hook { len: 20.0, r, d };
            let (lo, hi) =
                cut_back_free_ends(hook.span(), &hook.samples(400), |u| Some(hook.nearer(u)))
                    .unwrap();
            assert_eq!(lo, 0.0, "r {r}, d {d}: the plain start is kept");
            // The offset (x, d) of the straight run is `d` from the hook's top end (len, 2r) at
            // x = len - 2 sqrt(r (d - r)); nearer past it.
            let expected = hook.len - 2.0 * (r * (d - r)).sqrt();
            assert!(
                (hi - expected).abs() < 1e-7,
                "r {r}, d {d}: cut at {hi}, expected {expected}"
            );
            // Everything kept is exactly the distance from the source, and only the hook is trimmed.
            for k in 0..=256 {
                let u = lo + (hi - lo) * f64::from(k) / 256.0;
                let gap = hook.clearance(hook.offset(u));
                assert!(
                    (gap - d).abs() < 1e-8,
                    "r {r}, d {d}: {gap} from the source at {u}"
                );
            }
            assert!(hi > 18.0, "r {r}, d {d}: the offset stops at {hi}");
        }
    }

    #[test]
    fn a_hook_at_the_start_moves_the_start() {
        let hook = Hook {
            len: 20.0,
            r: 0.05,
            d: 0.5,
        };
        let span = hook.span();
        // The same offset walked from the hook end.
        let (lo, hi) =
            cut_back_free_ends(span, &hook.samples(400), |u| Some(hook.nearer(span - u))).unwrap();
        assert_eq!(hi, span);
        let expected = span - (hook.len - 2.0 * (hook.r * (hook.d - hook.r)).sqrt());
        assert!(
            (lo - expected).abs() < 1e-7,
            "cut at {lo}, expected {expected}"
        );
        assert!(hook.clearance(hook.offset(span - lo)) - hook.d > -1e-9);
    }

    #[test]
    fn nothing_is_cut_when_neither_end_is_nearer() {
        // A hook gentler than the distance on its outer side: the offset swings round it.
        let hook = Hook {
            len: 20.0,
            r: 1.0,
            d: 0.5,
        };
        assert_eq!(
            cut_back_free_ends(hook.span(), &hook.samples(100), |u| Some(hook.nearer(u))),
            None
        );
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| Some(false)),
            None
        );
    }

    #[test]
    fn nothing_is_left_or_nothing_can_be_judged() {
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| Some(true)),
            None
        );
        assert_eq!(cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |_| None), None);
        assert_eq!(cut_back_free_ends(10.0, &[0.0], |u| Some(u > 5.0)), None);
        assert_eq!(cut_back_free_ends(10.0, &[], |u| Some(u > 5.0)), None);
        // An unjudged bisection point refuses the cut.
        assert_eq!(
            cut_back_free_ends(10.0, &[0.0, 5.0, 10.0], |u| if u == 10.0 {
                Some(true)
            } else if u == 5.0 {
                Some(false)
            } else {
                None
            }),
            None
        );
        // Hostile values never panic.
        for span in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            let _ = cut_back_free_ends(span, &[0.0, f64::NAN, span], |u| {
                Some(u.is_nan() || u > 1.0)
            });
        }
    }

    #[test]
    fn an_offset_nearer_to_the_source_between_its_cuts_is_not_cut() {
        // #33927 review: the start folds and is cut back, but the offset also runs nearer to the
        // source around its middle (the source's other end comes back there): cutting the ends
        // does not mend that, so nothing is cut and the caller refuses as before.
        let samples: Vec<f64> = (0..=40).map(|k| f64::from(k) / 4.0).collect();
        assert_eq!(
            cut_back_free_ends(10.0, &samples, |u| Some(
                u < 1.0 || (4.6..=5.4).contains(&u)
            )),
            None
        );
        // A sample between the cuts that cannot be judged counts as nearer.
        assert_eq!(
            cut_back_free_ends(10.0, &samples, |u| if u == 5.0 {
                None
            } else {
                Some(u < 1.0)
            }),
            None
        );
        // Without the middle the start alone is cut.
        let (lo, hi) = cut_back_free_ends(10.0, &samples, |u| Some(u < 1.0)).unwrap();
        assert!(lo >= 1.0 && lo - 1.0 < 1e-12 && hi == 10.0, "{lo} {hi}");
    }

    #[test]
    fn the_cut_falls_on_the_kept_side_of_the_boundary() {
        let (lo, hi) = cut_back_free_ends(10.0, &[0.0, 2.5, 5.0, 7.5, 10.0], |u| {
            Some(!(1.0..=6.0).contains(&u))
        })
        .unwrap();
        assert!(lo >= 1.0 && lo - 1.0 < 1e-12, "{lo}");
        assert!(hi <= 6.0 && 6.0 - hi < 1e-12, "{hi}");
    }
}
