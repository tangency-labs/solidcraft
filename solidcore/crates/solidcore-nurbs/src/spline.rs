//! B-spline machinery for NURBS surfaces: homogeneous points, the univariate basis (Cox–de Boor
//! on half-open intervals, with derivatives), Boehm knot insertion, Bézier segments, and a
//! tensor NURBS surface. T-splines are solidcore's (`crate::tspline`).
//!
//! References: Piegl & Tiller, *The NURBS Book* (2nd ed.) — §2.2 (basis definition, eq. 2.5),
//! §2.3 (derivatives, eq. 2.9), A2.1 (span search), §5.2 (knot insertion, eq. 5.10 / A5.1),
//! §1.4 (de Casteljau); Sederberg, Cardon, Finnigan, North, Zheng, Lyche 2004, "T-spline
//! simplification and local refinement", §3 (knot insertion into one blending function).
//!
//! Input is hostile: every constructor checks finiteness and sizes and returns
//! [`SplineError`] instead of panicking; no function here indexes with an unchecked number.
//!
//! Moved here from solidcraft-geom (`solidcraft_geom::bspline`, which re-exports it) unchanged, so
//! the applications' spline code and the kernel's basis are one crate.
// geom's text, moved as it is, keeps the lint level it was written to (the app workspace's): its
// indices are checked or bounded by the degree before use, as the paragraph above says.
#![allow(missing_docs, clippy::pedantic, clippy::indexing_slicing, clippy::neg_cmp_op_on_partial_ord)]

use cad_geom::bezier::split as subdivide;
pub use cad_geom::bezier::{HPoint, bezier_point};
pub use crate::basis::{Side, basis_derivatives, binomial, local_basis, local_basis_array};

use cad_geom::det::DetMath;
use cad_values::Vec3;

mod curve;
mod interval;
mod parameter_line;

pub use curve::{CurvePiece, NurbsCurve};

/// Highest polynomial degree accepted in either direction: the plan evaluator's bound
/// (`crate::MAX_SPLINE_DEGREE`), which is the B-rep record's own (`Brep::validate`;
/// solidcore-ops' `the_bounds_are_the_records` pins the two equal), so every spline a record may
/// hold can be evaluated. A G4 blend is of degree 9 (five conditions at each end). A
/// [`NurbsCurve`] has the same bound, which bounds the work a hostile curve can ask for.
pub const MAX_SPLINE_DEGREE: usize = crate::MAX_SPLINE_DEGREE;
/// Most knots accepted in one knot vector.
pub const MAX_KNOTS: usize = 1 << 14;
/// Most control points accepted in one tensor surface.
pub const MAX_SURFACE_POINTS: usize = 1 << 20;

/// Why a spline could not be built or used.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SplineError {
    #[error("invalid spline: {0}")]
    Invalid(String),
    #[error("not supported yet: {0}")]
    Unsupported(String),
    #[error("spline too large: {0}")]
    TooLarge(String),
}

pub type SplineResult<T> = Result<T, SplineError>;

/// The ordered solve's refusals in a spline's words (moved with `SplineError` from
/// solidcraft-geom's fill assemblers, the orphan rule wanting it beside the type).
impl From<crate::ordered_solve::LinearSolveFailure> for SplineError {
    fn from(error: crate::ordered_solve::LinearSolveFailure) -> Self {
        use crate::ordered_solve::LinearSolveFailure as Failure;
        let text = match error {
            Failure::InvalidShape => "the fit's equations are out of shape",
            Failure::FitSingular => "the fit's equations are singular",
            Failure::FitNonFinite => "the fit is not finite",
            Failure::PatchSingular => "the patch's equations are singular",
            Failure::PatchNonFinite => "the patch's equations have no finite solution",
            Failure::BlocksNonFinite => "the patches' equations have no finite solution",
            Failure::SharedLimit { given } => {
                return SplineError::TooLarge(format!("{given} unknowns shared by the patches about the centre (at most 4000)"));
            }
            Failure::TooLarge => return SplineError::TooLarge("the ordered solve dimension exceeds its limit".into()),
            Failure::Allocation => return SplineError::TooLarge("the ordered solve storage cannot be allocated".into()),
        };
        SplineError::Invalid(text.into())
    }
}


pub fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

/// A homogeneous control point as knot insertion combines it: in floating point ([`HPoint`]), or
/// enclosed in intervals that hold the exact result ([`interval::HInterval`]). One implementation
/// of insertion and clamping serves both.
pub(crate) trait Blend: Copy {
    /// What a point is weighted by: a number, or an interval holding one.
    type Factor: Copy;
    const ZERO: Self;
    /// The factors of the later and the earlier point for `u` between `lo < hi`:
    /// `((u − lo)/(hi − lo), (hi − u)/(hi − lo))`, both from knot differences (`1 − α` loses α's
    /// digits when α is near 1, and a weight of 10¹² beside one of 1 shows it).
    fn factors(lo: f64, u: f64, hi: f64) -> (Self::Factor, Self::Factor);
    /// `self·a + other·b`.
    fn blend(self, a: Self::Factor, other: Self, b: Self::Factor) -> Self;
}

impl Blend for HPoint {
    type Factor = f64;
    const ZERO: HPoint = HPoint::ZERO;
    fn factors(lo: f64, u: f64, hi: f64) -> (f64, f64) {
        let den = hi - lo;
        ((u - lo) / den, (hi - u) / den)
    }
    fn blend(self, a: f64, other: HPoint, b: f64) -> HPoint {
        self * a + other * b
    }
}

/// A parameter direction: along s (u, the first) or along t (v, the second).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    S,
    T,
}

impl Dir {
    /// `s` for [`Dir::S`], `t` for [`Dir::T`].
    pub fn pick<X>(self, s: X, t: X) -> X {
        match self {
            Dir::S => s,
            Dir::T => t,
        }
    }
}

/// The plan representation of a fitted, nonperiodic spline patch (`solidcraft_geom::tess`
/// re-exports it).
pub fn nurbs_surface(surface: &NurbsSurface) -> crate::plan::EvalSurface {
    crate::plan::EvalSurface::Nurbs {
        degree: surface.degree(),
        knots: surface.knots().clone(),
        count: surface.count(),
        ctrl: surface.homogeneous().iter().map(|p| [p.x, p.y, p.z, p.w]).collect(),
        closed: [false, false],
    }
}

/// Homogeneous control points from finite points and positive weights, one each: solidcore's
/// ([`crate::tspline::weighted_points`]).
pub fn weighted_points(points: &[Vec3], weights: &[f64]) -> SplineResult<Vec<HPoint>> {
    crate::tspline::weighted_points(points, weights).map_err(parameter_line::error)
}

/// Check a knot vector: finite, non-decreasing, not too long.
pub fn check_knots(knots: &[f64]) -> SplineResult<()> {
    if knots.len() > MAX_KNOTS {
        return Err(SplineError::TooLarge(format!("{} knots (at most {MAX_KNOTS})", knots.len())));
    }
    if knots.iter().any(|k| !k.is_finite()) {
        return invalid("a knot is not a finite number");
    }
    if knots.windows(2).any(|w| matches!(w, [a, b] if b < a)) {
        return invalid("knots must not decrease");
    }
    Ok(())
}

/// Ulps of the domain's magnitude a parameter may lie past a spline's domain end and still be
/// that end ([`find_span`]): the rounding of an affine step, `a + (b − a)·s`, a few ulps at most.
/// The kernel's own (`solidcore_nurbs`).
pub use crate::DOMAIN_ROUNDING;

/// The span index `k` with `knots[k] ≤ u < knots[k+1]` among the valid spans `p ≤ k < n`
/// (`n` control points), the last span closed at the domain end (NURBS Book A2.1). A parameter
/// past an end of the domain by floating-point rounding only ([`DOMAIN_ROUNDING`]) is at that
/// end: `a + (b − a)·1`, the last of a range's even steps, may round one step past `b`.
pub fn find_span(knots: &[f64], p: usize, n: usize, u: f64) -> Option<usize> {
    crate::find_span(knots, p, n, u)
}

/// Insert the knot `u` once into a B-spline with degree `p`, knots and homogeneous control
/// points (Boehm; NURBS Book eq. 5.10 / A5.1). `u` must lie in the domain `[knots[p],
/// knots[n]]`; the curve is unchanged.
pub fn insert_knot(p: usize, knots: &[f64], ctrl: &[HPoint], u: f64) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    insert_row(p, knots, ctrl, u)
}

/// [`insert_knot`] for either kind of point ([`Blend`]).
pub(crate) fn insert_row<P: Blend>(p: usize, knots: &[f64], ctrl: &[P], u: f64) -> SplineResult<(Vec<f64>, Vec<P>)> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 {
        return invalid("knot and control point counts do not match the degree");
    }
    if knots.len() >= MAX_KNOTS {
        return Err(SplineError::TooLarge("too many knots".into()));
    }
    check_knots(knots)?;
    let outside = || SplineError::Invalid(format!("knot {u} is outside the domain"));
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) else {
        return Err(outside());
    };
    if !(lo <= u && u <= hi) {
        return Err(outside());
    }
    let k = find_span(knots, p, n, u).ok_or_else(outside)?;
    let kn = |i: usize| knots.get(i).copied().unwrap_or(0.0);
    let pt = |i: usize| ctrl.get(i).copied().unwrap_or(P::ZERO);
    let mut q = Vec::with_capacity(n + 1);
    for i in 0..=n {
        q.push(if i + p <= k {
            pt(i)
        } else if i > k {
            pt(i - 1)
        } else if kn(i + p) > kn(i) {
            let (alpha, beta) = P::factors(kn(i), u, kn(i + p));
            pt(i).blend(alpha, pt(i - 1), beta)
        } else {
            pt(i)
        });
    }
    let mut nk = knots.to_vec();
    nk.insert(k + 1, u);
    Ok((nk, q))
}

