//! Where a B-spline curve goes through a plane, read from its control points (not upstream,
//! #36862).
//!
//! The general curve/surface solve takes one answer from each pair of tree leaves, the one
//! Newton's method reaches from the middle of the leaf. A curve that touches a plane and goes
//! through it further on in the same span (a side that runs flush with a face, rises off it by
//! 1.6e-4 and then dips through it) has two, and where the solve reached the contact, the
//! crossing was lost: the faces that meet there were never split. The height of the curve over
//! the plane is a polynomial in each span, so its crossings are known without a search; the
//! solve is then asked again beside each one it left out.
//!
//! The section of an extrusion by a plane along it asks the same of the profile (#37415): each
//! place where the profile goes through the plane is a line of the section.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::revolve_plane::bernstein_roots;
use crate::kernel::{Dip, Kernel};
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::crv_basic::Curve as NlCurve;

/// Points at which the height is read between two crossings.
const SAMPLES: u32 = 16;

/// The least sine of the angle between a curve and a plane at a crossing that is clear of any rise
/// or dip beside it ([`crossed_once`]).
const CLEAR: f64 = 0.1;

/// A parameter where a curve goes through a plane, and how far it is to the nearest other
/// place where the curve meets the plane (or the end of the interval looked at).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crossing {
    /// The curve parameter.
    pub t: f64,
    /// The parameter distance to the nearest other one, or to an end.
    pub alone: f64,
}

/// What [`crossings_left_out`] gives.
#[derive(Default)]
pub(crate) struct LeftOut {
    /// The crossings to be solved for again.
    pub crossings: Vec<Crossing>,
    /// Whether `crossings` is empty only because one of them is thin.
    pub withheld: bool,
}

/// The parameters inside `interval` where `curve`, whose control points are `nurb`'s, is on the
/// plane through `origin` with unit normal `normal`, in order. `None` where they cannot be read
/// (weights that are not positive, or a height that is no number).
fn meetings(nurb: &NlCurve, interval: &Extent1d, origin: Point3, normal: Vec3) -> Option<Vec<f64>> {
    let (p, cpts, knots) = (nurb.degree(), nurb.cpts(), nurb.knots());
    let heights = heights(nurb, origin, normal)?;
    let mut at = Vec::new();
    for s in p..cpts.len() {
        let (lo, hi) = (*knots.get(s)?, *knots.get(s + 1)?);
        let (lo, hi) = (lo.max(interval.min()), hi.min(interval.max()));
        if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
            continue;
        }
        let first = s.checked_sub(p)?;
        let own = heights.get(first..=s)?;
        // the span lies in the hull of its control points: on one side of the plane, or on it
        if own.iter().all(|&h| h > 0.0) || own.iter().all(|&h| h < 0.0) {
            continue;
        }
        if own.iter().all(|&h| h == 0.0) {
            continue;
        }
        let coefficients = bernstein_over(own, knots.get(first + 1..=s + p)?, lo, hi)?;
        at.extend(
            bernstein_roots(&coefficients)
                .into_iter()
                .map(|u| lo + (hi - lo) * u),
        );
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    Some(at)
}

/// The heights of the control points of `nurb` over the plane through `origin` with unit normal
/// `normal`, each times its weight. `None` for weights that are not positive or a height that is
/// no number.
fn heights(nurb: &NlCurve, origin: Point3, normal: Vec3) -> Option<Vec<f64>> {
    let rational = nurb.is_rational();
    let mut heights = Vec::new();
    for q in nurb.cpts() {
        let w = if rational { q.w } else { 1.0 };
        // the height times the weight: the numerator, whose zeros are the height's
        let height = normal.x * (q.x - w * origin.x)
            + normal.y * (q.y - w * origin.y)
            + normal.z * (q.z - w * origin.z);
        if !(w > 0.0 && height.is_finite()) {
            return None;
        }
        heights.push(height);
    }
    Some(heights)
}

