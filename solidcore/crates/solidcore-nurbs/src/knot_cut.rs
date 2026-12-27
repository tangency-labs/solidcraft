//! Boehm knot insertion and the exact cut of a B-spline to a piece of its domain, on homogeneous
//! controls given as plain numbers (NURBS Book eq. 5.10, §5.3). Moved unchanged from solidcore's
//! `eval::pcurve`, which re-exports these and turns a [`SegmentError`] into its `SolidError`.

use cad_geom::bezier::HPoint;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// Most knots a cut takes. A record spline of `131_072` controls has at most degree 16, so at
/// most `131_089` knots; `262_144` covers that.
pub const MAX_KNOTS: usize = 1 << 18;

/// A typed cut failure shared by the legacy text API and the kernel restart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SegmentError {
    /// Counts or knots the cut does not take.
    Input(&'static str),
    /// A step of the cut that cannot fail did.
    Invariant(&'static str),
    /// More knots than [`MAX_KNOTS`].
    TooManyKnots,
    /// `[a, b]` is not a piece of the domain `[lo, hi]`.
    #[allow(missing_docs)]
    Interval { a: f64, b: f64, lo: f64, hi: f64 },
    /// A knot to insert outside the domain.
    Knot(f64),
}

/// The words thiserror gave these in the kernel, unchanged.
impl std::fmt::Display for SegmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(reason) | Self::Invariant(reason) => write!(f, "{reason}"),
            Self::TooManyKnots => write!(f, "too many knots"),
            Self::Interval { a, b, lo, hi } => {
                write!(f, "[{a}, {b}] is not a piece of the domain [{lo}, {hi}]")
            }
            Self::Knot(u) => write!(f, "knot {u} is outside the domain"),
        }
    }
}

impl std::error::Error for SegmentError {}

/// The kind of failure a kernel reports for a cut refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Invalid input (`invalid input`).
    InvalidInput,
    /// A broken internal step (`port invariant`).
    PortInvariant,
    /// Input past a supported bound (`unsupported`).
    Unsupported,
}

impl Kind {
    /// The words a kernel error of this kind shows between its operation and its reason.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid input",
            Self::PortInvariant => "port invariant",
            Self::Unsupported => "unsupported",
        }
    }
}

impl SegmentError {
    /// How a kernel reports this refusal: its kind and reason (solidcore's `SolidError` for a cut).
    #[must_use]
    pub fn kernel_reason(self) -> (Kind, &'static str) {
        match self {
            Self::Input(reason) => (Kind::InvalidInput, reason),
            Self::Invariant(reason) => (Kind::PortInvariant, reason),
            Self::TooManyKnots => (Kind::Unsupported, "too many knots"),
            Self::Interval { .. } => (
                Kind::InvalidInput,
                "segment interval outside the spline domain",
            ),
            Self::Knot(_) => (Kind::InvalidInput, "knot outside the spline domain"),
        }
    }
}

