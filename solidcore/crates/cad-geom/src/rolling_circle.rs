//! A circle rolled along a closed planar path, and where it cuts into the curve it traces away
//! from the point it touches: a roller follower riding one flank of a cam lobe narrower than
//! itself cuts into the other flank, and the cam's profile crosses itself.

/// Golden-section steps that narrow a bracket: 0.618^40 is 4e-9 of it, and a distance at its
/// least changes with the square of a step off it, so the distance found is the least to a
/// double's resolution.
const NARROWING_STEPS: usize = 40;

/// Squared distances that differ by less than this many units in the last place of the squared
/// coordinates' size are one value: rounding, not a nearer centre.
const SQUARED_ROUNDING_ULPS: f64 = 32.0;

/// Where the circle cuts into the curve it traces: centred at `centre(centre_at)`, it holds the
/// traced point `contact(contact_at)`, `clearance` from its centre, less than its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RollingCut {
    /// The path's parameter of the circle's centre.
    pub centre_at: f64,
    /// The traced curve's parameter of the point it cuts into.
    pub contact_at: f64,
    /// The distance from the circle's centre to that point.
    pub clearance: f64,
}

/// Where a circle of `radius`, its centre run along the closed path `centre`, cuts deepest into
/// the curve `contact` it traces: a point of that curve nearer than `radius - margin` to some
/// centre, the nearest found.
///
/// `contact(t)` is the point the circle touches when centred at `centre(t)`, `radius` from it.
/// Both take any parameter and repeat every `period`; `params` are their samples, increasing,
/// over one period. Each traced sample is measured against every centre sample, and each run of
/// nearest centres is narrowed on the path between its neighbours; where that comes within the
/// samples' spacing of the circle, the traced curve is narrowed between its neighbours as well, so
/// a cut between samples is found. Centres within a sample of a traced point's own (or at its own
/// place) are left out: a cut there is the path's curvature, a radius of curvature under the
/// circle's, which the caller checks point by point. The samples are the caller's to make dense
/// enough: the narrowing takes the path and the traced curve between neighbouring samples to lie
/// within their spacing of them, and sees one nearest point in each bracket.
///
/// `None` when nothing is cut, and for fewer than three samples or any point that is not given
/// or not finite.
#[must_use]
pub fn rolling_circle_cut(
    centre: &dyn Fn(f64) -> Option<[f64; 2]>,
    contact: &dyn Fn(f64) -> Option<[f64; 2]>,
    period: f64,
    params: &[f64],
    radius: f64,
    margin: f64,
) -> Option<RollingCut> {
    let n = params.len();
    if n < 3
        || !(period.is_finite()
            && period > 0.0
            && radius.is_finite()
            && radius > 0.0
            && margin >= 0.0)
    {
        return None;
    }
    let mut centres = Vec::new();
    let mut traced = Vec::new();
    let finite = |q: [f64; 2]| q.iter().all(|v| v.is_finite()).then_some(q);
    for &t in params {
        centres.push(finite(centre(t)?)?);
        traced.push(finite(contact(t)?)?);
    }
    // Where neighbouring squared distances are one value to rounding (samples closer than the
    // coordinates resolve, a circle far larger than the path), a run of them is one run.
    let size = centres
        .iter()
        .chain(&traced)
        .flatten()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let tie = SQUARED_ROUNDING_ULPS * f64::EPSILON * size * size;
    let prev = |i: usize| if i == 0 { n - 1 } else { i - 1 };
    let next = |i: usize| if i + 1 == n { 0 } else { i + 1 };
    // A sample's neighbours' parameters, the one across the period's seam shifted by it.
    let bracket = |i: usize| -> Option<(f64, f64)> {
        let lo = if i == 0 {
            params.last()? - period
        } else {
            *params.get(i - 1)?
        };
        let hi = if i + 1 == n {
            params.first()? + period
        } else {
            *params.get(i + 1)?
        };
        Some((lo, hi))
    };
    // The farther of a sample's two neighbours on its curve: between samples, a point of the curve
    // lies within this of one of them.
    let spacing = |pts: &[[f64; 2]], i: usize| -> Option<f64> {
        let here = *pts.get(i)?;
        Some(distance(here, *pts.get(prev(i))?).max(distance(here, *pts.get(next(i))?)))
    };
    let cut = margin;
    let mut deepest: Option<RollingCut> = None;
    let mut keep = |found: RollingCut| {
        if found.clearance < radius - cut && deepest.is_none_or(|d| found.clearance < d.clearance) {
            deepest = Some(found);
        }
    };
    let mut d2 = Vec::new();
    for (j, &p) in traced.iter().enumerate() {
        let own = *centres.get(j)?;
        let traced_spacing = spacing(&traced, j)?;
        d2.clear();
        d2.extend(centres.iter().map(|c| squared(p, *c)));
        for (i, &here) in d2.iter().enumerate() {
            let c = *centres.get(i)?;
            let beside = i == j || i == prev(j) || i == next(j) || squared(c, own) <= cut * cut;
            if beside {
                continue;
            }
            if here < (radius - cut) * (radius - cut) {
                keep(RollingCut {
                    centre_at: *params.get(i)?,
                    contact_at: *params.get(j)?,
                    clearance: here.sqrt(),
                });
            }
            // A run of nearest centres: no farther than either neighbour, and nearer than one of
            // them (only a run's ends, of values one to rounding, not each of its samples).
            let (before, after) = (*d2.get(prev(i))?, *d2.get(next(i))?);
            let (tied_before, tied_after) =
                ((here - before).abs() <= tie, (here - after).abs() <= tie);
            if (here > before && !tied_before)
                || (here > after && !tied_after)
                || (tied_before && tied_after)
            {
                continue;
            }
            // Between its neighbours the path lies within their spacing of this sample, and the
            // traced curve within its own spacing: farther than both from the circle, no cut.
            let reach = radius + spacing(&centres, i)? + traced_spacing;
            if here >= reach * reach {
                continue;
            }
            let (lo, hi) = bracket(i)?;
            let nearest = |q: [f64; 2]| narrowed(&|s| centre(s).map(|c| distance(q, c)), lo, hi);
            let (s, clearance) = nearest(p)?;
            keep(RollingCut {
                centre_at: s,
                contact_at: *params.get(j)?,
                clearance,
            });
            // The traced curve narrowed between its neighbours too, each of its points against
            // the path narrowed between this run's neighbours.
            let (t_lo, t_hi) = bracket(j)?;
            let (t, _) = narrowed(
                &|t| contact(t).and_then(|q| nearest(q).map(|(_, d)| d)),
                t_lo,
                t_hi,
            )?;
            let (s, clearance) = nearest(contact(t)?)?;
            keep(RollingCut {
                centre_at: s,
                contact_at: t,
                clearance,
            });
        }
    }
    deepest
}