/// The stretches of `range`, a parameter range over which the profile `nurb` was found to
/// coincide with the plane through `origin` with unit normal `normal`, that lie on the plane, and
/// the ends of `range` on the plane that are on none of them (not upstream, #37415). A stretch
/// lies on the plane where all the control points of its span do, to rounding. `None` where the
/// whole range stays within `tolerance` of the plane, and where the profile cannot be read.
///
/// The solve for a profile and a plane can give the half span beside a flush end for a range,
/// though the profile leaves the plane there by hundredths.
///
/// # Errors
///
/// Those of the curve's evaluation.
pub(crate) fn on_plane_within(
    k: &Kernel,
    curve: &Curve,
    nurb: &NlCurve,
    range: (f64, f64),
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
) -> Result<Option<OnPlane>> {
    let (a, b) = (range.0.min(range.1), range.0.max(range.1));
    let (Ok(normal), true) = (normal.unitize(), a < b) else {
        return Ok(None);
    };
    let height =
        |t: f64| -> Result<f64> { Ok(normal.dot(curve.evaluate_point(k, t)? - origin).abs()) };
    let mut leaves = false;
    for i in 1..SAMPLES {
        leaves |= height(a + (b - a) * f64::from(i) / f64::from(SAMPLES))? > tolerance;
    }
    let (true, Some(heights)) = (leaves, heights(nurb, origin, normal)) else {
        return Ok(None);
    };
    let mut on = OnPlane::default();
    let p = nurb.degree();
    for s in p..heights.len() {
        let (Some(&lo), Some(&hi)) = (nurb.knots().get(s), nurb.knots().get(s + 1)) else {
            break;
        };
        let (lo, hi) = (lo.max(a), hi.min(b));
        let flat = s
            .checked_sub(p)
            .and_then(|first| heights.get(first..=s))
            .is_some_and(|own| own.iter().all(|h| h.abs() <= EFF_ZERO));
        if !(lo < hi && flat) {
            continue;
        }
        match on.stretches.last_mut() {
            Some(last) if last.1 == lo => last.1 = hi,
            _ => on.stretches.push((lo, hi)),
        }
    }
    for end in [a, b] {
        let within = on.stretches.iter().any(|&(lo, hi)| lo <= end && end <= hi);
        if !within && height(end)? <= tolerance {
            on.ends.push(end);
        }
    }
    Ok(Some(on))
}

/// What of a parameter range lies on a plane ([`on_plane_within`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct OnPlane {
    /// The stretches that do, in order.
    pub stretches: Vec<(f64, f64)>,
    /// The range's ends on the plane that belong to no stretch.
    pub ends: Vec<f64>,
}

/// The Bernstein coefficients over `[lo, hi]` of the polynomial piece of a B-spline with the
/// `p + 1` coefficients `own` and the `2 p` knots `knots` about its span: its polar form at `lo`
/// and `hi` (de Boor's algorithm with an argument of its own at each step).
fn bernstein_over(own: &[f64], knots: &[f64], lo: f64, hi: f64) -> Option<Vec<f64>> {
    let p = own.len().checked_sub(1)?;
    (0..=p)
        .map(|j| {
            let mut d = own.to_vec();
            for r in 1..=p {
                let u = if r <= j { hi } else { lo };
                for i in (r..=p).rev() {
                    let (left, right) = (*knots.get(i - 1)?, *knots.get(p + i - r)?);
                    let a = (u - left) / (right - left);
                    let before = *d.get(i - 1)?;
                    let slot = d.get_mut(i)?;
                    *slot = (1.0 - a) * before + a * *slot;
                }
            }
            d.last().copied().filter(|c| c.is_finite())
        })
        .collect()
}

/// A stretch of a curve between two places where it meets a plane, on one side of it and farther
/// from it than the tolerance somewhere.
struct Excursion {
    /// The parameters of the two places (or an end of the interval looked at).
    between: [f64; 2],
    /// The height farthest from the plane, above 0 on the side its normal points to.
    far: f64,
    /// The point of the curve at that height.
    at: Point3,
    /// The point halfway from there to the plane.
    middle: Point3,
}

