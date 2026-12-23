//! Boehm knot insertion and the exact cut of a B-spline to a piece of its domain, on homogeneous
//! controls given as plain numbers (NURBS Book eq. 5.10, §5.3). Moved unchanged from solidcore's
//! `eval::pcurve`, which re-exports these and turns a [`SegmentError`] into its `SolidError`.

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

#[cfg(test)]
mod unsupported_knot_tests {
    use super::drop_unsupported_knots;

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