/// One Boehm insertion of `u` into a B-spline of degree `p` with homogeneous control points.
pub fn insert_knot(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    u: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError> {
    insert_knot_with(p, knots, ctrl, u, |lo, u, hi| {
        let alpha = (u - lo) / (hi - lo);
        (alpha, 1.0 - alpha)
    })
}

/// Boehm insertion with separate knot differences for both blend factors.
/// This retains the small factor beside a large homogeneous weight.
pub fn insert_guide_knot(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    u: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), String> {
    insert_knot_with(p, knots, ctrl, u, guide_factors).map_err(|error| error.to_string())
}

fn guide_factors(lo: f64, u: f64, hi: f64) -> (f64, f64) {
    let span = hi - lo;
    ((u - lo) / span, (hi - u) / span)
}

pub fn insert_knot_with(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    u: f64,
    factors: impl Fn(f64, f64, f64) -> (f64, f64),
) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 {
        return Err(SegmentError::Input(
            "knot and control point counts do not match the degree",
        ));
    }
    if knots.len() >= MAX_KNOTS {
        return Err(SegmentError::TooManyKnots);
    }
    if knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| matches!(w, [a, b] if b < a))
    {
        return Err(SegmentError::Input("knots must be finite and not decrease"));
    }
    // Every insertion factor divides by a difference of two knots: a vector whose whole span
    // overflows (knots near ±f64::MAX) would make one infinite and its factor 0, a wrong
    // curve with finite points. Its span finite, every difference of two of its knots is.
    if let (Some(first), Some(last)) = (knots.first(), knots.last()) {
        if !(last - first).is_finite() {
            return Err(SegmentError::Input("knots must span a range a float holds"));
        }
    }
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) else {
        return Err(SegmentError::Knot(u));
    };
    if !(lo <= u && u <= hi) {
        return Err(SegmentError::Knot(u));
    }
    let k = crate::find_span(knots, p, n, u).ok_or(SegmentError::Knot(u))?;
    let kn = |i: usize| knots.get(i).copied().unwrap_or(0.0);
    let pt = |i: usize| ctrl.get(i).copied().unwrap_or([0.0; 4]);
    let mut q = Vec::new();
    for i in 0..=n {
        q.push(if i + p <= k {
            pt(i)
        } else if i > k {
            pt(i - 1)
        } else {
            let (lo, hi) = (kn(i), kn(i + p));
            let (alpha, beta) = if hi > lo {
                factors(lo, u, hi)
            } else {
                (1.0, 0.0)
            };
            let mut r = [0.0; 4];
            for ((r, x), y) in r.iter_mut().zip(pt(i)).zip(pt(i - 1)) {
                *r = x * alpha + y * beta;
            }
            r
        });
    }
    let mut nk: Vec<f64> = knots.iter().take(k + 1).copied().collect();
    nk.push(u);
    nk.extend(knots.iter().skip(k + 1));
    Ok((nk, q))
}

/// The piece of a B-spline (degree `p`, knots, homogeneous control points) on `[a, b]`, a
/// sub-interval of its domain, as a clamped B-spline whose domain is exactly `[a, b]`: Boehm
/// insertion of `a` and `b` until each has multiplicity `p` (NURBS Book §5.3), then the knots and
/// control points between them.
///
/// # Errors
/// Counts that do not match the degree, an interval outside the domain, or too many knots.
pub fn segment(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), String> {
    segment_data(p, knots, ctrl, a, b).map_err(|e| e.to_string())
}