/// Where `curve`, whose control points are `nurb`'s, goes through the plane through `origin`
/// with unit normal `normal` inside `interval`, and is farther than four times `tolerance` from it
/// on both sides before it meets the plane again: at each of these there is a crossing, whatever
/// else is near. A side that rises less than that lies on the plane as far as the bodies' own
/// tolerances tell, and the vertices and faces such a crossing makes are too close to its
/// neighbours to stand. `known` tells which crossings are already found; those are left out.
///
/// None at all, unless `thin` ones are asked for, where one that is not `known`, at a place
/// `on_face` accepts, stays within a hundred times `tolerance` of the plane on both sides. Beside a
/// contact, the faces' pieces there are often too thin to be told apart by the side they lie on.
/// That it was thin is told ([`LeftOut::withheld`]): a side that dips deeper elsewhere can lose that
/// dip with the crossing (#41551).
///
/// None at all where the curve changes sides along a stretch that lies on the plane, at a place
/// `on_face` accepts (it is given the ends of the stretch). The faces are not split along such a
/// stretch, so their pieces lie on both sides of each other there; that is refused while the split
/// is not made anywhere, and with the other crossings made it could pass for a sound body.
///
/// # Errors
///
/// Those of the curve's evaluation.
#[allow(clippy::too_many_arguments)] // the solve's own values, each used once
pub(crate) fn crossings_left_out(
    k: &Kernel,
    curve: &Curve,
    nurb: &NlCurve,
    interval: &Extent1d,
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
    on_face: impl Fn(Point3) -> bool,
    known: impl Fn(&Crossing) -> bool,
    thin: bool,
) -> Result<LeftOut> {
    let Ok(normal) = normal.unitize() else {
        return Ok(LeftOut::default());
    };
    let Some(at) = meetings(nurb, interval, origin, normal) else {
        return Ok(LeftOut::default());
    };
    // nothing to look at where the solve has an answer at every place
    let place = |t: f64, before: Option<f64>, after: Option<f64>| Crossing {
        t,
        alone: (t - before.unwrap_or_else(|| interval.min()))
            .min(after.unwrap_or_else(|| interval.max()) - t),
    };
    if at.iter().enumerate().all(|(i, &t)| {
        let before = i.checked_sub(1).and_then(|i| at.get(i).copied());
        known(&place(t, before, at.get(i + 1).copied()))
    }) {
        return Ok(LeftOut::default());
    }
    let excursions = excursions(k, curve, interval, at, (origin, normal), tolerance)?;
    let mut crossings = Vec::new();
    let mut withheld = false;
    for pair in excursions.windows(2) {
        let [before, after] = pair else { continue };
        if (before.far > 0.0) == (after.far > 0.0) {
            continue;
        }
        let ([start, from], [to, end]) = (before.between, after.between);
        if to > from {
            let (p, q) = (curve.evaluate_point(k, from)?, curve.evaluate_point(k, to)?);
            // (a crossing at a knot is a root of both its spans, a rounding apart)
            if p.distance(q) > tolerance {
                if on_face(p) || on_face(q) {
                    return Ok(LeftOut::default());
                }
                continue;
            }
        }
        let crossing = place(from, Some(start), Some(end));
        if known(&crossing) {
            continue;
        }
        if before.far.abs().max(after.far.abs()) <= 100.0 * tolerance {
            let reached = on_face(curve.evaluate_point(k, from)?);
            withheld |= reached && !thin;
            if !(reached && thin) {
                continue;
            }
        }
        crossings.push(crossing);
    }
    if withheld {
        crossings.clear();
    }
    Ok(LeftOut {
        crossings,
        withheld,
    })
}

/// Where `curve`, whose control points are `nurb`'s, is farthest from the plane through `origin`
/// with unit normal `normal` between each two places inside `interval` where it meets it, whether or
/// not a crossing was left out there ([`crossings_left_out`]).
///
/// # Errors
///
/// Those of the curve's evaluation.
pub(crate) fn dips_between(
    k: &Kernel,
    curve: &Curve,
    nurb: &NlCurve,
    interval: &Extent1d,
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
) -> Result<Vec<Dip>> {
    let Ok(normal) = normal.unitize() else {
        return Ok(Vec::new());
    };
    let Some(at) = meetings(nurb, interval, origin, normal) else {
        return Ok(Vec::new());
    };
    let excursions = excursions(k, curve, interval, at, (origin, normal), tolerance)?;
    Ok(dips(&excursions, tolerance))
}