/// Each knot of `us` inserted until it repeats `times` times, in order, into a B-spline with
/// degree `p`, knots and homogeneous control points: the knots and points that calling
/// [`insert_knot`] once per missing repeat gives (`while` the count of `u` is below `times`,
/// insert `u`), the same arithmetic in the same order, so the same numbers to the last bit.
/// Cutting a curve into its Bézier spans is this with every knot of its domain and `times = p`.
///
/// Calling [`insert_knot`] that way copies and checks the whole curve once per insertion, so
/// cutting a 500-point spline took about a million steps (T-5058: a sketch on a rounded
/// spline's top face cut its rim's projection every frame). An insertion only changes the `p`
/// points before the knot, and with `us` increasing every insertion lands at or after the one
/// before it: the points before that are final, and the knots and points after it are the
/// input's own. Here each is copied once, so the work is the curve's length plus `p` blends per
/// insertion. Input this cannot take that way (`us` not increasing or past the domain, knots not
/// in order) goes through [`insert_knot`] itself, with its errors.
pub fn insert_to_multiplicity(p: usize, knots: &[f64], ctrl: &[HPoint], us: &[f64], times: usize) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let n = ctrl.len();
    let in_order = n > p
        && knots.len() == n + p + 1
        && check_knots(knots).is_ok()
        && us.windows(2).all(|w| w[0] <= w[1])
        && knots.get(p).zip(knots.get(n)).is_some_and(|(&lo, &hi)| us.iter().all(|&u| lo <= u && u <= hi));
    if !in_order {
        let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
        for &u in us {
            if c.len() > p && k.len() == c.len() + p + 1 && check_knots(&k).is_ok() {
                if let (Some(&lo), Some(&hi)) = (k.get(p), k.get(c.len())) {
                    if !(lo <= u && u <= hi) {
                        return Err(SplineError::Invalid(format!("knot {u} is outside the domain")));
                    }
                }
            }
            while k.iter().filter(|x| **x == u).count() < times {
                (k, c) = insert_knot(p, &k, &c, u)?;
            }
        }
        return Ok((k, c));
    }
    // The curve as it stands: `kf` then the input's knots from `kb` on, `cf` then its points
    // from `cb` on. The knots stay in order, each insertion putting `u` after the last knot not
    // above it.
    let (mut kf, mut kb): (Vec<f64>, usize) = (Vec::with_capacity(knots.len() + us.len() * times), 0);
    let (mut cf, mut cb): (Vec<HPoint>, usize) = (Vec::with_capacity(n + us.len() * times), 0);
    for &u in us {
        loop {
            let len = kf.len() + knots.len() - kb;
            let at = |i: usize| if i < kf.len() { kf.get(i).copied() } else { knots.get(kb + i - kf.len()).copied() };
            // The repeats of `u`: a run, the knots being in order.
            let first = partition(len, &at, |x| x < u);
            if partition(len, &at, |x| x <= u) - first >= times {
                break;
            }
            if len >= MAX_KNOTS {
                return Err(SplineError::TooLarge("too many knots".into()));
            }
            let n = len - p - 1;
            let k = span_of(len, &at, p, n, u).ok_or_else(|| SplineError::Invalid(format!("knot {u} is outside the domain")))?;
            // What the insertion reads: knots up to k + p, points up to k.
            while kf.len() <= k + p {
                let Some(&x) = knots.get(kb) else { break };
                kf.push(x);
                kb += 1;
            }
            while cf.len() <= k {
                let Some(&q) = ctrl.get(cb) else { break };
                cf.push(q);
                cb += 1;
            }
            let kn = |i: usize| kf.get(i).copied().unwrap_or(0.0);
            // Point k moves up one; points k − p + 1 ..= k blend with the one before, the
            // highest first so each reads its neighbour unchanged ([`insert_row`]).
            let last = cf.get(k).copied().unwrap_or(HPoint::ZERO);
            cf.insert(k + 1, last);
            for i in (k + 1 - p..=k).rev() {
                if kn(i + p) > kn(i) {
                    let (alpha, beta) = HPoint::factors(kn(i), u, kn(i + p));
                    let (Some(&here), Some(&before)) = (cf.get(i), cf.get(i - 1)) else { continue };
                    if let Some(slot) = cf.get_mut(i) {
                        *slot = here.blend(alpha, before, beta);
                    }
                }
            }
            kf.insert(k + 1, u);
        }
    }
    kf.extend_from_slice(knots.get(kb..).unwrap_or_default());
    cf.extend_from_slice(ctrl.get(cb..).unwrap_or_default());
    Ok((kf, cf))
}

/// How many of the first `len` knots `at` gives satisfy `below` (they come first: the knots are
/// in order), by bisection.
fn partition(len: usize, at: &impl Fn(usize) -> Option<f64>, below: impl Fn(f64) -> bool) -> usize {
    let (mut lo, mut hi) = (0, len);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if at(mid).is_some_and(&below) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// [`find_span`] over knots read through `at` (`len` of them).
fn span_of(len: usize, at: &impl Fn(usize) -> Option<f64>, p: usize, n: usize, u: f64) -> Option<usize> {
    if n <= p || len != n + p + 1 || !u.is_finite() {
        return None;
    }
    let (lo, hi) = (at(p)?, at(n)?);
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return None;
    }
    let slack = DOMAIN_ROUNDING * f64::EPSILON * lo.abs().max(hi.abs()).max(1.0);
    if u < lo - slack || u > hi + slack {
        return None;
    }
    let u = u.clamp(lo, hi);
    let mut k = if u >= hi {
        n - 1
    } else {
        // Knots p..n not above u, as `find_span` counts them.
        let below = partition(n, at, |x| x <= u).max(p) - p;
        p + below.checked_sub(1)?
    };
    while k > p && !(at(k)? < at(k + 1)?) {
        k -= 1;
    }
    Some(k)
}

/// The knots and control points of a B-spline (degree `p`) that shape it on `[a, b]`, a
/// sub-interval of its domain: those of the spans `[a, b]` meets, from the control point `p`
/// before the span of `a` to the last of the span `b` ends. A B-spline of its own, the same
/// curve on `[a, b]`.
fn spans_met<'a>(p: usize, knots: &'a [f64], ctrl: &'a [HPoint], a: f64, b: f64) -> (&'a [f64], &'a [HPoint]) {
    let n = ctrl.len();
    let ia = knots.get(..n).map_or(p, |k| k.partition_point(|&x| x <= a)).saturating_sub(1).max(p);
    let ib = knots.get(p + 1..=n).map_or(n, |k| p + 1 + k.partition_point(|&x| x < b)).min(n);
    match (knots.get(ia - p..ib + p + 1), ctrl.get(ia - p..ib)) {
        (Some(k), Some(c)) => (k, c),
        _ => (knots, ctrl),
    }
}

/// The piece of a B-spline (degree `p`, knots, homogeneous control points) on `[a, b]`, a
/// sub-interval of its domain, as a clamped B-spline of its own whose domain is exactly
/// `[a, b]`: the same points at the same parameters. Exact up to rounding: Boehm insertion of
/// `a` and `b` until each has multiplicity `p` (NURBS Book §5.3, curve splitting), then the
/// knots and control points between them.
pub fn segment(p: usize, knots: &[f64], ctrl: &[HPoint], a: f64, b: f64) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 {
        return invalid("knot and control point counts do not match the degree");
    }
    let (lo, hi) = (knots.get(p).copied().unwrap_or(f64::NAN), knots.get(n).copied().unwrap_or(f64::NAN));
    if !(lo <= a && a < b && b <= hi) {
        return invalid(format!("[{a}, {b}] is not a piece of the domain [{lo}, {hi}]"));
    }
    // Only the spans [a, b] meets shape the segment: their control points, from the one p before
    // the span of `a` to the last of the span `b` ends, and the knots between. The insertions
    // run on them alone (knot insertion changes control points only within p spans of the
    // knot), where copying the whole curve for each insertion made cutting a curve into its
    // spans quadratic in them.
    let (lk, lc) = spans_met(p, knots, ctrl, a, b);
    // The knots a cut reads are the window's: a knot equal to `a` or `b` lies in it (the window
    // runs p knots past each end's span), so counting there gives the multiplicity, and no step
    // reads a knot outside it. Every cut checks them, inserting or not; the whole curve's knot
    // count with the insertions still below the most is its length alone. A cut costs O(p)
    // besides the two binary searches, however many spans the curve has; validating the whole
    // knot vector is its constructor's job (the importers check it once per curve).
    check_knots(lk)?;
    let insertions: usize = [a, b].iter().map(|&t| p.saturating_sub(lk.iter().filter(|&&x| x == t).count())).sum();
    if insertions > 0 {
        if knots.len() > MAX_KNOTS {
            return Err(SplineError::TooLarge(format!("{} knots (at most {MAX_KNOTS})", knots.len())));
        }
        if knots.len() + insertions > MAX_KNOTS {
            return Err(SplineError::TooLarge("too many knots".into()));
        }
    }
    let (mut k, mut c) = (lk.to_vec(), lc.to_vec());
    for t in [a, b] {
        // At most p insertions each.
        for _ in 0..p {
            if k.iter().filter(|&&x| x == t).count() >= p {
                break;
            }
            (k, c) = insert_knot(p, &k, &c, t)?;
        }
    }
    // The curve at a (from the right) is control point j0 − p, j0 the last knot equal to a;
    // at b (from the left) control point j1 − 1, j1 the first knot equal to b.
    let j0 = k.iter().rposition(|&x| x == a).filter(|&j| j >= p).ok_or_else(|| SplineError::Invalid("segment start".into()))?;
    let j1 = k.iter().position(|&x| x == b).filter(|&j| j > j0).ok_or_else(|| SplineError::Invalid("segment end".into()))?;
    let points = c.get(j0 - p..j1).ok_or_else(|| SplineError::Invalid("segment control points".into()))?.to_vec();
    let inner = k.get(j0 + 1..j1).ok_or_else(|| SplineError::Invalid("segment knots".into()))?;
    let mut out = Vec::with_capacity(inner.len() + 2 * p + 2);
    out.extend(std::iter::repeat_n(a, p + 1));
    out.extend_from_slice(inner);
    out.extend(std::iter::repeat_n(b, p + 1));
    if out.len() != points.len() + p + 1 {
        return invalid("segment counts");
    }
    Ok((out, points))
}

/// The most times [`strays`] halves a piece before it stops looking and answers that the curve
/// strays.
const MAX_STRAY_CUTS: usize = 256;

/// Whether the B-spline (`knots`, homogeneous control points; the degree is what their counts
/// leave) goes farther than `within` from the straight segment `from`-`to` anywhere between the
/// parameters `range` (in either order; a part outside the domain is not looked at): what a
/// polyline's segment is accepted by.
///
/// It is decided for the whole piece, not at sample parameters. A spline with positive weights
/// lies in the hull of its control points, and the distance from a segment is convex, so a piece
/// whose control points are all within `within` is within it. A clamped piece's first and last
/// control points are on the curve, so one of them farther off is a point of the curve farther
/// off. Otherwise the piece is halved; each half's control points lie closer to its curve.
///
/// `false` where there is no such bound to give: `within` is not a positive finite number, a
/// weight is not positive, or the spline is not valid. `true` when 256 halvings
/// (or the parameters' last bits) leave it open, or a piece meets too many spans to be cut
/// ([`MAX_KNOTS`]; a shorter one meets fewer), so that `false` from a bound always holds.
pub fn strays(
    knots: &[f64],
    ctrl: &[HPoint],
    range: [f64; 2],
    [from, to]: [Vec3; 2],
    within: f64,
) -> bool {
    use cad_geom::vec_geom::Vec3Geom as _;
    let n = ctrl.len();
    let Some(p) = knots
        .len()
        .checked_sub(n + 1)
        .filter(|p| (1..=MAX_SPLINE_DEGREE).contains(p))
    else {
        return false;
    };
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) else {
        return false;
    };
    let [a, b] = range;
    let (start, end) = (a.min(b).max(lo), a.max(b).min(hi));
    if !(within > 0.0 && within.is_finite() && start < end) {
        return false;
    }
    let off = |q: Vec3| q.dist_to_segment(from, to);
    // of the spans it meets alone, so that a long curve's knots do not keep a short piece whole
    let (knots, ctrl) = spans_met(p, knots, ctrl, start, end);
    let whole = match segment(p, knots, ctrl, start, end) {
        Ok(whole) => whole,
        Err(e) => return matches!(e, SplineError::TooLarge(_)),
    };
    let mut open = vec![([start, end], whole)];
    let mut cuts = 0;
    while let Some(([u, v], (piece_knots, piece))) = open.pop() {
        let mut inside = true;
        for h in &piece {
            match h.project() {
                Some(q) if h.w > 0.0 => inside &= off(q) <= within,
                _ => return false,
            }
        }
        if inside {
            continue;
        }
        if piece
            .first()
            .into_iter()
            .chain(piece.last())
            .filter_map(|h| h.project())
            .any(|q| off(q) > within)
        {
            return true;
        }
        let m = 0.5 * (u + v);
        if cuts >= MAX_STRAY_CUTS || !(u < m && m < v) {
            return true;
        }
        cuts += 1;
        for half in [[u, m], [m, v]] {
            match segment(p, &piece_knots, &piece, half[0], half[1]) {
                Ok(cut) => open.push((half, cut)),
                Err(e) => return matches!(e, SplineError::TooLarge(_)),
            }
        }
    }
    false
}

/// Bernstein polynomial `Bᵢ,ₚ(x)`.
pub fn bernstein(p: usize, i: usize, x: f64) -> f64 {
    if i > p {
        return 0.0;
    }
    binomial(p, i) * x.det_powi(i as i32) * (1.0 - x).det_powi((p - i) as i32)
}