pub fn segment_data(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError> {
    segment_data_with(p, knots, ctrl, a, b, insert_knot)
}

/// Exact authored tensor-row restriction using separate knot-difference factors.
/// Shares the existing cut and insertion algorithms without changing native pcurves.
///
/// # Errors
/// The cut's [`SegmentError`].
pub fn segment_guide_data(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError> {
    segment_data_with(p, knots, ctrl, a, b, |p, knots, ctrl, t| {
        insert_knot_with(p, knots, ctrl, t, guide_factors)
    })
}

fn segment_data_with(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
    insert: impl Fn(usize, &[f64], &[[f64; 4]], f64) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError>,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), SegmentError> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 {
        return Err(SegmentError::Input(
            "knot and control point counts do not match the degree",
        ));
    }
    let (lo, hi) = (
        knots.get(p).copied().unwrap_or(f64::NAN),
        knots.get(n).copied().unwrap_or(f64::NAN),
    );
    if !(lo <= a && a < b && b <= hi) {
        return Err(SegmentError::Interval { a, b, lo, hi });
    }
    let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
    for t in [a, b] {
        for _ in 0..p {
            if k.iter().filter(|&&x| x == t).count() >= p {
                break;
            }
            (k, c) = insert(p, &k, &c, t)?;
        }
    }
    let j0 = k
        .iter()
        .rposition(|&x| x == a)
        .filter(|&j| j >= p)
        .ok_or(SegmentError::Invariant("segment start"))?;
    let j1 = k
        .iter()
        .position(|&x| x == b)
        .filter(|&j| j > j0)
        .ok_or(SegmentError::Invariant("segment end"))?;
    let points = c
        .get(j0 - p..j1)
        .ok_or(SegmentError::Invariant("segment control points"))?
        .to_vec();
    let inner = k
        .get(j0 + 1..j1)
        .ok_or(SegmentError::Invariant("segment knots"))?;
    let mut out = Vec::new();
    out.extend(std::iter::repeat_n(a, p + 1));
    out.extend_from_slice(inner);
    out.extend(std::iter::repeat_n(b, p + 1));
    if out.len() != points.len() + p + 1 {
        return Err(SegmentError::Invariant("segment counts"));
    }
    Ok((out, points))
}

/// Removes every knot whose basis function has no support (`knots[i] == knots[i + degree + 1]`)
/// together with its control point, which leaves no knot of multiplicity above `degree + 1`.
///
/// The curve is the same at every parameter: such a basis function is zero everywhere, and every
/// other one keeps the knot values of its own `degree + 2` knots, since the knot removed is one
/// of a run of equal values longer than `degree + 1`. No arithmetic is done on a knot or a point.
/// Rows of a surface's net are the points along u; for v pass the column indices.
///
/// Returns whether anything was removed. A vector that does not fit its points (`knots.len() !=
/// points.len() + degree + 1`), descends, or has no extent is left alone.
pub fn drop_unsupported_knots<T>(degree: usize, knots: &mut Vec<f64>, points: &mut Vec<T>) -> bool {
    let n = points.len();
    let fits = degree.checked_add(1).and_then(|d| d.checked_add(n)) == Some(knots.len());
    let extent = matches!((knots.first(), knots.last()), (Some(a), Some(b)) if a < b);
    if !fits || !extent || knots.windows(2).any(|w| w.first() > w.get(1)) {
        return false;
    }
    // Judged on the knots as given: a run of `degree + 1 + r` equal knots has exactly `r`.
    let keep: Vec<bool> = (0..n)
        .map(|i| knots.get(i) != knots.get(i + degree + 1))
        .collect();
    if keep.iter().all(|k| *k) {
        return false;
    }
    let mut at = 0;
    knots.retain(|_| {
        let kept = keep.get(at).copied().unwrap_or(true);
        at += 1;
        kept
    });
    let mut at = 0;
    points.retain(|_| {
        let kept = keep.get(at).copied().unwrap_or(true);
        at += 1;
        kept
    });
    true
}

/// Puts every knot of a clamped B-spline within `tol` of a place exactly on it: the domain's ends
/// first, then `places` (increasing; one within `tol` of an end is that end). The end knots
/// themselves never move, so the domain stays.
///
/// For knots that a map of the parameter left a rounding error beside the place they belong on.
/// Moving a knot by at most `tol` moves the curve by at most about `tol` times its speed. Knots
/// that meet on one place can repeat there more often than a continuous spline's may (`degree`
/// times inside, `degree + 1` at an end). The spans between them had shrunk to `tol`, and the
/// extra knots go with the control points those spans had to themselves, the curve's own first
/// and last points always kept. On a curve of bounded speed these points are the one kept beside
/// them, to the same rounding. A curve can also run a real distance within so short a span (a
/// corner drawn in `1e-13` of the parameter), so `one_point` is asked of each point that goes
/// and the one kept for it, and where it says no nothing is gathered ([`one_point_within`] for
/// homogeneous points).
///
/// Returns whether anything changed. Left alone: such a curve, counts that do not match the
/// degree, knots that are not finite, descend or are not clamped, a domain not wider than
/// `4 tol`, and a vector that already repeats a knot more often than that (a spline that may
/// truly jump there).
pub fn gather_knots<T>(
    degree: usize,
    knots: &mut Vec<f64>,
    points: &mut Vec<T>,
    places: &[f64],
    tol: f64,
    one_point: impl Fn(&T, &T) -> bool,
) -> bool {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return false;
    };
    let count = degree
        .checked_add(1)
        .and_then(|d| d.checked_add(points.len()));
    let fits = degree >= 1 && points.len() > degree && count == Some(knots.len());
    let ordered = knots.iter().all(|k| k.is_finite())
        && !knots.windows(2).any(|w| matches!(w, [a, b] if b < a));
    let clamped = knots.iter().take(degree + 1).all(|k| *k == lo)
        && knots.iter().rev().take(degree + 1).all(|k| *k == hi);
    let wide = hi - lo > 4.0 * tol;
    if !(fits && ordered && clamped && wide) || excess_knots(degree, knots).any(|(_, _, n)| n > 0) {
        return false;
    }
    let mut changed = false;
    let mut moved = knots.clone();
    for k in &mut moved {
        let to = if *k - lo <= tol {
            lo
        } else if hi - *k <= tol {
            hi
        } else {
            places
                .iter()
                .copied()
                .find(|b| (b - *k).abs() <= tol && b - lo > tol && hi - b > tol)
                .unwrap_or(*k)
        };
        if to != *k {
            *k = to;
            changed = true;
        }
    }
    if !changed {
        return false;
    }
    // With `n` knots too many in a run that starts at knot `at`: the control point the curve
    // passes through at the run's left is `at - 1`, and the `n` after it have no span left. At
    // the start the curve's own first point is point 0, and at the end its own last one is the
    // one kept instead.
    let mut drop_knots = vec![false; knots.len()];
    let mut drop_points = vec![false; points.len()];
    for (at, end, n) in excess_knots(degree, &moved) {
        let (from, kept) = match end {
            Some(RunEnd::Start) => (1, 0),
            Some(RunEnd::Finish) => (at.saturating_sub(1), points.len() - 1),
            None => (at, at.saturating_sub(1)),
        };
        let Some(kept) = points.get(kept) else {
            return false;
        };
        let mut going = points.iter().skip(from).take(n);
        if !going.all(|p| one_point(p, kept)) {
            return false;
        }
        for flag in drop_knots.iter_mut().skip(at).take(n) {
            *flag = true;
        }
        for flag in drop_points.iter_mut().skip(from).take(n) {
            *flag = true;
        }
    }
    *knots = moved;
    let mut flags = drop_knots.into_iter();
    knots.retain(|_| !flags.next().unwrap_or(false));
    let mut flags = drop_points.into_iter();
    points.retain(|_| !flags.next().unwrap_or(false));
    true
}

