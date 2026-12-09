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