/// The points where `curve`, whose control points are `nurb`'s, is farthest from the plane through
/// `origin` with unit normal `normal` between its meetings with it, where it lies on both sides of
/// it (not upstream, #37415). Whatever the solves find of such a curve, the body made is to hold
/// these points on the right side: also where it crosses the plane at a clear angle, as a rise
/// between two such crossings can be lost too. None for any other curve, and none for one that only
/// crosses the plane once ([`crossed_once`]): it has no rise or dip there to be lost, and a side
/// that runs past the many teeth of a comb crosses the plane of each tooth's flanks so.
///
/// # Errors
///
/// Those of the curve's evaluation.
pub(crate) fn dips_through(
    k: &Kernel,
    curve: &Curve,
    nurb: &NlCurve,
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
) -> Result<Vec<Dip>> {
    let interval = curve.natural_interval();
    let Ok(normal) = normal.unitize() else {
        return Ok(Vec::new());
    };
    let Some(at) = meetings(nurb, &interval, origin, normal) else {
        return Ok(Vec::new());
    };
    if crossed_once(k, curve, &interval, &at, (origin, normal), tolerance)? {
        return Ok(Vec::new());
    }
    let excursions = excursions(k, curve, &interval, at, (origin, normal), tolerance)?;
    let above = excursions.iter().any(|e| e.far > 0.0);
    let below = excursions.iter().any(|e| e.far < 0.0);
    Ok(if above && below {
        dips(&excursions, tolerance)
    } else {
        Vec::new()
    })
}

/// Whether `curve` meets the plane only once inside `interval`, at a clear angle ([`CLEAR`]). `at`
/// are the parameters where it does, in order. An end of `interval` on the plane, to within what
/// counts as an excursion ([`excursions`]), is a meeting too: a side that starts flush with a face,
/// rises from it and dips through it meets it twice.
///
/// # Errors
///
/// Those of the curve's evaluation.
fn crossed_once(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    at: &[f64],
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
) -> Result<bool> {
    let (Some(&first), Some(&last)) = (at.first(), at.last()) else {
        return Ok(false);
    };
    // (a crossing at a knot is a root of both its spans, a rounding apart)
    if last - first > 1e-9 * interval.length() {
        return Ok(false);
    }
    for end in [interval.min(), interval.max()] {
        let height = normal.dot(curve.evaluate_point(k, end)? - origin);
        if height.abs() <= 4.0 * tolerance {
            return Ok(false);
        }
    }
    let along = curve.evaluate(k, first, 1, true, false)?;
    Ok(along
        .get(1)
        .is_some_and(|along| normal.dot(*along).abs() > CLEAR * along.length()))
}

/// `excursions` as the operation's record takes them.
fn dips(excursions: &[Excursion], tolerance: f64) -> Vec<Dip> {
    excursions
        .iter()
        .map(|e| Dip {
            at: [e.at.x, e.at.y, e.at.z],
            middle: [e.middle.x, e.middle.y, e.middle.z],
            tolerances: e.far.abs() / tolerance,
        })
        .collect()
}