/// Whether putting one control point `(w' P', w')` of the rational curve on `points` in the place
/// of another `(w P, w)` moves the curve by at most `most`, at every parameter.
///
/// With `N` the point's basis function and `W'` the new denominator, the curve `C` moves by
/// `N (w' (P' - P) + (w' - w) (P - C)) / W'`. The weights are positive, so `N w' <= W'` and
/// `W'` is at least the least weight; `C` and `P` lie in the hull of the control points, no
/// farther apart than the control polygon is long. So the move is at most
/// `|P' - P| + |w' - w| / w_min * length`. A weight that is not positive, or a point that is not
/// finite, is no point's equal.
pub fn one_point_within(points: &[HPoint], most: f64) -> impl Fn(&HPoint, &HPoint) -> bool {
    let least = points.iter().map(|p| p.w).fold(f64::INFINITY, f64::min);
    let places: Vec<Vec3> = points.iter().filter_map(|p| p.project()).collect();
    let whole = least > 0.0 && places.len() == points.len();
    let length: f64 = places
        .windows(2)
        .map(|w| if let [a, b] = w { a.dist(*b) } else { 0.0 })
        .sum();
    move |a, b| {
        let (Some(p), Some(q)) = (a.project(), b.project()) else {
            return false;
        };
        whole && p.dist(q) + (a.w - b.w).abs() / least * length <= most
    }
}

/// Which end of the knot vector a run of equal knots is.
#[derive(Clone, Copy)]
enum RunEnd {
    Start,
    Finish,
}