/// One row of a B-spline (degree `p`, knots, homogeneous control points) clamped on its domain
/// `[knots[p], knots[n]]`: each domain end inserted until it repeats `p` times (§5.2), then the
/// basis functions that vanish on the domain dropped (a basis function's last span does not
/// depend on its first knot, so that knot moves to the domain end). The curve on the domain is
/// unchanged.
pub(crate) fn clamp_row<P: Blend>(p: usize, knots: &[f64], row: &[P]) -> SplineResult<(Vec<f64>, Vec<P>)> {
    let n = row.len();
    let (Some(&a), Some(&b)) = (knots.get(p), knots.get(n)) else { return invalid("too few knots") };
    let (mut knots, mut row) = (knots.to_vec(), row.to_vec());
    for (at_end, x) in [(false, a), (true, b)] {
        let mult = |k: &[f64]| k.iter().filter(|&&y| y == x).count();
        let mut guard = 0;
        while mult(&knots) < p {
            guard += 1;
            if guard > p + 1 {
                return invalid("clamping did not converge");
            }
            (knots, row) = insert_row(p, &knots, &row, x)?;
        }
        let n = row.len();
        let (first, last) = if at_end {
            // Functions i with i ≥ (first index of x) start at or past the end.
            (0, knots.iter().position(|&y| y == x).unwrap_or(n).min(n))
        } else {
            // Functions i with i + p + 1 ≤ (last index of x) end at or before the start.
            (knots.iter().rposition(|&y| y == x).unwrap_or(p).saturating_sub(p), n)
        };
        if last <= first + p {
            return invalid("too few control points remain after clamping");
        }
        let mut nk: Vec<f64> = knots.get(first..last + p + 1).map(<[f64]>::to_vec).unwrap_or_default();
        if at_end {
            nk.last_mut().into_iter().for_each(|y| *y = x);
        } else {
            nk.first_mut().into_iter().for_each(|y| *y = x);
        }
        row = row.get(first..last).map(<[P]>::to_vec).unwrap_or_default();
        knots = nk;
    }
    Ok((knots, row))
}

/// The control points of the piece of a Bézier curve over `[a, b] ⊂ [0, 1]` (two de Casteljau
/// subdivisions).
pub fn bezier_segment(ctrl: &[HPoint], a: f64, b: f64) -> SplineResult<Vec<HPoint>> {
    if !(a.is_finite() && b.is_finite() && 0.0 <= a && a < b && b <= 1.0) {
        return invalid("a Bézier segment must satisfy 0 ≤ a < b ≤ 1");
    }
    // Left part [0, b], then its right part from a/b.
    let left = subdivide(ctrl, b).0;
    Ok(subdivide(&left, a / b).1)
}

/// The sine of the angle between the tangent planes two sides have where they meet, each given by
/// its derivatives in u and v there; `None` where one has no normal.
pub fn joint_turn(before: [Vec3; 2], after: [Vec3; 2]) -> Option<f64> {
    use cad_geom::vec_geom::Vec3Geom as _;
    let normal = |[du, dv]: [Vec3; 2]| du.cross(dv).normalized();
    Some(normal(before)?.cross(normal(after)?).len())
}

/// Most times [`NurbsSurface::with_a_gentle_net`] halves the spans.
const GENTLER_ROUNDS: usize = 3;

/// A rational tensor-product B-spline (NURBS) surface. Control point `(i, j)` (i along u, j
/// along v) is `ctrl[j·count_u + i]`; the domain is `[knots_u[p], knots_u[n]] × …`.
#[derive(Clone, Debug, PartialEq)]
pub struct NurbsSurface {
    degree: [usize; 2],
    knots: [Vec<f64>; 2],
    count: [usize; 2],
    ctrl: Vec<HPoint>,
}

impl NurbsSurface {
    /// Point and first partial derivatives in the spline's own parameter domain.
    pub fn derivs(&self, uv: [f64; 2]) -> Option<(Vec3, Vec3, Vec3)> {
        if uv.iter().zip(self.domain()).any(|(&t, [a, b])| !t.is_finite() || t < a || t > b) {
            return None;
        }
        crate::plan::nurbs_derivs(self.degree(), self.knots(), self.count(), self.homogeneous(), uv, |c| [c.x, c.y, c.z, c.w])
    }
    /// A surface from Cartesian points and positive weights (one per point, u fastest).
    pub fn new(degree: [usize; 2], knots: [Vec<f64>; 2], points: &[Vec3], weights: &[f64]) -> SplineResult<NurbsSurface> {
        Self::from_homogeneous(degree, knots, weighted_points(points, weights)?)
    }

    /// A surface from homogeneous control points (u fastest).
    pub fn from_homogeneous(degree: [usize; 2], knots: [Vec<f64>; 2], ctrl: Vec<HPoint>) -> SplineResult<NurbsSurface> {
        let mut count = [0; 2];
        for d in 0..2 {
            let (p, kn) = (degree[d], &knots[d]);
            if p == 0 || p > MAX_SPLINE_DEGREE {
                return Err(SplineError::Unsupported(format!("degree {p} (1 to {MAX_SPLINE_DEGREE})")));
            }
            check_knots(kn)?;
            let n = kn.len().checked_sub(p + 1).filter(|&n| n > p).ok_or_else(|| SplineError::Invalid("too few knots for the degree".into()))?;
            if !(kn.get(p) < kn.get(n)) {
                return invalid("the surface's domain is empty");
            }
            count[d] = n;
        }
        if count[0].checked_mul(count[1]).is_none_or(|c| c > MAX_SURFACE_POINTS) {
            return Err(SplineError::TooLarge(format!("more than {MAX_SURFACE_POINTS} control points")));
        }
        if ctrl.len() != count[0] * count[1] {
            return invalid(format!("{} control points, expected {}", ctrl.len(), count[0] * count[1]));
        }
        if ctrl.iter().any(|h| !h.is_finite() || !(h.w > 0.0)) {
            return invalid("control points must be finite with positive weights");
        }
        Ok(NurbsSurface { degree, knots, count, ctrl })
    }

    pub fn degree(&self) -> [usize; 2] {
        self.degree
    }
    pub fn knots(&self) -> &[Vec<f64>; 2] {
        &self.knots
    }
    /// Control point counts along u and v.
    pub fn count(&self) -> [usize; 2] {
        self.count
    }
    pub fn homogeneous(&self) -> &[HPoint] {
        &self.ctrl
    }
    /// The control net.
    pub fn net(&self) -> crate::grid::Grid<HPoint> {
        crate::grid::Grid::checked(self.count, self.ctrl.clone())
    }
    /// Control point `(i, j)`.
    pub fn point(&self, i: usize, j: usize) -> HPoint {
        self.ctrl.get(j * self.count[0] + i).copied().unwrap_or(HPoint::ZERO)
    }

    /// The largest distance of a control point from the first: the size of the whole surface, also
    /// where its corners coincide or lie along one line (a tube's all lie on its seam). Every point
    /// of the surface is within it of the first control point, by the convex hull of the net.
    pub fn reach(&self) -> f64 {
        use cad_geom::vec_geom::Vec3Geom as _;
        let mut points = self.ctrl.iter().filter_map(|h| h.project());
        let Some(first) = points.next() else { return 0.0 };
        points.map(|p| p.dist(first)).fold(0.0, f64::max)
    }

    /// The parameter domain `[[u₀, u₁], [v₀, v₁]]`.
    pub fn domain(&self) -> [[f64; 2]; 2] {
        let d = |k: usize| {
            let (p, n, kn) = (self.degree[k], self.count[k], &self.knots[k]);
            [kn.get(p).copied().unwrap_or(0.0), kn.get(n).copied().unwrap_or(0.0)]
        };
        [d(0), d(1)]
    }

    /// The point at `(u, v)`, which must lie in the domain.
    pub fn eval(&self, u: f64, v: f64) -> SplineResult<Vec3> {
        crate::tensor::point(self.degree, &self.knots, self.count, &self.ctrl, [u, v], |h| [h.x, h.y, h.z, h.w])
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .ok_or_else(|| SplineError::Invalid(format!("the surface cannot be evaluated at ({u}, {v})")))
    }

    /// The surface's area seen along the unit vector `normal` (what faces away counts against what
    /// faces it), and the least and the greatest area it covers there per unit of the parameters.
    /// Those two have opposite signs where the surface folds back over itself, seen that way.
    /// Sampled at five points each way of every knot span, its ends included, so a fold between
    /// them can be missed; `None` where it can't be evaluated.
    pub fn seen_along(&self, normal: Vec3) -> Option<(f64, [f64; 2])> {
        use cad_geom::vec_geom::Vec3Geom as _;
        // Boole's rule over a span: exact for polynomials of degree 5.
        const NODES: [(f64, f64); 5] = [(0.0, 7.0 / 90.0), (0.25, 32.0 / 90.0), (0.5, 12.0 / 90.0), (0.75, 32.0 / 90.0), (1.0, 7.0 / 90.0)];
        let nodes = |[lo, hi]: [f64; 2], knots: &[f64]| -> Vec<(f64, f64)> {
            let mut breaks: Vec<f64> = knots.iter().copied().filter(|t| (lo..=hi).contains(t)).collect();
            breaks.dedup();
            let spans = breaks.windows(2).filter_map(|w| if let [a, b] = w { Some((*a, *b)) } else { None });
            spans.flat_map(|(a, b)| NODES.map(|(x, w)| ((a + (b - a) * x).clamp(a, b), w * (b - a)))).collect()
        };
        let ([du, dv], [ku, kv]) = (self.domain(), &self.knots);
        let (us, vs) = (nodes(du, ku), nodes(dv, kv));
        let (mut area, mut least, mut greatest) = (0.0, f64::INFINITY, f64::NEG_INFINITY);
        for &(v, wv) in &vs {
            for &(u, wu) in &us {
                let (_, su, sv) = self.derivs([u, v])?;
                let facing = su.cross(sv).dot(normal);
                if !facing.is_finite() {
                    return None;
                }
                area += facing * wu * wv;
                least = facing.min(least);
                greatest = facing.max(greatest);
            }
        }
        Some((area, [least, greatest]))
    }