/// The stretches of `curve` over `interval` between two of the parameters `at` where it meets the
/// plane, that are farther than four times `tolerance` from it.
///
/// # Errors
///
/// Those of the curve's evaluation.
fn excursions(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    at: Vec<f64>,
    (origin, normal): (Point3, Vec3),
    tolerance: f64,
) -> Result<Vec<Excursion>> {
    let mut ends = vec![interval.min()];
    ends.extend(at);
    ends.push(interval.max());
    let mut excursions = Vec::new();
    for pair in ends.windows(2) {
        let &[a, b] = pair else { continue };
        // the height farthest from the plane between the two
        let (mut far, mut farthest) = (0.0_f64, origin);
        for i in 1..SAMPLES {
            let s = f64::from(i) / f64::from(SAMPLES);
            let p = curve.evaluate_point(k, a + (b - a) * s)?;
            let h = normal.dot(p - origin);
            if h.abs() > far.abs() {
                (far, farthest) = (h, p);
            }
        }
        if far.abs() > 4.0 * tolerance {
            excursions.push(Excursion {
                between: [a, b],
                far,
                at: farthest,
                middle: farthest - 0.5 * far * normal,
            });
        }
    }
    Ok(excursions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;

    /// The curve parameters [`crossings_left_out`] gives for the plane y = 0 over 0 <= x <= `reach`
    /// and a cubic with control points (i, `heights`) and simple knots, to a tolerance of 5e-6.
    fn left_out(heights: &[f64], reach: f64) -> Vec<f64> {
        let found = asked(heights, reach, false);
        found.crossings.iter().map(|c| c.t).collect()
    }

    /// The same as [`crossings_left_out`] gives it, with `thin` ones or without.
    fn asked(heights: &[f64], reach: f64, thin: bool) -> LeftOut {
        let k = Kernel::default();
        let cpts = (0_u32..)
            .zip(heights)
            .map(|(i, &y)| CPoint::new(f64::from(i), y, 0.0, 1.0))
            .collect();
        let spans = heights.len() - 3;
        let mut knots = vec![0.0; 4];
        knots.extend((1_u32..).take(spans - 1).map(f64::from));
        let last = knots.last().expect("knot") + 1.0;
        knots.extend([last; 4]);
        let nurb = NlCurve::new(cpts, 3, knots).expect("curve");
        let curve = Curve::from(BSplineCurve::from_nurb(nurb.clone(), 3, false));
        crossings_left_out(
            &k,
            &curve,
            &nurb,
            &Extent1d::from_min_max(0.0, last),
            (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
            5e-6,
            |p| p.x >= 0.0 && p.x <= reach,
            |_| false,
            thin,
        )
        .expect("crossings")
    }

    /// #37415: a curve that goes through the plane has the farthest point of each stretch between its
    /// crossings noted, however steeply it crosses; one that stays on one side has none.
    #[test]
    fn the_dips_of_a_curve_are_noted_however_steeply_it_crosses() {
        let noted = |heights: &[f64; 4]| {
            let k = Kernel::default();
            let cpts = (0_u32..)
                .zip(heights)
                .map(|(i, &y)| CPoint::new(f64::from(i), y, 0.0, 1.0))
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let nurb = NlCurve::new(cpts, 3, knots).expect("curve");
            let curve = Curve::from(BSplineCurve::from_nurb(nurb.clone(), 3, false));
            let plane = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
            let dips = dips_through(&k, &curve, &nurb, plane, 5e-6).expect("dips");
            dips.iter().map(|d| d.at[1]).collect::<Vec<_>>()
        };
        for steep in [0.001, 0.1, 1.0] {
            // y = 3 h t (1 - t) (1 - 2 t), farthest from the plane at t = (3 -+ sqrt 3) / 6, where it
            // is h / (2 sqrt 3)
            let far = steep / (2.0 * 3.0_f64.sqrt());
            let dips = noted(&[0.0, steep, -steep, 0.0]);
            assert!(
                matches!(dips[..], [a, b] if (a - far).abs() < 1e-3 * far && (b + far).abs() < 1e-3 * far),
                "{steep}: {dips:?}"
            );
            assert!(noted(&[0.0, steep, steep, 0.0]).is_empty());
        }
    }

    /// #37415: a curve that only crosses the plane once, at a clear angle, has no point noted: no rise
    /// or dip of it can be lost there. One that starts or ends on the plane, or that lies along it
    /// where it crosses, still has its points noted.
    #[test]
    fn a_curve_that_crosses_the_plane_once_has_no_dip_noted() {
        // the cubic with control points (i, `heights`) and the inner knots `inner`
        let noted = |heights: &[f64], inner: &[f64]| {
            let k = Kernel::default();
            let cpts = (0_u32..)
                .zip(heights)
                .map(|(i, &y)| CPoint::new(f64::from(i), y, 0.0, 1.0))
                .collect();
            let knots = [&[0.0; 4][..], inner, &[1.0; 4][..]].concat();
            let nurb = NlCurve::new(cpts, 3, knots).expect("curve");
            let curve = Curve::from(BSplineCurve::from_nurb(nurb.clone(), 3, false));
            let plane = (Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
            dips_through(&k, &curve, &nurb, plane, 5e-6)
                .expect("dips")
                .len()
        };
        // y = 6 t - 3, and the same line with the crossing at a knot
        assert_eq!(noted(&[-3.0, -1.0, 1.0, 3.0], &[]), 0);
        assert_eq!(noted(&[-3.0, -2.0, 0.0, 2.0, 3.0], &[0.5]), 0);
        // y = 8 (t - 1/2)^3: it lies along the plane where it crosses
        assert_eq!(noted(&[-1.0, 1.0, -1.0, 1.0], &[]), 2);
        // y = 3 t (1 - t) (1 - 2 t) - t^3: from the plane up, and once through it
        assert_eq!(noted(&[0.0, 1.0, -1.0, -1.0], &[]), 2);
        // the same from the other end, and from a start less than a tolerance off the plane
        assert_eq!(noted(&[-1.0, -1.0, 1.0, 0.0], &[]), 2);
        assert_eq!(noted(&[1e-6, 1.0, -1.0, -1.0], &[]), 2);
        // three crossings, each at a clear angle, and both ends far from the plane
        assert_eq!(noted(&[-1.0, 5.0, -5.0, 1.0], &[]), 4);
    }

    /// #36862: a clean crossing is given; one whose rise the bodies' tolerance hides is not; and
    /// none is where the curve goes from one side to the other along a stretch on the plane that the
    /// face reaches.
    #[test]
    fn a_crossing_is_given_only_where_every_change_of_side_is_one() {
        // the curve rises, dips through the plane in the span between knots 2 and 3 or so, once
        let clean = left_out(&[0.0, 0.0, 0.0, 0.1, -1.0, 0.0, 0.0, 0.0], 100.0);
        assert_eq!(clean.len(), 1, "{clean:?}");
        // the same with a rise of less than 1e-5
        let shallow = left_out(&[0.0, 0.0, 0.0, 5e-5, -1.0, 0.0, 0.0, 0.0], 100.0);
        assert!(shallow.is_empty(), "{shallow:?}");
        // a crossing 1.6e-4 high on one side and as deep on the other, beside contacts
        let thin = left_out(&[0.0, 0.0, 0.0, 3e-4, -3e-4, 0.0, 0.0, 0.0], 100.0);
        assert!(thin.is_empty(), "{thin:?}");
        // it is told that it was, and it is given where thin ones are asked for (#41551)
        let thin = [0.0, 0.0, 0.0, 3e-4, -3e-4, 0.0, 0.0, 0.0];
        let without = asked(&thin, 100.0, false);
        assert!(without.withheld && without.crossings.is_empty());
        let with = asked(&thin, 100.0, true);
        assert!(!with.withheld && with.crossings.len() == 1);
        // the same ten times as deep
        let deeper = left_out(&[0.0, 0.0, 0.0, 3e-3, -3e-3, 0.0, 0.0, 0.0], 100.0);
        assert_eq!(deeper.len(), 1, "{deeper:?}");
        // on the plane between knots 6 and 8, below it before and above it after
        let along = [
            0.0, 0.0, 0.0, 0.1, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0,
        ];
        let through = left_out(&along, 100.0);
        assert!(through.is_empty(), "{through:?}");
        // the face ends before that stretch
        let short = left_out(&along, 4.0);
        assert_eq!(short.len(), 1, "{short:?}");
        // back to the side it came from: no change of side
        let mut back = along;
        back[10] = -0.5;
        let back = left_out(&back, 100.0);
        assert_eq!(back.len(), 1, "{back:?}");
    }
}