/// Each run of equal knots: where it starts, whether it is an end of the vector, and how many
/// knots it has beyond a clamped continuous spline's (`degree` inside, `degree + 1` at an end).
fn excess_knots(
    degree: usize,
    knots: &[f64],
) -> impl Iterator<Item = (usize, Option<RunEnd>, usize)> + '_ {
    let mut at = 0;
    knots.chunk_by(|a, b| a == b).map(move |run| {
        let start = at;
        at += run.len();
        let end = if start == 0 {
            Some(RunEnd::Start)
        } else if at == knots.len() {
            Some(RunEnd::Finish)
        } else {
            None
        };
        let most = degree + usize::from(end.is_some());
        (start, end, run.len().saturating_sub(most))
    })
}

#[cfg(test)]
mod unsupported_knot_tests {
    use super::{drop_unsupported_knots, gather_knots, one_point_within};
    use cad_geom::bezier::HPoint;
    use cad_values::Vec3;

    /// The curve at `t`, by the basis recurrence on the span that holds `t`.
    fn at(degree: usize, knots: &[f64], points: &[f64], t: f64) -> f64 {
        let span = crate::find_span(knots, degree, points.len(), t).unwrap();
        let mut d: Vec<f64> = (0..=degree).map(|j| points[span - degree + j]).collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let (lo, hi) = (knots[span - degree + j], knots[span + 1 + j - r]);
                let a = (t - lo) / (hi - lo);
                d[j] = (1.0 - a) * d[j - 1] + a * d[j];
            }
        }
        d[degree]
    }

    #[test]
    fn a_run_past_degree_plus_one_goes_and_the_curve_stays() {
        let cases: [(usize, Vec<f64>); 5] = [
            // At the start, inside and at the end.
            (1, vec![0., 0., 0., 1., 2., 2.]),
            (1, vec![0., 0., 1., 1., 1., 2., 2.]),
            (1, vec![0., 0., 1., 2., 2., 2.]),
            (3, vec![0., 0., 0., 0., 0., 1., 2., 2., 2., 2., 2., 2.]),
            (3, vec![0., 0., 0., 0., 1., 1., 1., 1., 1., 2., 2., 2., 2.]),
        ];
        for (degree, knots) in cases {
            let points: Vec<f64> = (0..knots.len() - degree - 1)
                .map(|i| (i * i) as f64 - 3.0 * i as f64)
                .collect();
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(drop_unsupported_knots(degree, &mut k, &mut p), "{knots:?}");
            assert_eq!(k.len(), p.len() + degree + 1);
            assert!((0..p.len()).all(|i| k[i] < k[i + degree + 1]), "{k:?}");
            for s in 0..=64 {
                let t = f64::from(s) / 32.0;
                let (was, now) = (at(degree, &knots, &points, t), at(degree, &k, &p, t));
                assert!((was - now).abs() <= 1e-12, "{knots:?} at {t}: {was} {now}");
            }
        }
    }

    /// Knots a rounding error beside a place go onto it, the ends never move, and where more
    /// meet than a continuous spline has room for, the ones too many go with their points: the
    /// curve is the same to the distance moved times its speed.
    #[test]
    fn knots_beside_a_place_are_gathered_on_it_and_the_ends_stay() {
        let e = 3e-13;
        // (degree, knots, what they become)
        let cases: [(usize, Vec<f64>, Vec<f64>); 6] = [
            // One knot just under the place, and one just over it.
            (
                2,
                vec![0., 0., 0., 0.5 - e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 1., 1., 1.],
            ),
            (
                2,
                vec![0., 0., 0., 0.5 + e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 1., 1., 1.],
            ),
            // Two that meet there, within the degree and past it.
            (
                2,
                vec![0., 0., 0., 0.5 - e, 0.5 + e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.],
            ),
            (
                1,
                vec![0., 0., 0.5 - e, 0.5 + e, 1., 1.],
                vec![0., 0., 0.5, 1., 1.],
            ),
            // Beside the start and the end.
            (
                2,
                vec![0., 0., 0., e, 0.3, 1., 1., 1.],
                vec![0., 0., 0., 0.3, 1., 1., 1.],
            ),
            (
                1,
                vec![0., 0., 0.3, 1. - 2. * e, 1. - e, 1., 1.],
                vec![0., 0., 0.3, 1., 1.],
            ),
        ];
        for (degree, knots, want) in cases {
            // Points of a curve whose control polygon's steps shrink with the spans, as a
            // curve of bounded speed has them: the samples of 3t + 1 at the Greville abscissae,
            // which are the line 3t + 1 itself.
            let points: Vec<f64> = (0..knots.len() - degree - 1)
                .map(|i| 1.0 + 3.0 * knots[i + 1..=i + degree].iter().sum::<f64>() / degree as f64)
                .collect();
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(
                gather_knots(degree, &mut k, &mut p, &[0.5], 1e-12, |a, b| (a - b).abs()
                    <= 1e-10),
                "{knots:?}"
            );
            assert_eq!(k, want);
            assert_eq!(k.len(), p.len() + degree + 1);
            assert_eq!((p.first(), p.last()), (points.first(), points.last()));
            for s in 0..=64 {
                let t = f64::from(s) / 64.0;
                assert!(
                    (at(degree, &k, &p, t) - (1.0 + 3.0 * t)).abs() <= 1e-11,
                    "{knots:?} at {t}"
                );
            }
        }
    }

    /// A place beside an end is that end, which stays; and what is not a clamped continuous
    /// spline, or has nothing beside a place, is left as it is.
    #[test]
    fn gathering_leaves_the_ends_and_what_it_cannot_take() {
        let one_point = |a: &i32, b: &i32| a == b;
        let knots = vec![0., 0., 0., 0.25, 1., 1., 1.];
        let points = vec![1, 2, 3, 4];
        for places in [&[1e-13, 1.0 - 1e-13][..], &[], &[0.5]] {
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(!gather_knots(2, &mut k, &mut p, places, 1e-12, one_point));
            assert_eq!((&k, &p), (&knots, &points));
        }
        for bad in [
            vec![0., 0., 0., 0.25, 1., 1.],
            vec![0., 0., 0.1, 0.25, 1., 1., 1.],
            vec![0., 0., 0., f64::NAN, 1., 1., 1.],
            vec![0., 0., 0., 1e-13, 2e-13, 2e-13, 2e-13],
        ] {
            let (mut k, mut p) = (bad.clone(), points.clone());
            assert!(
                !gather_knots(2, &mut k, &mut p, &[0.25 + 1e-13], 1e-12, one_point),
                "{bad:?}"
            );
            assert_eq!(p, points);
        }
        // A spline that jumps at 0.5 keeps its jump.
        let (mut k, mut p) = (
            vec![0., 0., 0.5, 0.5, 0.5 + 1e-13, 1., 1.],
            vec![0, 1, 2, 3, 4],
        );
        assert!(!gather_knots(1, &mut k, &mut p, &[0.5], 1e-12, one_point));
        assert_eq!(p.len(), 5);
    }

    /// A line that goes up to 1 within 1e-13 of the parameter and down again over the rest: at
    /// the start, at the end and inside, the corner is no rounding and stays, knots and points
    /// as they were. The same knots on a line of even speed lose the extra point.
    #[test]
    fn a_corner_within_a_rounding_error_of_a_place_is_kept() {
        let e = 1e-13;
        let cases = [
            (vec![0., 0., e, 1., 1.], vec![0., 1., 0.]),
            (vec![0., 0., 1. - e, 1., 1.], vec![0., 1., 0.]),
            (vec![0., 0., 0.5, 0.5 + e, 1., 1.], vec![0., 0., 1., 0.]),
        ];
        for (knots, points) in cases {
            let one_point = |a: &f64, b: &f64| (a - b).abs() <= 1e-10;
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(!gather_knots(1, &mut k, &mut p, &[0.5], 1e-12, one_point));
            assert_eq!((&k, &p), (&knots, &points));
            // Degree 1: point i is at the knot i + 1.
            let mut even: Vec<f64> = knots[1..knots.len() - 1].to_vec();
            assert!(gather_knots(1, &mut k, &mut even, &[0.5], 1e-12, one_point));
            assert_eq!((k.len(), even.len()), (knots.len() - 1, points.len() - 1));
        }
    }

    /// The bound is a length, however long the curve is elsewhere, and counts the weight: 1e-9 of
    /// it on a polygon 200 long moves the curve by up to 2e-7.
    #[test]
    fn one_point_is_judged_by_how_far_the_curve_moves() {
        let h = |x: f64, w: f64| HPoint::weighted(Vec3::new(x, 0.0, 0.0), w);
        // A corner 1 high beside a segment 1e12 long.
        let long = [h(0.0, 1.0), h(1.0, 1.0), h(0.0, 1.0), h(1e12, 1.0)];
        assert!(!one_point_within(&long, 1e-7)(&long[1], &long[0]));
        assert!(one_point_within(&long, 1e-7)(&long[2], &long[0]));
        let points = [h(0.0, 1.0), h(0.0, 1.0 + 1e-9), h(200.0, 1.0)];
        assert!(!one_point_within(&points, 1e-7)(&points[1], &points[0]));
        assert!(one_point_within(&points, 3e-7)(&points[1], &points[0]));
        // No bound without positive weights.
        let bad = [h(0.0, 1.0), h(0.0, 1.0), h(1.0, -1.0)];
        assert!(!one_point_within(&bad, 1e-7)(&bad[1], &bad[0]));
    }

    #[test]
    fn a_vector_within_degree_plus_one_is_untouched() {
        let (mut knots, mut points) = (vec![0., 0., 1., 1., 2., 2.], vec![1, 2, 3, 4]);
        assert!(!drop_unsupported_knots(1, &mut knots, &mut points));
        assert_eq!((knots.len(), points.len()), (6, 4));
    }

    #[test]
    fn insert_knot_rejects_domain_rounding_slack_outside_domain() {
        let p = 2;
        let ctrl3 = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 2.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
        ];
        let ctrl5 = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [3.0, 1.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
        ];
        let cases: &[(&[f64], &[[f64; 4]])] = &[
            (&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &ctrl3),
            (&[-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &ctrl5),
        ];
        for &(knots, ctrl) in cases {
            let n = ctrl.len();
            let (lo, hi) = (knots[p], knots[n]);
            let slack = lo.abs().max(hi.abs()).max(1.0) * f64::EPSILON;
            for u in [lo - slack, lo - 4.0 * slack, hi + slack, hi + 4.0 * slack] {
                assert!(crate::find_span(knots, p, n, u).is_some());
                assert_eq!(
                    super::insert_knot(p, knots, ctrl, u),
                    Err(super::SegmentError::Knot(u))
                );
                assert!(super::insert_guide_knot(p, knots, ctrl, u).is_err());
                assert_eq!(
                    super::insert_knot_with(p, knots, ctrl, u, super::guide_factors),
                    Err(super::SegmentError::Knot(u))
                );
            }
            for u in [lo, hi] {
                let (nk, nq) = super::insert_knot(p, knots, ctrl, u).unwrap();
                assert!(
                    nk.windows(2).all(|w| w[0] <= w[1]),
                    "non-monotonic knots: {nk:?}"
                );
                assert_eq!(nq.len(), n + 1);
                let (gk, gq) = super::insert_guide_knot(p, knots, ctrl, u).unwrap();
                assert!(
                    gk.windows(2).all(|w| w[0] <= w[1]),
                    "non-monotonic guide knots: {gk:?}"
                );
                assert_eq!(gq.len(), n + 1);
            }
        }
    }
}