    /// The widest gap between this surface along the straight parameter line `line` and `other`
    /// along `other_line`, at `steps + 1` even steps of both from end to end: 0 where two patches
    /// share a seam. It samples, so it is not a bound.
    pub fn widest_gap_along(&self, line: [[f64; 2]; 2], other: &NurbsSurface, other_line: [[f64; 2]; 2], steps: u32) -> SplineResult<f64> {
        use cad_geom::vec_geom::Vec3Geom as _;
        let at = |[a, b]: [[f64; 2]; 2], t: f64| [a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t];
        let mut widest = 0.0_f64;
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps.max(1));
            let ([u, v], [s, w]) = (at(line, t), at(other_line, t));
            let gap = self.eval(u, v)?.dist(other.eval(s, w)?);
            if !gap.is_finite() {
                return invalid("the gap between two surfaces is not a finite number");
            }
            widest = widest.max(gap);
        }
        Ok(widest)
    }

    /// An exact rational isoparametric curve segment. `dir` is its varying
    /// parameter; the other parameter is fixed. The returned ends are clamped.
    pub fn iso_curve_segment(&self, dir: Dir, fixed: f64, range: [f64; 2]) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
        let along = dir.pick(0, 1);
        let across = 1 - along;
        let p = self.degree[across];
        let knots = &self.knots[across];
        let span =
            find_span(knots, p, self.count[across], fixed).ok_or_else(|| SplineError::Invalid("isocurve parameter is outside the surface".into()))?;
        let [low, high] = self.domain()[across];
        let fixed = fixed.clamp(low, high);
        let side = if fixed == high { Side::Left } else { Side::Right };
        let basis: Vec<_> = (span - p..=span).map(|i| knots.get(i..i + p + 2).map_or(0.0, |k| local_basis(k, fixed, side, 0)[0])).collect();
        let mut ctrl = Vec::with_capacity(self.count[along]);
        for i in 0..self.count[along] {
            let mut point = HPoint::ZERO;
            for (j, weight) in basis.iter().enumerate() {
                let k = span - p + j;
                point += if along == 0 { self.point(i, k) } else { self.point(k, i) } * *weight;
            }
            ctrl.push(point);
        }
        restrict_row(self.degree[along], &self.knots[along], &ctrl, range)
    }

    /// The same surface with the knot `x` inserted once in direction `dir` ([`Dir::S`] = u).
    pub fn insert_knot(&self, dir: Dir, x: f64) -> SplineResult<NurbsSurface> {
        let d = dir.pick(0, 1);
        let (p, kn) = (self.degree[d], &self.knots[d]);
        let [nu, nv] = self.count;
        let (lines, len) = if d == 0 { (nv, nu) } else { (nu, nv) };
        let at = |line: usize, k: usize| if d == 0 { self.point(k, line) } else { self.point(line, k) };
        let mut new_knots = Vec::new();
        let mut rows: Vec<Vec<HPoint>> = Vec::with_capacity(lines);
        for line in 0..lines {
            let row: Vec<HPoint> = (0..len).map(|k| at(line, k)).collect();
            let (nk, nr) = insert_knot(p, kn, &row, x)?;
            new_knots = nk;
            rows.push(nr);
        }
        let mut knots = self.knots.clone();
        knots[d] = new_knots;
        let new_len = len + 1;
        let mut ctrl = Vec::with_capacity(lines * new_len);
        if d == 0 {
            for row in &rows {
                ctrl.extend_from_slice(row);
            }
        } else {
            for j in 0..new_len {
                for row in &rows {
                    ctrl.push(row.get(j).copied().unwrap_or(HPoint::ZERO));
                }
            }
        }
        NurbsSurface::from_homogeneous(self.degree, knots, ctrl)
    }

    /// Whether the control net doubles back on itself ([`crate::form_fill::net_doubles_back`]).
    pub fn doubles_back(&self) -> bool {
        let net: Vec<[f64; 3]> = self.ctrl.iter().filter_map(|h| h.project()).map(|p| [p.x, p.y, p.z]).collect();
        net.len() == self.ctrl.len() && crate::form_fill::net_doubles_back(&net, self.count[0])
    }

    /// The sharpest curvature (one over the least radius) of the surface at the middles and near the
    /// ends of its spans; where it has no normal it has none.
    pub fn sharpest_curvature(&self) -> f64 {
        use cad_geom::vec_geom::Vec3Geom as _;
        let eval = nurbs_surface(self);
        let domain = self.domain();
        let at = |d: usize| -> Vec<f64> {
            let [low, high] = domain[d];
            let inside = |w: &&[f64]| w[0] < w[1] && w[0] >= low && w[1] <= high;
            self.knots[d].windows(2).filter(inside).flat_map(|w| [0.05, 0.5, 0.95].map(|x| w[0] + x * (w[1] - w[0]))).collect()
        };
        let (us, vs) = (at(0), at(1));
        let sharpest = |u: f64, v: f64| -> Option<f64> {
            let jet = eval.jet(u, v)?;
            let a = jet.du.normalized()?;
            let b = jet.normal()?.cross(a);
            let (aa, ab, bb) = (jet.curvature(a, a)?, jet.curvature(a, b)?, jet.curvature(b, b)?);
            // The larger principal curvature: the mean one and the half difference about it.
            Some(0.5 * (aa + bb).abs() + (0.25 * (aa - bb) * (aa - bb) + ab * ab).sqrt())
        };
        us.iter().flat_map(|u| vs.iter().map(move |v| (*u, *v))).filter_map(|(u, v)| sharpest(u, v)).fold(0.0, f64::max)
    }

    /// The same surface on a net that doesn't double back, where halving its spans (exact knot
    /// insertion, at most [`GENTLER_ROUNDS`] times) gives one: a steep smooth bump on few control
    /// points turns the net at its top by nearly half a turn, and less on the finer nets, which
    /// lie closer to the surface. A net that doubles back for a fold of the surface keeps doing
    /// so, and the surface is then returned as it is.
    pub fn with_a_gentle_net(self) -> SplineResult<NurbsSurface> {
        let mut finer = self.clone();
        for _ in 0..GENTLER_ROUNDS {
            if !finer.doubles_back() {
                return Ok(finer);
            }
            for dir in [Dir::S, Dir::T] {
                let knots = &finer.knots[dir.pick(0, 1)];
                let [low, high] = finer.domain()[dir.pick(0, 1)];
                let middles: Vec<f64> = knots.windows(2).filter(|w| w[0] < w[1] && w[0] >= low && w[1] <= high).map(|w| 0.5 * (w[0] + w[1])).collect();
                for x in middles {
                    finer = finer.insert_knot(dir, x)?;
                }
            }
        }
        Ok(if finer.doubles_back() { self } else { finer })
    }

    /// Restrict a tensor rectangle to a unit chart. Its corners are ordered
    /// origin, U end, opposite, V end, allowing axis swaps and reversals.
    /// Knot insertion in homogeneous coordinates preserves the rational skin.
    pub fn restricted_chart(&self, corners: [[f64; 2]; 4]) -> SplineResult<Self> {
        let [origin, u, opposite, v] = corners;
        let varying = usize::from(u[0] == origin[0]);
        let other = 1 - varying;
        if corners.iter().flatten().any(|x| !x.is_finite())
            || u[varying] == origin[varying]
            || u[other] != origin[other]
            || v[varying] != origin[varying]
            || v[other] == origin[other]
            || opposite[varying] != u[varying]
            || opposite[other] != v[other]
        {
            return invalid("tensor restriction needs four ordered rectangle corners");
        }
        let ranges = std::array::from_fn::<_, 2, _>(|axis| [origin[axis].min(opposite[axis]), origin[axis].max(opposite[axis])]);
        let mut surface = self.clone();
        for (axis, range) in ranges.into_iter().enumerate() {
            let [nu, nv] = surface.count;
            let (lines, len) = if axis == 0 { (nv, nu) } else { (nu, nv) };
            let mut knots = Vec::new();
            let mut rows = Vec::with_capacity(lines);
            for line in 0..lines {
                let row: Vec<_> = (0..len).map(|i| if axis == 0 { surface.point(i, line) } else { surface.point(line, i) }).collect();
                let (restricted_knots, row) = restrict_row(surface.degree[axis], &surface.knots[axis], &row, range)?;
                knots = restricted_knots;
                rows.push(row);
            }
            let width = rows.first().map_or(0, Vec::len);
            if lines.checked_mul(width).is_none_or(|count| count > MAX_SURFACE_POINTS) {
                return Err(SplineError::TooLarge("restricted tensor control budget exceeded".into()));
            }
            let ctrl = if axis == 0 {
                rows.into_iter().flatten().collect()
            } else {
                let mut ctrl = Vec::with_capacity(lines * width);
                for j in 0..width {
                    for row in &rows {
                        ctrl.push(*row.get(j).ok_or_else(|| SplineError::Invalid("incomplete restricted control row".into()))?);
                    }
                }
                ctrl
            };
            let mut all = surface.knots;
            all[axis] = knots;
            surface = Self::from_homogeneous(surface.degree, all, ctrl)?;
        }
        let axes = [varying, other];
        let reversed = [u[varying] < origin[varying], v[other] < origin[other]];
        let degree = axes.map(|axis| surface.degree[axis]);
        let count = axes.map(|axis| surface.count[axis]);
        let knots = std::array::from_fn(|d| {
            let axis = axes[d];
            let [low, high] = ranges[axis];
            let length = high - low;
            if reversed[d] {
                surface.knots[axis].iter().rev().map(|&k| (high - k) / length).collect()
            } else {
                surface.knots[axis].iter().map(|&k| (k - low) / length).collect()
            }
        });
        let mut ctrl = Vec::with_capacity(count[0] * count[1]);
        for j in 0..count[1] {
            for i in 0..count[0] {
                let mut at = [0; 2];
                for (d, index) in [i, j].into_iter().enumerate() {
                    at[axes[d]] = if reversed[d] { count[d] - 1 - index } else { index };
                }
                ctrl.push(surface.point(at[0], at[1]));
            }
        }
        Self::from_homogeneous(degree, knots, ctrl)
    }

    /// The same surface on the same domain with clamped knot vectors (`p+1` equal knots at
    /// each end, so the boundary curves are given by the boundary rows of control points): each
    /// row of control points clamped in turn ([`clamp_row`]).
    pub fn clamped(&self) -> SplineResult<NurbsSurface> {
        let mut s = self.clone();
        for d in 0..2 {
            let p = s.degree[d];
            let [nu, nv] = s.count;
            let (lines, len) = if d == 0 { (nv, nu) } else { (nu, nv) };
            let mut knots = Vec::new();
            let mut rows = Vec::with_capacity(lines);
            for line in 0..lines {
                let row: Vec<HPoint> = (0..len).map(|k| if d == 0 { s.point(k, line) } else { s.point(line, k) }).collect();
                let (k, r) = clamp_row(p, &s.knots[d], &row)?;
                knots = k;
                rows.push(r);
            }
            let new_len = rows.first().map_or(0, Vec::len);
            let mut ctrl = Vec::with_capacity(lines * new_len);
            if d == 0 {
                rows.iter().for_each(|r| ctrl.extend_from_slice(r));
            } else {
                for j in 0..new_len {
                    ctrl.extend(rows.iter().map(|r| r.get(j).copied().unwrap_or(HPoint::ZERO)));
                }
            }
            let mut all = s.knots.clone();
            all[d] = knots;
            s = NurbsSurface::from_homogeneous(s.degree, all, ctrl)?;
        }
        Ok(s)
    }
}