/// The parameter in `[lo, hi]` where `f` is least, and its value there, by golden-section search:
/// a minimum of `f` in the bracket, the least where it has only one. `None` where `f` gives none.
fn narrowed(f: &dyn Fn(f64) -> Option<f64>, mut lo: f64, mut hi: f64) -> Option<(f64, f64)> {
    let g = (5.0_f64.sqrt() - 1.0) / 2.0;
    let (mut a, mut b) = (hi - g * (hi - lo), lo + g * (hi - lo));
    let (mut fa, mut fb) = (f(a)?, f(b)?);
    for _ in 0..NARROWING_STEPS {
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

fn squared(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    squared(a, b).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// The point at `rad` from the origin at `deg` degrees; a negative `rad` is on the far side.
    fn polar(rad: f64, deg: f64) -> [f64; 2] {
        let (s, c) = deg.to_radians().det_sin_cos();
        [rad * c, rad * s]
    }

    /// A circle of radius `r` rolled outside a circle of radius 20, its centre on the circle of
    /// radius 20 + r: every traced point is on the circle of radius 20, `r` from its own centre and
    /// farther from every other (no point is nearer a circle of radius 20 + r than the difference
    /// of the radii). Nothing is cut, whatever `r`.
    #[test]
    fn a_circle_rolled_round_a_circle_cuts_nothing() {
        let params: Vec<f64> = (0..72).map(|k| f64::from(k) * 5.0).collect();
        for r in [0.5, 5.0, 50.0] {
            let cut = rolling_circle_cut(
                &|t| Some(polar(20.0 + r, t)),
                &|t| Some(polar(20.0, t)),
                360.0,
                &params,
                r,
                1e-9,
            );
            assert_eq!(cut, None, "r = {r}");
        }
    }

    /// A circle of radius r whose centre runs round a circle of radius R = 2, touching on the
    /// side toward the middle: the traced point is at radius R - r. With r = 1.5 that is 0.5 out
    /// on the centre's own side, and the nearest centre to it is its own, 2 - 0.5 = 1.5 = r away:
    /// nothing is cut. With r = 3 it is r - R = 1 out on the far side, and the centre opposite it,
    /// half a turn on, is 2 - 1 = 1 away, nearer than the circle's 3: cut, with clearance 1.
    #[test]
    fn a_circle_wider_than_its_path_cuts_the_far_side() {
        let params: Vec<f64> = (0..72).map(|k| f64::from(k) * 5.0).collect();
        let narrow = rolling_circle_cut(
            &|t| Some(polar(2.0, t)),
            &|t| Some(polar(0.5, t)),
            360.0,
            &params,
            1.5,
            1e-9,
        );
        assert_eq!(narrow, None);
        let cut = rolling_circle_cut(
            &|t| Some(polar(2.0, t)),
            &|t| Some(polar(-1.0, t)),
            360.0,
            &params,
            3.0,
            1e-9,
        );
        let cut =
            cut.expect("a circle of radius 3 rolled inside a circle of radius 2 cuts across it");
        assert!((cut.clearance - 1.0).abs() < 1e-9, "{cut:?}");
        // The distance is flat at its least (1 + d²), so the angle is found only to about the
        // square root of a double's resolution: half a turn apart to 1e-4 degrees.
        let apart = (cut.centre_at - cut.contact_at).rem_euclid(360.0);
        assert!((apart - 180.0).abs() < 1e-4, "{cut:?}");
    }

    /// Fewer than three samples, or a point the path does not give, give no answer: also a point
    /// missing only between the samples, where the narrowing looks (the cutting circle of radius 3
    /// above, its path given only at the samples).
    #[test]
    fn fewer_than_three_samples_or_a_missing_point_give_none() {
        let params: Vec<f64> = (0..72).map(|k| f64::from(k) * 5.0).collect();
        let at_samples = |t: f64| (t.rem_euclid(5.0) == 0.0).then(|| polar(2.0, t));
        let between = rolling_circle_cut(
            &at_samples,
            &|t| Some(polar(-1.0, t)),
            360.0,
            &params,
            3.0,
            1e-9,
        );
        assert_eq!(between, None);
        let at = |t: f64| Some([t, 0.0]);
        assert_eq!(
            rolling_circle_cut(&at, &at, 1.0, &[0.0, 0.5], 1.0, 0.0),
            None
        );
        let missing = |t: f64| (t < 0.5).then_some([t, 0.0]);
        assert_eq!(
            rolling_circle_cut(&missing, &at, 1.0, &[0.0, 0.3, 0.6], 1.0, 0.0),
            None
        );
    }
}