fn restrict_row(p: usize, knots: &[f64], ctrl: &[HPoint], range: [f64; 2]) -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
    let row: Vec<[f64; 4]> = ctrl.iter().map(|c| [c.x, c.y, c.z, c.w]).collect();
    let (knots, row) = crate::parameter_line::restrict_row(p, knots, &row, range).map_err(|e| SplineError::Invalid(e.to_string()))?;
    Ok((knots, row.into_iter().map(|[x, y, z, w]| HPoint { x, y, z, w }).collect()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cad_geom::vec_geom::Vec3Geom as _;

    /// Two planes through the x axis, one of them leaning by 3 in 5 (sine 0.6), at any speed; in
    /// one plane there is no turn, and a side whose derivatives run along one line has no normal.
    #[test]
    fn a_joint_turns_by_the_sine_between_its_tangent_planes() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let flat = [x, Vec3::new(0.0, 1.0, 0.0)];
        let lean = [x * 7.0, Vec3::new(0.0, 8.0, 6.0)];
        assert!((joint_turn(flat, lean).unwrap() - 0.6).abs() < 1e-15);
        assert_eq!(joint_turn(flat, [x * 3.0, Vec3::new(2.0, 5.0, 0.0)]), Some(0.0));
        assert_eq!(joint_turn(flat, [x, x * 2.0]), None);
    }

    /// A quarter of a cylinder of radius 4 bends by 1/4 about its axis and not along it; the
    /// paraboloid `z = x^2 + y^2 / 4` most at its lowest point, the middle of its one span: by 2.
    #[test]
    fn the_sharpest_curvature_is_the_larger_principal_one() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [(4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let points: Vec<Vec3> = [0.0, 7.0].iter().flat_map(|z| arc.map(|(x, y)| Vec3::new(x, y, *z))).collect();
        let quarter = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let weights = [1.0, half, 1.0, 1.0, half, 1.0];
        let cylinder = NurbsSurface::new([2, 1], [quarter.clone(), vec![0.0, 0.0, 1.0, 1.0]], &points, &weights).unwrap();
        assert!((cylinder.sharpest_curvature() - 0.25).abs() < 1e-12, "{}", cylinder.sharpest_curvature());
        // x and y from -1 to 1: the net's heights are 1, -1, 1 for a square.
        let square = [1.0, -1.0, 1.0];
        let points: Vec<Vec3> = (0..9)
            .map(|i| Vec3::new((i % 3) as f64 - 1.0, (i / 3) as f64 - 1.0, square[i % 3] + 0.25 * square[i / 3]))
            .collect();
        let bowl = NurbsSurface::new([2, 2], [quarter.clone(), quarter], &points, &[1.0; 9]).unwrap();
        assert!((bowl.sharpest_curvature() - 2.0).abs() < 1e-12, "{}", bowl.sharpest_curvature());
    }

    /// A cubic net of 5 by 5 points a unit apart, its middle one raised by 60: the lines through
    /// it turn there by `180 - 2 atan(1 / 60)` = 178.1 degrees, though the surface is a height
    /// over the plane and never folds. The finer net is the same surface. A flat net is kept.
    #[test]
    fn a_steep_bump_gets_a_net_that_does_not_double_back() {
        let bump = |height: f64| {
            let points: Vec<Vec3> = (0..25)
                .map(|i| {
                    let (x, y) = (f64::from(i % 5), f64::from(i / 5));
                    if i == 12 { Vec3::new(x, y, height) } else { Vec3::new(x, y, 0.0) }
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
            NurbsSurface::new([3, 3], [knots.clone(), knots], &points, &[1.0; 25]).unwrap()
        };
        let steep = bump(60.0);
        assert!(steep.doubles_back());
        let fine = steep.clone().with_a_gentle_net().unwrap();
        assert!(!fine.doubles_back() && fine.count()[0] > 5);
        for i in 0..=20 {
            for j in 0..=20 {
                let (u, v) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                assert!(steep.eval(u, v).unwrap().dist(fine.eval(u, v).unwrap()) < 1e-12);
            }
        }
        let flat = bump(0.0);
        assert_eq!(flat.clone().with_a_gentle_net().unwrap(), flat);
    }

    /// A small deterministic generator for test data.
    pub(crate) struct Lcg(pub(crate) u64);
    impl Lcg {
        pub(crate) fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    const KNOTS: [f64; 12] = [0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.5, 0.9, 1.0, 1.0, 1.0, 1.0];

    fn samples() -> Vec<f64> {
        (0..=200).map(|k| k as f64 / 200.0).collect()
    }

    /// #38273: the bilinear patch on (0, 0), (40, 0), (12, 12), (0, 40), which folds over itself at
    /// (12, 12): seen from above, its area is the loop's 480 (the fold counts against it), and the
    /// area it covers per unit there is the cross product of the sides at that corner,
    /// (12, -28) x (-28, 12) = -640; at (0, 0) it is 1600. Seen from below all signs turn. With
    /// (30, 30) for the corner nothing faces away.
    #[test]
    fn a_patch_seen_from_above_says_where_it_folds() {
        let up = Vec3 { x: 0.0, y: 0.0, z: 1.0 };
        let down = Vec3 { x: 0.0, y: 0.0, z: -1.0 };
        let ends = || vec![0.0, 0.0, 1.0, 1.0];
        let patch = |k: f64| {
            let net = [[0.0, 0.0], [40.0, 0.0], [0.0, 40.0], [k, k]].map(|[x, y]| Vec3 { x, y, z: 2.0 });
            NurbsSurface::new([1, 1], [ends(), ends()], &net, &[1.0; 4]).unwrap()
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9 * b.abs();
        let (area, [least, greatest]) = patch(12.0).seen_along(up).unwrap();
        assert!(near(area, 480.0) && near(least, -640.0) && near(greatest, 1600.0), "{area} {least} {greatest}");
        let (area, [least, greatest]) = patch(12.0).seen_along(down).unwrap();
        assert!(near(area, -480.0) && near(least, -1600.0) && near(greatest, 640.0), "{area} {least} {greatest}");
        let (area, [least, _]) = patch(30.0).seen_along(up).unwrap();
        assert!(near(area, 1200.0) && least > 0.0, "{area} {least}");
    }

    /// A square tube 6 × 8 across and 24 long, closed on a seam along z: its four corners lie on
    /// the seam and say only that it is 24 long, but the control point across the square's
    /// diagonal at the far end is `√(6² + 8² + 24²) = 26` from the first. Weights move no control
    /// point: with the homogeneous points scaled by them, the reach is the same. A surface shrunk
    /// to a point reaches 0.
    #[test]
    fn a_surfaces_reach_is_the_farthest_control_point_from_its_first() {
        let ring = [(1.0, 2.0), (7.0, 2.0), (7.0, 10.0), (1.0, 10.0), (1.0, 2.0)];
        let points: Vec<Vec3> = [3.0, 27.0].iter().flat_map(|&z| ring.iter().map(move |&(x, y)| Vec3::new(x, y, z))).collect();
        let knots = [vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0], vec![0.0, 0.0, 1.0, 1.0]];
        for weights in [[1.0; 10], [1.0, 2.0, 0.5, 4.0, 1.0, 0.25, 1.0, 2.0, 8.0, 1.0]] {
            let tube = NurbsSurface::new([1, 1], knots.clone(), &points, &weights).unwrap();
            assert!((tube.reach() - 26.0).abs() < 1e-12, "{}", tube.reach());
        }
        let point = NurbsSurface::new([1, 1], knots, &[Vec3::new(5.0, 5.0, 5.0); 10], &[1.0; 10]).unwrap();
        assert_eq!(point.reach(), 0.0);
    }

    #[test]
    fn basis_partition_of_unity_non_negative_compact_support() {
        let p = 3;
        let n = KNOTS.len() - p - 1;
        for u in samples() {
            let side = if u >= 1.0 { Side::Left } else { Side::Right };
            let mut sum = 0.0;
            for i in 0..n {
                let local = &KNOTS[i..i + p + 2];
                let b = local_basis(local, u, side, 0)[0];
                assert!(b >= -1e-15, "N{i}({u}) = {b}");
                if u < local[0] || u > local[p + 1] {
                    assert_eq!(b, 0.0, "N{i} is not zero outside its support at {u}");
                }
                sum += b;
            }
            assert!((sum - 1.0).abs() < 1e-14, "Σ N({u}) = {sum}");
        }
    }

    #[test]
    fn basis_derivatives_match_finite_differences() {
        let p = 3;
        let h = 1e-6;
        let mut worst = 0.0f64;
        for i in 0..KNOTS.len() - p - 1 {
            let local = &KNOTS[i..i + p + 2];
            for u in samples() {
                if KNOTS.iter().any(|k| (k - u).abs() < 2.0 * h) {
                    continue;
                }
                let d = local_basis(local, u, Side::Right, 2);
                let f = |x: f64| local_basis(local, x, Side::Right, 0)[0];
                let fd1 = (f(u + h) - f(u - h)) / (2.0 * h);
                let df = |x: f64| local_basis(local, x, Side::Right, 1)[1];
                let fd2 = (df(u + h) - df(u - h)) / (2.0 * h);
                worst = worst.max((d[1] - fd1).abs()).max((d[2] - fd2).abs() / 100.0);
            }
        }
        assert!(worst < 1e-5, "derivative error {worst}");
    }

    /// A cubic with as many knots as a spline may have, its control points at y 1 up to its middle
    /// and at y -1 past it, over [0, 1]. A stretch from inside one half to inside the other cannot
    /// take the knots its two cuts add to the whole curve's, but it strays by 1 from the axis and
    /// is told so; within 1.5 of the axis everywhere, it does not stray by that. The whole curve,
    /// clamped already, is cut nowhere.
    #[test]
    fn a_stretch_of_a_spline_at_the_knot_limit_is_still_judged() {
        let n = MAX_KNOTS - 4;
        let spans = (n - 3) as f64;
        let mut knots = vec![0.0; 3];
        knots.extend((0..=n - 3).map(|i| i as f64 / spans));
        knots.extend([1.0; 3]);
        assert_eq!(knots.len(), MAX_KNOTS);
        let at = |x: f64, y: f64| Vec3 { x, y, z: 0.0 };
        let ctrl: Vec<HPoint> = (0..n)
            .map(|i| HPoint::weighted(at(i as f64 / (n - 1) as f64, if i < n / 2 { 1.0 } else { -1.0 }), 1.0))
            .collect();
        assert!(segment(3, &knots, &ctrl, 0.3, 0.7).is_err());
        for range in [[0.3, 0.7], [0.0, 1.0]] {
            let ends = [at(range[0], 0.0), at(range[1], 0.0)];
            assert!(strays(&knots, &ctrl, range, ends, 0.5), "{range:?}");
            assert!(!strays(&knots, &ctrl, range, ends, 1.5), "{range:?}");
        }
    }

    #[test]
    fn span_search_finds_the_last_non_empty_span_at_or_before_u() {
        let p = 3;
        let knots = [0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.5, 0.9, 0.9, 0.9, 1.0, 1.0, 1.0, 1.0];
        let n = knots.len() - p - 1;
        for k in 0..=1000 {
            let u = k as f64 / 1000.0;
            // The plain search: the last span [knots[i], knots[i+1]) with knots[i] ≤ u.
            let want = (p..n).filter(|&i| knots[i] <= u && knots[i] < knots[i + 1]).max().unwrap();
            assert_eq!(find_span(&knots, p, n, u), Some(want), "u = {u}");
        }
        assert_eq!(find_span(&knots, p, n, 1.5), None);
        assert_eq!(find_span(&knots, p, n, f64::NAN), None);
    }

    #[test]
    fn a_parameter_a_rounding_past_the_domain_end_is_the_end() {
        // Poppy Humanoid's interval: the last even step, t0 + (t1 − t0)·1, rounds one ulp past t1.
        let (t0, t1) = (0.013209624271103393f64, 1.2985843833752286f64);
        let past = t0 + (t1 - t0) * 1.0;
        assert!(past > t1);
        let knots = [t0, t0, t0, t1, t1, t1];
        assert_eq!(find_span(&knots, 2, 3, past), find_span(&knots, 2, 3, t1));
        assert_eq!(find_span(&knots, 2, 3, t0 - f64::EPSILON), find_span(&knots, 2, 3, t0));
        // A parameter outside the domain by more than rounding is still none.
        assert_eq!(find_span(&knots, 2, 3, t1 + 1e-9), None);
    }

    #[test]
    fn a_domain_whose_ends_cross_by_rounding_has_a_span_and_does_not_panic() {
        // knots[p] one ulp above knots[n]: the domain's ends cross by less than the rounding
        // allowed, which `f64::clamp` (min above max) used to panic on. The kernel's search,
        // which geom now calls, clamps with max/min and answers.
        let knots = [0.0, 1.0 + f64::EPSILON, 1.0, 2.0];
        assert_eq!(find_span(&knots, 1, 2, 1.0), Some(1));
    }

    /// A segment reads only the knots of the spans it cuts (and p past each end): a bad knot
    /// there is refused, one far from the cut is not read. So cutting a curve into its spans
    /// costs the same per cut however long the curve is.
    #[test]
    fn a_segment_checks_the_knots_it_cuts() {
        let p = 3;
        let mut knots = vec![0.0; p + 1];
        knots.extend((1..40).map(|i| f64::from(i) / 40.0));
        knots.extend([1.0; 4]);
        let ctrl: Vec<HPoint> = (0..knots.len() - p - 1).map(|i| HPoint::weighted(Vec3::new(i as f64, 0.0, 0.0), 1.0)).collect();
        let (a, b) = (0.1 + 0.01, 0.2 - 0.01);
        let mut far = knots.clone();
        far[30] = 0.71; // out of order, far from [a, b]
        assert!(segment(p, &far, &ctrl, a, b).is_ok());
        let mut near = knots.clone();
        near[6] = 0.12; // out of order, inside the cut
        assert!(segment(p, &near, &ctrl, a, b).is_err());
        // Also when the cut needs no insertion (both ends already have multiplicity p).
        assert!(segment(p, &near, &ctrl, 0.0, 1.0).is_err());
    }

    fn curve(p: usize, knots: &[f64], ctrl: &[HPoint], u: f64) -> Vec3 {
        let n = ctrl.len();
        let side = if u >= knots[n] { Side::Left } else { Side::Right };
        let mut acc = HPoint::ZERO;
        for (i, c) in ctrl.iter().enumerate() {
            acc += *c * local_basis(&knots[i..i + p + 2], u, side, 0)[0];
        }
        acc.project().unwrap()
    }

    #[test]
    fn arbitrary_parameter_lines_retain_rational_surface_positions_in_both_directions() {
        let surface = random_surface(117, KNOTS.to_vec(), KNOTS.to_vec(), [3, 3]);
        for (a, b) in [
            ([0.0, 0.0], [1.0, 1.0]),
            ([0.0, 4e-14], [1.0, 1.0 - 4e-14]),
            ([0.0, 0.0], [1.0, 1.0 - 4e-13]),
            ([0.11, 0.17], [0.93, 0.81]),
            ([0.9, 0.13], [0.07, 0.87]),
            ([0.7, 1.0], [0.7, 0.0]),
            ([1.0, 0.2], [0.0, 0.2]),
        ] {
            for (a, b) in [(a, b), (b, a)] {
                let (knots, ctrl) = surface.parameter_line(a, b).unwrap();
                let degree = knots.len() - ctrl.len() - 1;
                for i in 0..=100 {
                    let t = i as f64 / 100.0;
                    let want = surface.eval(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t).unwrap();
                    assert!(curve(degree, &knots, &ctrl, t).dist(want) < 1e-9, "{a:?}->{b:?}, {t}");
                }
            }
        }
        for (a, b) in [([0.5, 0.5], [0.5, 0.5]), ([f64::NAN, 0.0], [1.0, 1.0]), ([-0.1, 0.0], [1.0, 1.0])] {
            assert!(surface.parameter_line(a, b).is_err());
        }
    }
    #[test]
    fn parameter_line_budget_accounts_for_the_varying_directions() {
        let surface = random_surface(117, KNOTS.to_vec(), KNOTS.to_vec(), [3, 3]);
        for (a, b) in [([0.0, 0.27], [1.0, 0.27]), ([1.0, 0.27], [0.0, 0.27])] {
            let mut remaining = 700;
            let expected = surface.parameter_line(a, b).unwrap();
            assert_eq!(surface.parameter_line_bounded(a, b, &mut remaining).unwrap(), expected);
            assert!((0..700).contains(&remaining));
            assert!(surface.parameter_line_bounded(a, b, &mut 1).is_err());
        }
        assert!(surface.parameter_line_bounded([0.0, 0.0], [1.0, 1.0], &mut 700).is_err());
    }
    #[test]
    fn parameter_line_keeps_distinct_coordinates_in_a_tiny_knot_domain() {
        let width = 1e-15;
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X + Vec3::Y];
        let surface = NurbsSurface::new([1, 1], [vec![0.0, 0.0, width, width], vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 4]).unwrap();
        let (a, b) = ([width / 4.0, 0.1], [3.0 * width / 4.0, 0.9]);
        let (_, ctrl) = surface.parameter_line(a, b).unwrap();
        assert!(ctrl.first().unwrap().project().unwrap().dist(Vec3::new(0.25, 0.1, 0.0)) < 1e-14);
        assert!(ctrl.last().unwrap().project().unwrap().dist(Vec3::new(0.75, 0.9, 0.0)) < 1e-14);
        assert_eq!(surface.eval(solidcore_numerics::next_up(width), solidcore_numerics::next_up(1.0_f64)).unwrap(), points[3]);
    }
    #[test]
    fn a_translated_parameter_line_refuses_a_discontinuous_knot() {
        let points: Vec<_> = [0.0, 1.0].into_iter().flat_map(|y| [0.0, 1.0, 1.125, 2.0].map(|x| Vec3::new(1e9 + x, y, 0.0))).collect();
        let surface = NurbsSurface::new([1, 1], [vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 8]).unwrap();
        assert!(
            matches!(surface.parameter_line([0.0, 0.0], [1.0, 1.0]), Err(SplineError::Unsupported(message)) if message.contains("discontinuous"))
        );
    }
    #[test]
    fn a_parameter_line_refuses_a_small_nonzero_jump_between_independent_pieces() {
        let points: Vec<_> = [0.0, 1.0].into_iter().flat_map(|y| [0.0, 1.0, 1.0 + 5e-10, 2.0].map(|x| Vec3::new(x, y, 0.0))).collect();
        let surface = NurbsSurface::new([1, 1], [vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 8]).unwrap();
        for (a, b) in [([0.0, 0.5], [1.0, 0.5]), ([1.0, 0.5], [0.0, 0.5])] {
            assert!(matches!(surface.parameter_line(a, b), Err(SplineError::Unsupported(message)) if message.contains("discontinuous")));
        }
    }
    #[test]
    fn restricted_tensor_charts_keep_rational_positions_and_two_derivatives_through_rotations() {
        let points: Vec<_> = (0..5)
            .flat_map(|v| {
                (0..4).map(move |u| {
                    let (u, v) = (f64::from(u), f64::from(v));
                    Vec3::new(u + 0.04 * v * v, v, 0.1 * u * u - 0.05 * v * v + 0.02 * u * v)
                })
            })
            .collect();
        let weights: Vec<_> = (0..20).map(|i| 1.0 + f64::from((i * 3) % 7) * 0.13).collect();
        let source = NurbsSurface::new(
            [2, 3],
            [vec![0.0, 0.0, 0.0, 0.375, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 0.0, 0.625, 1.0, 1.0, 1.0, 1.0]],
            &points,
            &weights,
        )
        .unwrap();
        let original = nurbs_surface(&source);
        let rectangle = [[0.125, 0.25], [0.875, 0.25], [0.875, 0.75], [0.125, 0.75]];
        for rotation in 0..4 {
            let chart = std::array::from_fn(|i| rectangle[(rotation + i) % 4]);
            let child = source.restricted_chart(chart).unwrap();
            assert_eq!(child.domain(), [[0.0, 1.0], [0.0, 1.0]]);
            let child = nurbs_surface(&child);
            let u = std::array::from_fn::<_, 2, _>(|axis| chart[1][axis] - chart[0][axis]);
            let v = std::array::from_fn::<_, 2, _>(|axis| chart[3][axis] - chart[0][axis]);
            for (a, b) in [(0.02, 0.03), (0.3, 0.65), (0.5, 0.52), (0.98, 0.91)] {
                let uv = std::array::from_fn::<_, 2, _>(|axis| chart[0][axis] + a * u[axis] + b * v[axis]);
                let before = original.jet(uv[0], uv[1]).unwrap();
                let after = child.jet(a, b).unwrap();
                let first = |d: [f64; 2]| before.du * d[0] + before.dv * d[1];
                let second =
                    |a: [f64; 2], b: [f64; 2]| before.duu * (a[0] * b[0]) + before.duv * (a[0] * b[1] + a[1] * b[0]) + before.dvv * (a[1] * b[1]);
                assert!(before.point.dist(after.point) < 1e-12);
                assert!(after.du.dist(first(u)) < 1e-11 && after.dv.dist(first(v)) < 1e-11);
                assert!(after.duu.dist(second(u, u)) < 1e-10 && after.duv.dist(second(u, v)) < 1e-10 && after.dvv.dist(second(v, v)) < 1e-10);
            }
        }
        let mut invalid = rectangle;
        invalid[2][0] = 0.9;
        assert!(source.restricted_chart(invalid).is_err());
    }

    #[test]
    fn trimmed_isocurves_retain_rational_surface_positions() {
        let surface = random_surface(91, KNOTS.to_vec(), KNOTS.to_vec(), [3, 3]);
        for dir in [Dir::S, Dir::T] {
            for fixed in [0.0, 0.17, 0.5, 1.0] {
                for range in [[0.0, 1.0], [0.125, 0.7], [0.3, 0.9]] {
                    let (knots, ctrl) = surface.iso_curve_segment(dir, fixed, range).unwrap();
                    assert!(knots[..4].iter().all(|&k| k == range[0]));
                    assert!(knots[knots.len() - 4..].iter().all(|&k| k == range[1]));
                    for i in 0..=20 {
                        let t = if i == 20 { range[1] } else { range[0] + (range[1] - range[0]) * i as f64 / 20.0 };
                        let (u, v) = if dir == Dir::S { (t, fixed) } else { (fixed, t) };
                        assert!(curve(3, &knots, &ctrl, t).dist(surface.eval(u, v).unwrap()) < 1e-11);
                    }
                }
            }
        }
        for range in [[0.8, 0.2], [-0.1, 1.0], [0.0, f64::NAN]] {
            assert!(surface.iso_curve_segment(Dir::S, 0.5, range).is_err());
        }
        assert!(surface.iso_curve_segment(Dir::S, f64::INFINITY, [0.0, 1.0]).is_err());
    }

    /// T-5058: inserting every knot to a multiplicity in one pass gives exactly what one
    /// [`insert_knot`] per repeat gives, bit for bit, on clamped, open, rational and long curves,
    /// and input it cannot take in one pass (knots out of order, `us` decreasing or outside the
    /// domain) gives what the repeated insertion gives, errors too.
    #[test]
    fn insertion_to_a_multiplicity_is_repeated_boehm_insertion() {
        let repeated = |p: usize, knots: &[f64], ctrl: &[HPoint], us: &[f64], times: usize| -> SplineResult<(Vec<f64>, Vec<HPoint>)> {
            let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
            for &u in us {
                while k.iter().filter(|x| **x == u).count() < times {
                    (k, c) = insert_knot(p, &k, &c, u)?;
                }
            }
            Ok((k, c))
        };
        type Bits = Result<(Vec<u64>, Vec<u64>), SplineError>;
        fn bits(r: &SplineResult<(Vec<f64>, Vec<HPoint>)>) -> Bits {
            r.clone().map(|(k, c)| (k.iter().map(|x| x.to_bits()).collect(), c.iter().flat_map(|q| [q.x, q.y, q.z, q.w].map(f64::to_bits)).collect()))
        }
        let mut rng = Lcg(5058);
        let mut cases: Vec<(usize, Vec<f64>, Vec<HPoint>)> = Vec::new();
        for (p, n) in [(1, 6), (2, 9), (3, 12), (3, 500), (5, 40)] {
            let ctrl: Vec<HPoint> =
                (0..n).map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 50.0, 0.25 + rng.unit())).collect();
            // Clamped, with uneven interior knots, some already repeated.
            let mut interior: Vec<f64> = (0..n - p - 1).map(|_| (rng.unit() * 8.0).round() / 8.0 * 0.98 + 0.01).collect();
            interior.sort_by(f64::total_cmp);
            let mut clamped = vec![0.0; p + 1];
            clamped.extend(&interior);
            clamped.extend(vec![1.0; p + 1]);
            cases.push((p, clamped, ctrl.clone()));
            // Open and uniform: its domain ends repeat once.
            cases.push((p, (0..n + p + 1).map(|i| i as f64 * 0.5).collect(), ctrl));
        }
        for (p, knots, ctrl) in &cases {
            let (lo, hi) = (knots[*p], knots[ctrl.len()]);
            let mut domain: Vec<f64> = knots.iter().copied().filter(|x| *x >= lo && *x <= hi).collect();
            domain.dedup();
            for times in [1, *p, p + 1] {
                let want = repeated(*p, knots, ctrl, &domain, times);
                assert!(want.is_ok(), "degree {p}, {} points", ctrl.len());
                assert_eq!(bits(&insert_to_multiplicity(*p, knots, ctrl, &domain, times)), bits(&want), "degree {p}, times {times}");
            }
            // New knots between the old ones, and the domain's ends.
            let fresh = [lo, lo + (hi - lo) * 0.123, lo + (hi - lo) * 0.5, hi];
            assert_eq!(bits(&insert_to_multiplicity(*p, knots, ctrl, &fresh, *p)), bits(&repeated(*p, knots, ctrl, &fresh, *p)));
            // What one pass cannot take: decreasing, past the domain, not a number.
            for us in [vec![hi, lo], vec![lo - 1.0], vec![hi + 1e-15], vec![f64::NAN]] {
                assert_eq!(bits(&insert_to_multiplicity(*p, knots, ctrl, &us, *p)), bits(&repeated(*p, knots, ctrl, &us, *p)), "{us:?}");
            }
        }
        let (p, knots, ctrl) = &cases[2];
        let mut shuffled = knots.clone();
        shuffled.swap(5, 9);
        assert_eq!(bits(&insert_to_multiplicity(*p, &shuffled, ctrl, &[0.5], *p)), bits(&repeated(*p, &shuffled, ctrl, &[0.5], *p)));
        assert!(insert_to_multiplicity(*p, &knots[1..], ctrl, &[0.5], *p).is_err());
    }

    #[test]
    fn boehm_insertion_keeps_the_curve() {
        let p = 3;
        let mut rng = Lcg(3);
        let ctrl: Vec<HPoint> = (0..8).map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0, 0.5 + rng.unit())).collect();
        let (mut kn, mut pts) = (KNOTS.to_vec(), ctrl.clone());
        for u in [0.0, 0.1, 0.3, 0.3, 0.77, 1.0, 1.0] {
            (kn, pts) = insert_knot(p, &kn, &pts, u).unwrap();
        }
        let mut worst = 0.0f64;
        for u in samples() {
            worst = worst.max(curve(p, &KNOTS, &ctrl, u).dist(curve(p, &kn, &pts, u)));
        }
        assert!(worst < 1e-13, "deviation {worst}");
        assert!(insert_knot(p, &KNOTS, &ctrl, 1.5).is_err());
        assert!(insert_knot(p, &KNOTS, &ctrl, f64::NAN).is_err());
        // Beside a weight of 10¹², α = (1.5 − 2⁻⁵²)/1.5 is so near 1 that `1 − α` keeps a
        // quarter of the other factor wrong; from knot differences it stays on the curve.
        let ub = 1.5 - 2f64.det_powi(-52);
        let heavy = [
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(10.0, 20.0, 0.0), 1e12),
            HPoint::weighted(Vec3::new(20.0, 0.0, 0.0), 1.0),
        ];
        let open = [0.0, 0.0, 0.0, 1.5, 1.5, 1.5];
        let (kn, pts) = insert_knot(2, &open, &heavy, ub).unwrap();
        for u in [0.75, 1.4, ub, 1.5] {
            let off = curve(2, &open, &heavy, u).dist(curve(2, &kn, &pts, u));
            assert!(off < 1e-9, "{off:e} off the curve at {u}");
        }
    }

    #[test]
    fn insert_knot_rejects_domain_rounding_slack_outside_domain() {
        let p = 2;
        let ctrl3 = [
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 2.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(2.0, 0.0, 0.0), 1.0),
        ];
        let ctrl5 = [
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 1.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(2.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(3.0, 1.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(4.0, 0.0, 0.0), 1.0),
        ];
        let cases: &[(&[f64], &[HPoint])] = &[
            (&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &ctrl3),
            (&[-2.5, -2.5, -2.5, 10.0, 10.0, 10.0], &ctrl3),
            (&[-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &ctrl5),
        ];
        for &(knots, ctrl) in cases {
            let n = ctrl.len();
            let (lo, hi) = (knots[p], knots[n]);
            let slack = lo.abs().max(hi.abs()).max(1.0) * f64::EPSILON;
            for u in [lo - slack, lo - 4.0 * slack, hi + slack, hi + 4.0 * slack] {
                assert!(find_span(knots, p, n, u).is_some(), "expected {u} inside find_span slack for {knots:?}");
                assert!(insert_knot(p, knots, ctrl, u).is_err(), "insert_knot must reject {u} for {knots:?}");
                assert!(insert_to_multiplicity(p, knots, ctrl, &[u], 2).is_err(), "insert_to_multiplicity must reject {u} for {knots:?}");
                assert!(insert_to_multiplicity(p, knots, ctrl, &[u], 0).is_err(), "insert_to_multiplicity(times=0) must reject {u} for {knots:?}");
            }
            for u in [lo, hi] {
                let (nk, nq) = insert_knot(p, knots, ctrl, u).unwrap();
                check_knots(&nk).unwrap();
                assert_eq!(nq.len(), n + 1);
            }
        }
        let unclamped = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert!(insert_to_multiplicity(p, &unclamped, &ctrl5, &[0.0], 1).is_err());
        assert!(insert_to_multiplicity(p, &unclamped, &ctrl5, &[5.0], 1).is_err());
        assert!(insert_to_multiplicity(p, &unclamped, &ctrl5, &[0.0], 0).is_err());
        let s = random_surface(7, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], [2, 2]);
        assert!(s.insert_knot(Dir::S, -f64::EPSILON).is_err());
        assert!(s.insert_knot(Dir::T, 1.0 + f64::EPSILON).is_err());
        assert!(s.insert_knot(Dir::S, 0.0).is_ok());
        assert!(s.insert_knot(Dir::T, 1.0).is_ok());
    }

    pub(crate) fn random_surface(seed: u64, ku: Vec<f64>, kv: Vec<f64>, degree: [usize; 2]) -> NurbsSurface {
        let mut rng = Lcg(seed);
        let n = (ku.len() - degree[0] - 1) * (kv.len() - degree[1] - 1);
        let pts: Vec<Vec3> = (0..n).map(|_| Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0).collect();
        let w: Vec<f64> = (0..n).map(|_| 0.5 + rng.unit()).collect();
        NurbsSurface::new(degree, [ku, kv], &pts, &w).unwrap()
    }

    fn max_deviation(a: &NurbsSurface, b: &NurbsSurface) -> f64 {
        let [du, dv] = a.domain();
        let mut worst = 0.0f64;
        for i in 0..=30 {
            for j in 0..=30 {
                let u = du[0] + (du[1] - du[0]) * i as f64 / 30.0;
                let v = dv[0] + (dv[1] - dv[0]) * j as f64 / 30.0;
                worst = worst.max(a.eval(u, v).unwrap().dist(b.eval(u, v).unwrap()));
            }
        }
        worst
    }

    #[test]
    fn surface_knot_insertion_and_clamping_keep_the_surface() {
        let uniform: Vec<f64> = (0..10).map(|k| k as f64).collect();
        let s = random_surface(11, uniform.clone(), (0..9).map(|k| k as f64 * 0.5).collect(), [3, 3]);
        let r = s.insert_knot(Dir::S, 4.5).unwrap().insert_knot(Dir::T, 2.25).unwrap();
        assert!(max_deviation(&s, &r) < 1e-12);
        let c = s.clamped().unwrap();
        assert_eq!(c.domain(), s.domain());
        assert_eq!(&c.knots()[0][..4], &[3.0; 4]);
        assert_eq!(&c.knots()[1][c.knots()[1].len() - 4..], &[2.5; 4]);
        let dev = max_deviation(&s, &c);
        assert!(dev < 1e-12, "clamping moved the surface by {dev}");
        // A clamped surface interpolates its corner control points.
        let corner = c.eval(3.0, 1.5).unwrap();
        assert!(corner.dist(c.point(0, 0).project().unwrap()) < 1e-12);
    }

    #[test]
    fn the_gap_between_two_surfaces_is_measured_along_matching_parameter_lines() {
        let flat = |z: [f64; 2]| {
            let points = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| Vec3::new(x, y, if x == 0.0 { z[0] } else { z[1] }));
            NurbsSurface::new([1, 1], [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], &points, &[1.0; 4]).unwrap()
        };
        let (a, b) = (flat([0.0, 0.0]), flat([0.0, 0.5]));
        let (near, far) = ([[0.0, 0.0], [0.0, 1.0]], [[1.0, 0.0], [1.0, 1.0]]);
        let gap = |line, other| a.widest_gap_along(line, &b, other, 8).unwrap();
        // They share the edge x = 0, stand 0.5 apart at x = 1, and that edge run backwards is not
        // the same line.
        assert_eq!(gap(near, near), 0.0);
        assert_eq!(gap(far, far), 0.5);
        assert_eq!(gap(near, [near[1], near[0]]), 1.0);
        // Off the domain there is nothing to measure.
        assert!(a.widest_gap_along([[0.0, 0.0], [0.0, 2.0]], &b, near, 8).is_err());
    }

    #[test]
    fn bezier_segments_lie_on_the_curve() {
        let mut rng = Lcg(5);
        let ctrl: Vec<HPoint> = (0..4).map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), 0.0), 0.5 + rng.unit())).collect();
        let seg = bezier_segment(&ctrl, 0.2, 0.7).unwrap();
        for k in 0..=10 {
            let x = k as f64 / 10.0;
            let want = bezier_point(&ctrl, 0.2 + 0.5 * x).project().unwrap();
            assert!(bezier_point(&seg, x).project().unwrap().dist(want) < 1e-14);
        }
        assert!(bezier_segment(&ctrl, 0.7, 0.2).is_err());
    }

    #[test]
    fn hostile_spline_input_is_refused() {
        let pts = [Vec3::ZERO; 16];
        let w = [1.0; 16];
        let k = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        assert!(NurbsSurface::new([3, 3], [k.clone(), k.clone()], &pts, &w).is_ok());
        assert!(NurbsSurface::new([3, 3], [vec![0.0, f64::NAN, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], k.clone()], &pts, &w).is_err());
        assert!(NurbsSurface::new([3, 3], [k.clone(), k.clone()], &pts, &[0.0; 16]).is_err());
        assert!(NurbsSurface::new([3, 3], [k.clone(), k.clone()], &pts[..15], &w[..15]).is_err());
        assert!(NurbsSurface::new([0, 3], [k.clone(), k.clone()], &pts, &w).is_err());
        assert!(NurbsSurface::new([9, 3], [k.clone(), k.clone()], &pts, &w).is_err());
        assert!(NurbsSurface::new([3, 3], [vec![1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], k.clone()], &pts, &w).is_err());
        assert!(check_knots(&vec![0.0; MAX_KNOTS + 1]).is_err());
        let s = NurbsSurface::new([3, 3], [k.clone(), k], &pts, &w).unwrap();
        assert!(s.eval(2.0, 0.5).is_err());
        assert!(s.eval(f64::NAN, 0.5).is_err());
        assert_eq!(local_basis(&[], 0.5, Side::Right, 1), vec![0.0, 0.0]);
    }
}

/// A non-rational B-spline curve whose control points have `N` coordinates: a point in space
/// together with other values that vary along it (an intersection curve with its parameters on
/// both surfaces).
#[derive(Clone, Debug, PartialEq)]
pub struct CurveN<const N: usize> {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub ctrl: Vec<[f64; N]>,
}

impl<const N: usize> CurveN<N> {
    /// The curve of degree `degree` through `points` at the increasing parameters `params`
    /// (global interpolation, The NURBS Book A9.1: clamped, interior knots by averaging the
    /// parameters).
    pub fn interpolate(params: &[f64], points: &[[f64; N]], degree: usize) -> SplineResult<CurveN<N>> {
        let fit = crate::interpolation::curve(params, points, degree).map_err(|error| SplineError::Invalid(error.to_string()))?;
        Ok(CurveN { degree, knots: fit.knots, ctrl: fit.controls })
    }

    /// The closed curve of odd degree `degree` through `points` at `params`, back at the first
    /// point at the last parameter (one parameter more than points), its first `degree - 1`
    /// derivatives equal at its two ends: it runs on across its seam without a corner.
    pub fn interpolate_closed(params: &[f64], points: &[[f64; N]], degree: usize) -> SplineResult<CurveN<N>> {
        let fit = crate::interpolation::closed_curve(params, points, degree).map_err(|error| SplineError::Invalid(error.to_string()))?;
        Ok(CurveN { degree, knots: fit.knots, ctrl: fit.controls })
    }

    /// The point and first derivative at `t` (clamped to the curve's range).
    pub fn eval(&self, t: f64) -> Option<([f64; N], [f64; N])> {
        let (p, n) = (self.degree, self.ctrl.len());
        if n <= p || self.knots.len() != n + p + 1 || !t.is_finite() {
            return None;
        }
        if !self.knots.iter().all(|k| k.is_finite()) || self.knots.windows(2).any(|w| w[0] > w[1]) {
            return None;
        }
        self.eval_unchecked_knots(t)
    }

    /// Evaluates at `t` assuming the caller has already validated `self.knots`
    /// is finite and non-decreasing (used by `ArcLength`, which checks once upfront).
    fn eval_unchecked_knots(&self, t: f64) -> Option<([f64; N], [f64; N])> {
        let (p, n) = (self.degree, self.ctrl.len());
        if n <= p || self.knots.len() != n + p + 1 || !t.is_finite() {
            return None;
        }
        let (lo, hi) = (*self.knots.get(p)?, *self.knots.get(n)?);
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return None;
        }
        let t = t.clamp(lo, hi);
        let span = crate::span_of(&self.knots, p, n, t);
        let (k_lo, k_hi) = (*self.knots.get(span)?, *self.knots.get(span + 1)?);
        if !(t >= k_lo && t <= k_hi) {
            return None;
        }
        let b = crate::basis_ders(&self.knots, span, p, t)?;
        let (mut x, mut dx) = ([0.0; N], [0.0; N]);
        let ctrl = self.ctrl.get(span - p..=span)?;
        for ((c, n), dn) in ctrl.iter().zip(&b[0]).zip(&b[1]) {
            for ((xk, dk), ck) in x.iter_mut().zip(dx.iter_mut()).zip(c) {
                *xk += n * ck;
                *dk += dn * ck;
            }
        }
        if !x.iter().chain(&dx).all(|v| v.is_finite()) {
            return None;
        }
        Some((x, dx))
    }

    /// The speed in space (the length of the first three coordinates' derivative) at `t`.
    fn speed(&self, t: f64) -> Option<f64> {
        let (_, d) = self.eval_unchecked_knots(t)?;
        Some(d.iter().take(3).map(|x| x * x).sum::<f64>().sqrt())
    }

    /// The length in space (the first three coordinates) from `a` to `b`: 8-point Gauss–Legendre.
    fn length_between(&self, a: f64, b: f64) -> Option<f64> {
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        GAUSS_8.iter().try_fold(0.0, |sum, (x, w)| Some(sum + w * half * self.speed(mid + half * x)?))
    }
}

/// Nodes and weights of the 8-point Gauss–Legendre rule on [-1, 1].
pub const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
];

/// Pieces of each knot span that [`ArcLength`] integrates over.
const ARC_PIECES_PER_SPAN: usize = 8;

/// Length in space along a [`CurveN`] (its first three coordinates), for points evenly spaced
/// by length: each knot span split into [`ARC_PIECES_PER_SPAN`] pieces, each integrated with
/// 8-point Gauss–Legendre (a polynomial curve's speed is smooth within a span, so this is exact
/// to rounding for the cubics it is used on).
#[derive(Clone, Debug, PartialEq)]
pub struct ArcLength {
    /// Each piece's start and end parameter and the length before it.
    pieces: Vec<[f64; 3]>,
    total: f64,
}

impl ArcLength {
    /// The table of `c` (`None` for a curve that does not evaluate or has no finite length).
    pub fn of<const N: usize>(c: &CurveN<N>) -> Option<ArcLength> {
        let (p, n) = (c.degree, c.ctrl.len());
        if n <= p || c.knots.len() != n + p + 1 || n > MAX_KNOTS {
            return None;
        }
        if !c.knots.iter().all(|k| k.is_finite()) || c.knots.windows(2).any(|w| w[0] > w[1]) {
            return None;
        }
        let mut pieces = Vec::new();
        let mut total = 0.0;
        for w in c.knots.get(p..=n)?.windows(2) {
            let (a, b) = (w[0], w[1]);
            if !(b > a) {
                continue;
            }
            for i in 0..ARC_PIECES_PER_SPAN {
                let (s, e) = (a + (b - a) * i as f64 / ARC_PIECES_PER_SPAN as f64, a + (b - a) * (i + 1) as f64 / ARC_PIECES_PER_SPAN as f64);
                pieces.push([s, e, total]);
                total += c.length_between(s, e)?;
            }
        }
        (total.is_finite() && !pieces.is_empty()).then_some(ArcLength { pieces, total })
    }

    /// The whole length.
    pub fn total(&self) -> f64 {
        self.total
    }

    /// The parameter of `c` (the curve the table is of) at length `s` along it (clamped to the
    /// curve): Newton's method within the piece holding it, kept inside that piece by bisection.
    pub fn param_at<const N: usize>(&self, c: &CurveN<N>, s: f64) -> Option<f64> {
        if !s.is_finite() {
            return None;
        }
        let s = s.clamp(0.0, self.total);
        let k = self.pieces.partition_point(|q| q[2] <= s).saturating_sub(1);
        let [a, b, before] = *self.pieces.get(k)?;
        let tol = 1e-13 * (1.0 + self.total);
        let (mut lo, mut hi) = (a, b);
        let piece = self.pieces.get(k + 1).map_or(self.total, |q| q[2]) - before;
        let mut u = if piece > 0.0 { a + (b - a) * ((s - before) / piece).clamp(0.0, 1.0) } else { a };
        for _ in 0..60 {
            let f = before + c.length_between(a, u)? - s;
            if f.abs() <= tol {
                break;
            }
            if f > 0.0 {
                hi = u;
            } else {
                lo = u;
            }
            let v = c.speed(u)?;
            let next = if v > 0.0 { u - f / v } else { f64::NAN };
            u = if next.is_finite() && next > lo && next < hi { next } else { 0.5 * (lo + hi) };
        }
        Some(u)
    }
}

#[cfg(test)]
mod curve_n_tests {
    use super::*;

    #[test]
    fn interpolates_its_points_and_their_slope() {
        // A helix with a fourth coordinate rising linearly: the cubic passes through every
        // point and follows the curve between them.
        let at = |t: f64| [t.det_cos(), t.det_sin(), 0.3 * t, 2.0 * t];
        let params: Vec<f64> = (0..=24).map(|k| f64::from(k) * 0.25).collect();
        let points: Vec<[f64; 4]> = params.iter().map(|&t| at(t)).collect();
        let Ok(c) = CurveN::interpolate(&params, &points, 3) else { panic!("interpolates") };
        for (t, p) in params.iter().zip(&points) {
            let Some((q, _)) = c.eval(*t) else { panic!("evaluates") };
            assert!(q.iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-9), "{t}");
        }
        let Some((q, d)) = c.eval(2.6) else { panic!("evaluates") };
        let w = at(2.6);
        assert!(q.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-3), "{q:?} vs {w:?}");
        assert!((d[3] - 2.0).abs() < 1e-6 && (d[2] - 0.3).abs() < 1e-3, "{d:?}");
        assert!(CurveN::interpolate(&[0.0, 0.0, 1.0, 2.0], &points[..4], 3).is_err(), "repeated parameter");
    }

    #[test]
    fn cubic_nurbs_matches_the_geom_surface() {
        // Cross-check the plan evaluator (the kernel's, solidcore::eval::plan) against `bspline::NurbsSurface::eval` on a weighted patch.
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0]];
        let (nu, nv) = (5, 4);
        let mut pts = Vec::new();
        let mut wts = Vec::new();
        for j in 0..nv {
            for i in 0..nu {
                pts.push(Vec3::new(i as f64, j as f64, ((i * 7 + j * 3) % 5) as f64 * 0.3));
                wts.push(1.0 + ((i + 2 * j) % 3) as f64 * 0.25);
            }
        }
        let Ok(reference) = NurbsSurface::new([3, 2], knots.clone(), &pts, &wts) else { panic!("valid surface") };
        use cad_geom::vec_geom::Vec3Geom as _;
        let ctrl = reference.homogeneous().iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
        let s = crate::plan::EvalSurface::nurbs([3, 2], knots, [nu, nv], ctrl);
        for i in 0..=8 {
            for j in 0..=8 {
                let (u, v) = (i as f64 / 8.0, j as f64 / 4.0);
                let Ok(want) = reference.eval(u, v) else { panic!("in domain") };
                let Some((p, du, dv)) = s.derivs(u, v) else { panic!("evaluates") };
                assert!(p.dist(want) <= 1e-12, "({u}, {v}): {p:?} vs {want:?}");
                // Derivatives against central differences (one-sided at the domain ends).
                let h = 1e-6;
                let fd = |a: (f64, f64), b: (f64, f64)| {
                    let (Some(pa), Some(pb)) = (s.derivs(a.0, a.1), s.derivs(b.0, b.1)) else { panic!("evaluates") };
                    (pb.0 - pa.0) * (1.0 / (b.0 - a.0 + b.1 - a.1))
                };
                let fu = fd((u.max(h) - h, v), ((u + h).min(1.0), v));
                let fv = fd((u, v.max(h) - h), (u, (v + h).min(2.0)));
                assert!(du.dist(fu) <= 1e-4 * (1.0 + du.len()), "du at ({u}, {v}): {du:?} vs {fu:?}");
                assert!(dv.dist(fv) <= 1e-4 * (1.0 + dv.len()), "dv at ({u}, {v}): {dv:?} vs {fv:?}");
            }
        }
    }

    #[test]
    fn hostile_curve_n_and_span_of_bounds_return_none_without_panicking() {
        for knots in [
            vec![0.0, f64::NAN, 1.0, 1.0],
            vec![0.0, 0.0, f64::NAN, 1.0],
            vec![0.0, 1.0, 0.0, 1.0],
        ] {
            let c = CurveN {
                degree: 1,
                knots,
                ctrl: vec![[0.0; 3], [1.0; 3]],
            };
            assert_eq!(c.eval(0.5), None);
        }
        let nan_knots = [0.0, f64::NAN, 1.0, 1.0];
        assert_eq!(span_of(nan_knots.len(), &|i| nan_knots.get(i).copied(), 1, 2, 0.5), None);
        let slightly_inverted = [0.0, 1.0, 1.0 - f64::EPSILON, 1.0];
        assert_eq!(
            span_of(slightly_inverted.len(), &|i| slightly_inverted.get(i).copied(), 1, 2, 1.0),
            None
        );

        let interior_nan = CurveN {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, f64::NAN, 1.0, 1.0, 1.0],
            ctrl: vec![[0.0; 3]; 4],
        };
        assert_eq!(interior_nan.eval(0.5), None);
        assert_eq!(ArcLength::of(&interior_nan), None);

        let decreasing_interior = CurveN {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 0.8, 0.2, 1.0, 1.0, 1.0],
            ctrl: vec![[0.0; 3]; 5],
        };
        assert_eq!(decreasing_interior.eval(0.5), None);
        assert_eq!(ArcLength::of(&decreasing_interior), None);

        let distant_nan = CurveN {
            degree: 1,
            knots: vec![0.0, 0.0, 0.2, 0.3, 0.4, 0.5, 0.6, f64::NAN, 0.8, 0.9, 1.0, 1.0],
            ctrl: vec![[0.0; 3]; 10],
        };
        assert_eq!(distant_nan.eval(0.1), None);
        assert_eq!(ArcLength::of(&distant_nan), None);

        let distant_decreasing = CurveN {
            degree: 1,
            knots: vec![0.0, 0.0, 0.2, 0.3, 0.4, 0.5, 0.7, 0.6, 0.8, 0.9, 1.0, 1.0],
            ctrl: vec![[0.0; 3]; 10],
        };
        assert_eq!(distant_decreasing.eval(0.1), None);
        assert_eq!(ArcLength::of(&distant_decreasing), None);

        let valid = CurveN {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            ctrl: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]],
        };
        assert!(valid.eval(0.5).is_some());
        assert!(ArcLength::of(&valid).is_some());
    }
}
