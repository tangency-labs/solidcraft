//! Exact interval extraction and control-budget splitting for projected splines.
//!
//! Not upstream: moved from SolidCraft's spline projection. Boehm insertion keeps
//! both blend factors as knot differences, retaining small factors beside heavy weights.
//! References: Piegl and Tiller, The NURBS Book, A5.1 and §5.3.
//! Deviations: no upstream counterpart. No recursion; degree and net sizes are bounded.

use crate::error::{Result, SolidError};
use crate::eval::{Curve, Frame};
use crate::math::Vec3;
use crate::prism::read::{PlanarPiece, PlanarSpline, Run};

const OP: &str = "curve::spline_projection";
/// Highest spline degree the projection handles, and the highest Bézier span
/// [`crate::curve::fit_projection::bezier_scalar_range`] bounds.
pub(crate) const MAX_DEGREE: usize = 32;
/// Most control points one record spline direction may carry. Clamping an interval inserts at
/// most `MAX_DEGREE` knots at each end, so this keeps `2 * MAX_DEGREE` of room past that cap.
///
/// A known limit: this is the cap [`insert_knot`] checks, not the record's 131072. A net of up to
/// 131135 controls (a record's 131072 plus insertions made on it) takes one more knot, to this
/// many (131136), and is refused only there; callers that insert repeatedly stop at the first
/// refusal. A tighter cap at the record's own would refuse the clamping of a net at the record
/// cap, so it stays.
const MAX_CONTROLS: usize = 131_072 + 2 * MAX_DEGREE;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Validate the clamped knot domain and positive controls before any geometric construction.
fn validate(degree: usize, knots: &[f64], ctrl: &[[f64; 4]]) -> Result<()> {
    let count = ctrl.len();
    if !(1..=MAX_DEGREE).contains(&degree)
        || count <= degree
        || count > MAX_CONTROLS
        || knots.len() != count + degree + 1
        || knots.iter().any(|t| !t.is_finite())
        || knots.windows(2).any(|w| matches!(w, [a,b] if a > b))
        || ctrl
            .iter()
            .any(|p| p.iter().any(|v| !v.is_finite()) || p[3] <= 0.0)
    {
        return Err(invalid("invalid positive-weight spline"));
    }
    let lo = *knots
        .get(degree)
        .ok_or_else(|| invalid("missing domain start"))?;
    let hi = *knots
        .get(count)
        .ok_or_else(|| invalid("missing domain end"))?;
    if !(lo < hi && (hi - lo).is_finite()) {
        return Err(invalid("invalid spline domain"));
    }
    Ok(())
}

/// Insert one knot with both coefficients computed from differences, never `1-alpha`.
/// The curve and its parameter are unchanged to rounding.
pub fn insert_knot(
    degree: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    u: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    validate(degree, knots, ctrl)?;
    let n = ctrl.len();
    let lo = *knots.get(degree).ok_or_else(|| invalid("domain"))?;
    let hi = *knots.get(n).ok_or_else(|| invalid("domain"))?;
    if !(u.is_finite() && lo <= u && u <= hi) || n == MAX_CONTROLS {
        return Err(invalid("knot outside domain or net budget exceeded"));
    }
    let mut span = if u == hi {
        n - 1
    } else {
        let active = knots
            .get(degree..n)
            .ok_or_else(|| invalid("active knots"))?;
        degree
            + active
                .partition_point(|t| *t <= u)
                .checked_sub(1)
                .ok_or_else(|| invalid("knot span"))?
    };
    while span > degree && knots.get(span) >= knots.get(span + 1) {
        span -= 1;
    }
    let point = |i| {
        ctrl.get(i)
            .copied()
            .ok_or_else(|| invalid("insertion control"))
    };
    let knot = |i| {
        knots
            .get(i)
            .copied()
            .ok_or_else(|| invalid("insertion knot"))
    };
    let mut out = Vec::new();
    for i in 0..=n {
        let p = if i + degree <= span {
            point(i)?
        } else if i > span {
            point(i - 1)?
        } else {
            let (a, b) = (knot(i)?, knot(i + degree)?);
            if b > a {
                let alpha = (u - a) / (b - a);
                let beta = (b - u) / (b - a);
                let (p, q) = (point(i)?, point(i - 1)?);
                [
                    p[0] * alpha + q[0] * beta,
                    p[1] * alpha + q[1] * beta,
                    p[2] * alpha + q[2] * beta,
                    p[3] * alpha + q[3] * beta,
                ]
            } else {
                point(i)?
            }
        };
        if p.iter().any(|x| !x.is_finite()) || p[3] <= 0.0 {
            return Err(invalid("unrepresentable inserted control"));
        }
        out.push(p);
    }
    let mut new_knots = Vec::new();
    new_knots.extend_from_slice(knots.get(..=span).ok_or_else(|| invalid("knot prefix"))?);
    new_knots.push(u);
    new_knots.extend_from_slice(
        knots
            .get(span + 1..)
            .ok_or_else(|| invalid("knot suffix"))?,
    );
    Ok((new_knots, out))
}

/// Extract `[a,b]` without snapping its endpoints onto nearby knots.
/// Every retained point has the source's parameter and homogeneous weight.
pub fn segment(
    degree: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    validate(degree, knots, ctrl)?;
    if !(knots.get(degree).is_some_and(|lo| *lo <= a)
        && a < b
        && knots.get(ctrl.len()).is_some_and(|hi| b <= *hi))
    {
        return Err(invalid("interval outside spline domain"));
    }
    let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
    for t in [a, b] {
        for _ in 0..degree {
            if k.iter().filter(|x| **x == t).count() >= degree {
                break;
            }
            (k, c) = insert_knot(degree, &k, &c, t)?;
        }
    }
    slice_segment(degree, &k, &c, a, b)
}

/// Extract an interval after its boundary knots have reached their required multiplicities.
fn slice_segment(
    degree: usize,
    k: &[f64],
    c: &[[f64; 4]],
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    let j0 = k
        .iter()
        .rposition(|x| *x == a)
        .ok_or_else(|| invalid("missing segment start"))?;
    let j1 = k
        .iter()
        .position(|x| *x == b)
        .ok_or_else(|| invalid("missing segment end"))?;
    let start = j0
        .checked_sub(degree)
        .ok_or_else(|| invalid("invalid segment start"))?;
    let points = c
        .get(start..j1)
        .ok_or_else(|| invalid("invalid segment controls"))?
        .to_vec();
    let inner = k
        .get(j0 + 1..j1)
        .ok_or_else(|| invalid("invalid segment knots"))?;
    let knots: Vec<_> = std::iter::repeat_n(a, degree + 1)
        .chain(inner.iter().copied())
        .chain(std::iter::repeat_n(b, degree + 1))
        .collect();
    if knots.len() != points.len() + degree + 1 {
        return Err(invalid("invalid segment counts"));
    }
    Ok((knots, points))
}

/// Decompose a positive-weight spline into exact homogeneous Bézier spans.
pub fn bezier_spans(degree: usize, knots: &[f64], ctrl: &[[f64; 4]]) -> Result<Vec<Vec<[f64; 4]>>> {
    validate(degree, knots, ctrl)?;
    let a = *knots.get(degree).ok_or_else(|| invalid("domain"))?;
    let b = *knots.get(ctrl.len()).ok_or_else(|| invalid("domain"))?;
    let (mut k, mut c) = segment(degree, knots, ctrl, a, b)?;
    let mut interior: Vec<_> = k.iter().copied().filter(|t| *t > a && *t < b).collect();
    interior.dedup();
    for u in interior {
        for _ in 0..degree {
            if k.iter().filter(|t| **t == u).count() >= degree {
                break;
            }
            (k, c) = insert_knot(degree, &k, &c, u)?;
        }
    }
    let mut spans = Vec::new();
    for i in degree..c.len() {
        if k.get(i) < k.get(i + 1) {
            spans.push(
                c.get(i - degree..=i)
                    .ok_or_else(|| invalid("invalid Bezier span"))?
                    .to_vec(),
            );
        }
    }
    Ok(spans)
}

/// The knots and homogeneous controls of one clamped spline.
pub type ClampedSpline = (Vec<f64>, Vec<[f64; 4]>);

/// Split at existing knots to keep each piece within `limit` controls.
/// Cut knots are inserted on the whole curve before slicing, so joins share a control exactly.
pub fn split_clamped(
    degree: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    limit: usize,
) -> Result<Vec<ClampedSpline>> {
    validate(degree, knots, ctrl)?;
    if limit <= degree {
        return Err(invalid("control budget smaller than one span"));
    }
    let lo = *knots.get(degree).ok_or_else(|| invalid("domain start"))?;
    let hi = *knots.get(ctrl.len()).ok_or_else(|| invalid("domain end"))?;
    if knots.iter().take(degree + 1).any(|t| *t != lo)
        || knots.iter().skip(ctrl.len()).any(|t| *t != hi)
    {
        return Err(invalid("splitting requires a clamped spline"));
    }
    let mut cuts = vec![lo];
    let mut count = degree + 1;
    let mut i = degree + 1;
    while i < ctrl.len() {
        let u = *knots.get(i).ok_or_else(|| invalid("split knot"))?;
        let mut end = i + 1;
        while end < ctrl.len() && knots.get(end) == Some(&u) {
            end += 1;
        }
        let multiplicity = end - i;
        if u <= lo || u >= hi || multiplicity > degree {
            return Err(invalid("invalid interior split knot"));
        }
        if count + multiplicity > limit {
            cuts.push(u);
            count = degree + 1;
        } else {
            count += multiplicity;
        }
        i = end;
    }
    cuts.push(hi);
    let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
    for u in cuts.iter().copied().skip(1).take(cuts.len() - 2) {
        for _ in 0..degree {
            if k.iter().filter(|t| **t == u).count() >= degree {
                break;
            }
            (k, c) = insert_knot(degree, &k, &c, u)?;
        }
    }
    cuts.windows(2)
        .map(|ab| {
            let [a, b] = ab else {
                return Err(invalid("invalid cut interval"));
            };
            let piece = slice_segment(degree, &k, &c, *a, *b)?;
            if piece.1.len() > limit {
                return Err(invalid("split exceeded control budget"));
            }
            Ok(piece)
        })
        .collect()
}

/// Split a planar spline while retaining its projected controls, weights and parameter.
pub fn split_planar(s: &PlanarSpline, limit: usize) -> Result<Vec<PlanarSpline>> {
    let controls = planar_controls(s)?;
    let rational = !s.weights.is_empty();
    Ok(split_clamped(s.degree, &s.knots, &controls, limit)?
        .into_iter()
        .map(|(knots, ctrl)| planar_of(s.degree, knots, &ctrl, rational))
        .collect())
}

/// The homogeneous control points of a planar spline (`[x w, y w, 0, w]`, all weights one where
/// it has none).
fn planar_controls(s: &PlanarSpline) -> Result<Vec<[f64; 4]>> {
    if !s.weights.is_empty() && s.weights.len() != s.points.len() {
        return Err(invalid("weight count"));
    }
    Ok(s.points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let w = s.weights.get(i).copied().unwrap_or(1.0);
            [p.x * w, p.y * w, 0.0, w]
        })
        .collect())
}

/// A planar spline of `degree` from homogeneous controls, keeping weights only where `rational`.
fn planar_of(degree: usize, knots: Vec<f64>, ctrl: &[[f64; 4]], rational: bool) -> PlanarSpline {
    PlanarSpline {
        degree,
        knots,
        points: ctrl
            .iter()
            .map(|p| crate::math::Vec2::new(p[0] / p[3], p[1] / p[3]))
            .collect(),
        weights: if rational {
            ctrl.iter().map(|p| p[3]).collect()
        } else {
            Vec::new()
        },
    }
}

/// Not upstream: the non-rational planar spline `s` without the copies of its interior knots it
/// loses exactly: where its pieces meet with one tangent and one speed (a fillet's rail is a
/// cubic Hermite piece per station, each interior knot three times), one copy goes; more where
/// it is smoother there. Each removal is kept only when
/// [`crate::nurbs::b_spline_curve::BSplineCurve::remove_knot_certified`] proves the curve
/// moved by at most `SM_EFF_ZERO (1 + extent)` (its size) per copy, as a joined intersection
/// curve's joints are removed (`curve::joint_copies::remove_joint_copies`). The
/// moves add up at most (the triangle inequality), and a removal only moves the spans next to
/// its knot: the curve stays where it was to the copies removed times that bound, nanometres
/// on a rim of hundreds of pieces. The same curve on fewer control points, with the same domain
/// and the same knots, fewer copies of them. A rational spline (its basis depends on the
/// weights) and a polyline (degree 1: its points are corners) come back as they are.
///
/// # Errors
/// `InvalidInput` for a malformed spline; those of the curve construction and the removal.
pub fn merge_planar_joints(s: &PlanarSpline) -> Result<PlanarSpline> {
    use crate::nurbs::b_spline_curve::p2::ControlPointForm;
    use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
    let ctrl = planar_controls(s)?;
    validate(s.degree, &s.knots, &ctrl)?;
    // A rational spline, and a polyline (its interior points are corners a sketch holds).
    if s.degree < 2 || s.weights.iter().any(|w| *w != 1.0) {
        return Ok(s.clone());
    }
    let mut unique: Vec<f64> = Vec::new();
    let mut multiplicities: Vec<usize> = Vec::new();
    for &t in &s.knots {
        match (unique.last(), multiplicities.last_mut()) {
            (Some(&u), Some(m)) if u == t => *m += 1,
            _ => {
                unique.push(t);
                multiplicities.push(1);
            }
        }
    }
    let points: Vec<Vec3> = s.points.iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect();
    let mut curve = BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: s.degree,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &multiplicities,
        knots: &unique,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    let (Some(&lo), Some(&hi)) = (s.knots.get(s.degree), s.knots.get(ctrl.len())) else {
        return Ok(s.clone());
    };
    for &at in &unique {
        if at > lo && at < hi {
            crate::curve::joint_copies::remove_joint_copies(&mut curve, at, usize::MAX)?;
        }
    }
    let (kept, copies) = curve.knots(None)?;
    let knots: Vec<f64> = kept
        .iter()
        .zip(&copies)
        .flat_map(|(&u, &m)| std::iter::repeat_n(u, m))
        .collect();
    let merged = (0..curve.number_control_points()?)
        .map(|i| {
            let (p, _) = curve.control_point(ControlPointForm::EuclideanRational, i)?;
            Ok([p.x, p.y, 0.0, 1.0])
        })
        .collect::<Result<Vec<_>>>()?;
    // Nothing lost: the spline as it was, bit for bit.
    if merged.len() == ctrl.len() {
        return Ok(s.clone());
    }
    validate(s.degree, &knots, &merged)?;
    let mut out = planar_of(s.degree, knots, &merged, false);
    // The ends are the spline's own, bit for bit: a neighbour meets it where it did.
    if let (Some(a), Some(b)) = (out.points.first_mut(), s.points.first()) {
        *a = *b;
    }
    if let (Some(a), Some(b)) = (out.points.last_mut(), s.points.last()) {
        *a = *b;
    }
    Ok(out)
}

/// Not upstream: the units of the body's net budget ([`crate::prism::read::NET_WORK`]) that
/// [`merge_planar_joints`] of `s` costs: [`crate::prism::read::JOINT_MERGE_UNITS`] for each
/// control (it works through the whole spline) for each distinct interior knot (it offers each
/// one for removal). Nothing for a spline it returns as it is (a degree below 2, a rational one).
#[must_use]
pub fn merge_planar_joints_cost(s: &PlanarSpline) -> usize {
    if s.degree < 2 || s.weights.iter().any(|w| *w != 1.0) {
        return 0;
    }
    let n = s.points.len();
    let (Some(&lo), Some(&hi)) = (s.knots.get(s.degree), s.knots.get(n)) else {
        return usize::MAX;
    };
    let mut distinct = 0usize;
    let mut last = None;
    for t in s.knots.iter().copied().filter(|t| lo < *t && *t < hi) {
        if last != Some(t) {
            distinct += 1;
            last = Some(t);
        }
    }
    distinct
        .saturating_mul(n)
        .saturating_mul(crate::prism::read::JOINT_MERGE_UNITS)
}

/// Samples per span in [`split_planar_at`]'s nearest point search.
const NEAREST_SAMPLES: f64 = 16.0;
/// Gauss-Newton steps on the foot condition in [`split_planar_at`]'s nearest point search.
const NEAREST_STEPS: usize = 40;

/// Not upstream: `s` cut exactly (the pieces are its own spans: their controls, weights and
/// parameter), in order along it, at the interior knot nearest each of `at` that passes within
/// `rel (1 + extent)` of it, `extent` the largest spread of its control points along x or y (its
/// size, which a move leaves alone); a point that near an end of `s` cuts nothing. A saved sketch can hold a
/// projected edge as pieces that a fresh projection gives as one spline; its pieces are named
/// from outside (a profile's loop), and it keeps them cut where they met, or at the knot nearest
/// that after the edge moved. A point no knot passes that near cuts `s` at its nearest point
/// when that is within the same distance: the edge re-read on other knots (a round's rail
/// built compactly, where the saved pieces were cut from its old stations), the same curve
/// within that distance, cut exactly there (knot insertion). `None` when no point of `at` cuts
/// it.
///
/// # Errors
/// `InvalidInput` for a malformed spline or a tolerance not finite and not positive; those of
/// the slicing.
pub fn split_planar_at(
    s: &PlanarSpline,
    at: &[crate::math::Vec2],
    rel: f64,
) -> Result<Option<Vec<PlanarSpline>>> {
    if !(rel.is_finite() && rel > 0.0) {
        return Err(invalid("a tolerance not finite and positive"));
    }
    let ctrl = planar_controls(s)?;
    validate(s.degree, &s.knots, &ctrl)?;
    let spread = |pick: fn(&crate::math::Vec2) -> f64| {
        let (lo, hi) = s
            .points
            .iter()
            .map(pick)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        hi - lo
    };
    let tol = rel * (1.0 + spread(|p| p.x).max(spread(|p| p.y)));
    let lo = *s
        .knots
        .get(s.degree)
        .ok_or_else(|| invalid("domain start"))?;
    let hi = *s
        .knots
        .get(ctrl.len())
        .ok_or_else(|| invalid("domain end"))?;
    let point = |p: &[f64; 4]| crate::math::Vec2::new(p[0] / p[3], p[1] / p[3]);
    let (Some(first), Some(last)) = (ctrl.first().map(point), ctrl.last().map(point)) else {
        return Ok(None);
    };
    // Each distinct interior knot with the curve's point there: the last control of the span
    // ending at it.
    let mut knot_points: Vec<(f64, crate::math::Vec2)> = Vec::new();
    for &u in &s.knots {
        if u <= lo || u >= hi || knot_points.last().is_some_and(|(v, _)| *v == u) {
            continue;
        }
        let (_, head) = segment(s.degree, &s.knots, &ctrl, lo, u)?;
        if let Some(end) = head.last().filter(|p| p[3] > 0.0) {
            knot_points.push((u, point(end)));
        }
    }
    let mut distinct: Vec<f64> = s
        .knots
        .iter()
        .copied()
        .filter(|u| *u >= lo && *u <= hi)
        .collect();
    distinct.dedup();
    let curve = crate::eval::EvalCurve::new(s.degree, s.knots.clone(), ctrl.clone());
    // the parameter of the point of `s` nearest `q` (samples on every span, then Gauss-Newton
    // on the foot condition), with its distance
    let nearest = |q: &crate::math::Vec2| -> Option<(f64, f64)> {
        let at3 = Vec3::new(q.x, q.y, 0.0);
        let mut best: Option<(f64, f64, f64)> = None; // (t, distance, step)
        for (&a, &b) in distinct.iter().zip(distinct.iter().skip(1)) {
            let step = (b - a) / NEAREST_SAMPLES;
            for i in 0..=NEAREST_SAMPLES as usize {
                let t = a + step * i as f64;
                let d = curve.eval(t)?.0.distance(at3);
                if best.is_none_or(|(_, bd, _)| d < bd) {
                    best = Some((t, d, step));
                }
            }
        }
        let (mut t, _, step) = best?;
        let (ta, tb) = ((t - step).max(lo), (t + step).min(hi));
        for _ in 0..NEAREST_STEPS {
            let (p, d1) = curve.eval(t)?;
            let den = d1.dot(d1);
            if den <= 0.0 || den.is_nan() {
                break;
            }
            let next = (t - (p - at3).dot(d1) / den).max(ta).min(tb);
            let done = next == t;
            t = next;
            if done {
                break;
            }
        }
        Some((t, curve.eval(t)?.0.distance(at3)))
    };
    let mut cuts: Vec<f64> = at
        .iter()
        .filter(|q| q.distance(first) > tol && q.distance(last) > tol)
        .filter_map(|q| {
            knot_points
                .iter()
                .map(|(u, p)| (*u, q.distance(*p)))
                .filter(|(_, d)| *d <= tol)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(u, _)| u)
                .or_else(|| {
                    nearest(q)
                        .filter(|(u, d)| *d <= tol && *u > lo && *u < hi)
                        .map(|(u, _)| u)
                })
        })
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    if cuts.is_empty() {
        return Ok(None);
    }
    let rational = !s.weights.is_empty();
    std::iter::once(lo)
        .chain(cuts.iter().copied())
        .chain(std::iter::once(hi))
        .collect::<Vec<_>>()
        .windows(2)
        .map(|ab| {
            let [a, b] = ab else {
                return Err(invalid("invalid cut interval"));
            };
            let (knots, piece) = segment(s.degree, &s.knots, &ctrl, *a, *b)?;
            Ok(planar_of(s.degree, knots, &piece, rational))
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

/// Project one native curve interval, preserving its selected direction and exact form.
/// The analytic decisions and their whole-span certificates are those of prism reading. A net of
/// more than 4096 controls is not read (see [`project_curve_within`]).
pub fn project_curve(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    frame: &Frame,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    project_curve_within(curve, interval, forward, ends, frame, tol, work, &mut 0)
}

/// [`project_curve`] with the body's net budget `nets` ([`crate::prism::read::NET_WORK`]), shared
/// with the other edges of the body.
#[allow(clippy::too_many_arguments)]
pub fn project_curve_within(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    let k = crate::Kernel::default();
    let native = crate::curve::from_parameters::from_parameters(&k, curve, interval).ok()?;
    let run = Run {
        curve: &native.curve,
        interval: native.interval,
        forward,
        ends,
    };
    crate::prism::read::planar_curves_within(&k, &run, frame, tol, work, nets)
}

/// The points a native edge's curve over `interval` is read between, from its vertices
/// `ends` (at the interval's min and max). A vertex the curve's end reaches within the reading's
/// `tol` is kept. A vertex further off, but within `source_tol`, the tolerance the record gives
/// the edge and its vertices, gives way to the curve's own end: an edge's curve need only pass
/// within that tolerance of its vertices (a STEP part's short spline edge started 4e-3 mm from
/// its vertex, inside its 1e-2 mm edge tolerance), and the reading certifies the curve, whose
/// ends the caller moves onto the vertices again. `None` where a vertex is further off than
/// `source_tol`, or the curve does not evaluate there.
pub fn edge_ends(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    tol: f64,
    source_tol: f64,
) -> Option<[Vec3; 2]> {
    if !(tol.is_finite() && source_tol.is_finite()) {
        return None;
    }
    let k = crate::Kernel::default();
    let native = crate::curve::from_parameters::from_parameters(&k, curve, interval).ok()?;
    let [start, end] = ends;
    let reached = |t: f64, vertex: Vec3| {
        let at = native.curve.evaluate_point(&k, t).ok()?;
        let gap = at.distance(vertex);
        if gap <= tol {
            Some(vertex)
        } else if gap <= source_tol {
            Some(at)
        } else {
            None
        }
    };
    Some([
        reached(native.interval.min(), start)?,
        reached(native.interval.max(), end)?,
    ])
}

/// The exact circular image of a cylinder boundary viewed along its axis.
/// Its parameter curve may be a shell's marched spline: every span must still
/// certify its distance to the supporting circle and its selected traversal.
pub fn cylinder_projection(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    cylinder: (&Frame, f64),
    target: &Frame,
    tol: f64,
) -> Option<Vec<PlanarPiece>> {
    let (support, radius) = cylinder;
    if !crate::prism::profile::frame_is_orthonormal(support)
        || !crate::prism::profile::frame_is_orthonormal(target)
    {
        return None;
    }
    let vector = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let axis = vector(support.x_axis).cross(vector(support.y_axis));
    let normal = vector(target.x_axis).cross(vector(target.y_axis));
    // Only a projection along the cylinder's axis is its circle. A tilted
    // projection retains the general native-curve projection path. The two frames come from
    // different constructions, so their axes agree only to rounding of those; the certificate
    // below measures the projected spans against the circle itself.
    let tilt = axis.cross(normal).length();
    if !tilt.is_finite() || tilt > 1e-9 {
        return None;
    }
    let k = crate::Kernel::default();
    let native = crate::curve::from_parameters::from_parameters(&k, curve, interval).ok()?;
    let run = Run {
        curve: &native.curve,
        interval: native.interval,
        forward: true,
        ends,
    };
    crate::prism::read::circular_boundary(
        &k,
        &run,
        target,
        crate::prism::profile::to_local(target, vector(support.origin)),
        radius,
        tol,
        &mut 262_144,
    )
}

/// The arc of the circle a planar native curve's ends and its directions there give, read in
/// `target` (a frame the curve lies parallel to): the circle through both ends of the curve that
/// touches it at its start ([`crate::math::tangent_arc_centre_2d`]) and is square to the radius at
/// its end too ([`crate::math::is_square_to_radius_2d`]), every span certified within `tol` of it
/// and turning one way, between the vertices `ends` ([`crate::prism::read::circular_boundary`], as
/// [`cylinder_projection`] certifies a rim against its cylinder). The circle comes from the
/// curve's own end data, never from a fit through its points.
///
/// A variable round's end is such a curve. It ends on the ball the round has there, square to the
/// round's two faces, so the circle is that ball's and its radius the round's law there. Where the
/// law changes, the end between those two points is no circle: a variable round is the envelope
/// of its balls (`docs/generic-blend.md`), and its end stands up to about
/// `((sqrt 2 - 1)^2 / 2) r r'^2` off the ball's circle between square faces.
///
/// `None` for curve ends within `tol` of each other (one point gives no one circle), a frame that
/// is not orthonormal, a start direction along the chord, an end direction not square to the
/// radius, a circle that stands off the chord by no more than `tol` (the curve is then as much its
/// chord as that circle, and its end directions give no radius), or a curve further than `tol` off
/// the circle.
pub fn end_tangent_circle_projection(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    target: &Frame,
    tol: f64,
) -> Option<Vec<PlanarPiece>> {
    if !crate::prism::profile::frame_is_orthonormal(target) {
        return None;
    }
    let k = crate::Kernel::default();
    let native = crate::curve::from_parameters::from_parameters(&k, curve, interval).ok()?;
    let local = |p: Vec3| crate::prism::profile::to_local(target, p);
    // The curve's end and its direction there, in the frame: its first derivative, mapped as the
    // frame maps points (an affine map), made a unit direction. At a knot, `from_left` reads the
    // span that starts there (`Side::Left`) and its opposite the span that ends there, so each end
    // is read on the curve's own side.
    let end_of = |t: f64, from_left: bool| {
        let d = native.curve.evaluate(&k, t, 1, from_left, true).ok()?;
        let (p, v) = (*d.first()?, *d.get(1)?);
        let (q, r) = (local(p), local(p + v));
        Some((q, crate::math::unit_between_2d([q.x, q.y], [r.x, r.y])?))
    };
    let (a, start) = end_of(native.interval.min(), true)?;
    let (b, end) = end_of(native.interval.max(), false)?;
    let chord = a.distance(b);
    if !(chord.is_finite() && chord > tol) {
        return None;
    }
    let (centre, radius) = crate::math::tangent_arc_centre_2d([a.x, a.y], [b.x, b.y], start)?;
    if !crate::math::is_square_to_radius_2d(centre, [b.x, b.y], end) {
        return None;
    }
    // How far the arc stands off its chord, r (1 - cos h) for the angle h between the start
    // direction and the chord (half the arc's turn), written so that a shallow arc keeps its
    // digits.
    let along = (b - a) / chord;
    let (cos, sin) = (
        start[0] * along.x + start[1] * along.y,
        start[0] * along.y - start[1] * along.x,
    );
    let rise = if cos > 0.0 {
        radius * sin * sin / (1.0 + cos)
    } else {
        radius * (1.0 - cos)
    };
    if !(rise.is_finite() && rise > tol) {
        return None;
    }
    let run = Run {
        curve: &native.curve,
        interval: native.interval,
        forward: true,
        ends,
    };
    crate::prism::read::circular_boundary(
        &k,
        &run,
        target,
        crate::math::Point2::new(centre[0], centre[1]),
        radius,
        tol,
        &mut 262_144,
    )
}

/// Whether the selected native curve is readable in a plane parallel to `frame`.
/// Uses the same trimmed-net and endpoint checks as projection, with the parallel guard. A net of
/// more than 4096 controls is not read (see [`has_parallel_projection_within`]).
pub fn has_parallel_projection(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    frame: &Frame,
    tol: f64,
    work: &mut usize,
) -> bool {
    has_parallel_projection_within(curve, interval, ends, frame, tol, work, &mut 0)
}

/// [`has_parallel_projection`] with the body's net budget `nets`
/// ([`crate::prism::read::NET_WORK`]), shared with the other edges of the body.
pub fn has_parallel_projection_within(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    frame: &Frame,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> bool {
    let k = crate::Kernel::default();
    let Ok(native) = crate::curve::from_parameters::from_parameters(&k, curve, interval) else {
        return false;
    };
    let run = Run {
        curve: &native.curve,
        interval: native.interval,
        forward: true,
        ends,
    };
    crate::prism::read::parallel_curves_within(&k, &run, frame, tol, work, nets).is_some()
}

/// Preserve a full analytic ellipse's identity without interpreting its NURBS
/// interval as angles. An open or partial selection keeps its exact spline form.
pub fn full_ellipse_projection(
    definition: &Curve,
    form: Option<&Curve>,
    interval: [f64; 2],
    target: &Frame,
    max_coord: f64,
) -> Result<Option<Vec<super::conic_projection::Projection>>> {
    let Curve::Ellipse { frame, radii } = definition else {
        return Ok(None);
    };
    let k = crate::Kernel::default();
    if let Some(form) = form {
        let (knots, count, closed) = match form {
            Curve::Spline { knots, points } => {
                (knots, points.len(), points.first() == points.last())
            }
            Curve::RationalSpline { knots, homogeneous } => (
                knots,
                homogeneous.len(),
                homogeneous.first() == homogeneous.last(),
            ),
            _ => return Ok(None),
        };
        let Some(degree) = knots.len().checked_sub(count + 1) else {
            return Err(invalid("invalid ellipse parameter form"));
        };
        if !closed
            || count <= degree
            || count > MAX_CONTROLS
            || !(1..=MAX_DEGREE).contains(&degree)
            || knots.get(degree).copied() != Some(interval[0])
            || knots.get(count).copied() != Some(interval[1])
            || knots.iter().take(degree + 1).any(|t| *t != interval[0])
            || knots.iter().skip(count).any(|t| *t != interval[1])
        {
            return Ok(None);
        }
        let mut repeated = 0;
        let mut previous = None;
        for t in knots
            .iter()
            .copied()
            .filter(|t| interval[0] < *t && *t < interval[1])
        {
            repeated = if previous == Some(t) { repeated + 1 } else { 1 };
            if repeated > degree {
                return Ok(None);
            }
            previous = Some(t);
        }
        crate::curve::from_parameters::conic_on_form(&k, definition, form)?;
    } else {
        if interval[1] - interval[0] != core::f64::consts::TAU {
            return Ok(None);
        }
        crate::curve::from_parameters::from_parameters(&k, definition, interval)?;
    }
    super::conic_projection::project_ellipse(frame, *radii, target, max_coord)
}

/// Propose a source plane from samples and project only its whole-span-certified arcs.
/// Samples never decide a circle's closure, radius or trimmed extent.
pub fn circle_projection(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    target: &Frame,
    tol: f64,
    max_coord: f64,
) -> Result<Option<Vec<super::conic_projection::Projection>>> {
    let Ok(eval) = crate::eval::CurveEval::new(curve) else {
        return Ok(None);
    };
    let points = (0..=16)
        .map(|i| eval.point(interval[0] + (interval[1] - interval[0]) * f64::from(i) / 16.0))
        .collect::<Option<Vec<_>>>();
    let Some(source) = points.and_then(|points| super::conic_projection::circle_plane(&points))
    else {
        return Ok(None);
    };
    let Some(certified) = project_curve(curve, interval, true, ends, &source, tol, &mut 262_144)
    else {
        return Ok(None);
    };
    super::conic_projection::project_arcs(target, &source, &certified, max_coord)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{CurveEval, EvalCurve};
    use crate::math::det;
    use crate::math::Vec2;
    use crate::prism::profile::to_local;

    fn at(c: &Curve, t: f64) -> Vec3 {
        CurveEval::new(c).unwrap().point(t).unwrap()
    }
    fn frame() -> Frame {
        Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }
    fn project(
        c: &Curve,
        interval: [f64; 2],
        forward: bool,
        frame: &Frame,
    ) -> Option<Vec<PlanarPiece>> {
        let ends = [at(c, interval[0]), at(c, interval[1])];
        let ends = if forward { ends } else { [ends[1], ends[0]] };
        project_curve(c, interval, forward, ends, frame, 1e-6, &mut 262_144)
    }

    #[test]
    fn an_edge_curve_off_its_vertex_within_the_edge_tolerance_is_read_between_its_own_ends() {
        // A short cubic edge, as a STEP part had one: its curve starts 4e-3 mm from its start
        // vertex, inside the record's 1e-2 mm edge tolerance, far outside the reading's 1e-6.
        let curve = Curve::Spline {
            knots: vec![0., 0., 0., 0., 1e-3, 1e-3, 1e-3, 1e-3],
            points: vec![
                [0., 0., 0.],
                [3e-4, 2e-4, 0.],
                [6e-4, 2e-4, 0.],
                [1e-3, 0., 0.],
            ],
        };
        let interval = [0., 1e-3];
        let (start, end) = (at(&curve, 0.), at(&curve, 1e-3));
        let off = start + Vec3::new(0., 4e-3, 0.);
        let read = |ends| project_curve(&curve, interval, true, ends, &frame(), 1e-6, &mut 262_144);
        assert!(
            read([off, end]).is_none(),
            "the vertex itself is beyond the reading's tolerance"
        );

        let ends = edge_ends(&curve, interval, [off, end], 1e-6, 1e-2).unwrap();
        assert_eq!(
            ends,
            [start, end],
            "the curve's own start replaces the vertex off it"
        );
        let pieces = read(ends).expect("the curve is read between its own ends");
        let [PlanarPiece::Spline(s)] = pieces.as_slice() else {
            panic!("{pieces:?}")
        };
        assert!(
            s.points
                .first()
                .unwrap()
                .distance(to_local(&frame(), start))
                < 1e-15
        );
        assert!(s.points.last().unwrap().distance(to_local(&frame(), end)) < 1e-15);

        // A vertex the curve reaches within the reading's tolerance is kept as it is.
        let near = start + Vec3::new(0., 5e-7, 0.);
        assert_eq!(
            edge_ends(&curve, interval, [near, end], 1e-6, 1e-2),
            Some([near, end])
        );
        // Beyond the record's tolerance the curve is not this edge's: nothing is read.
        assert_eq!(edge_ends(&curve, interval, [off, end], 1e-6, 1e-3), None);
        assert_eq!(
            edge_ends(&curve, interval, [off, end], 1e-6, f64::INFINITY),
            None
        );
    }

    fn projected_curve(s: &PlanarSpline) -> Curve {
        Curve::RationalSpline {
            knots: s.knots.clone(),
            homogeneous: s
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let w = s.weights.get(i).copied().unwrap_or(1.0);
                    [p.x * w, p.y * w, 0.0, w]
                })
                .collect(),
        }
    }

    #[test]
    fn cylinder_support_recovers_marched_minor_and_major_arcs_without_extra_turns() {
        use crate::prism::profile::Seg2;
        use std::f64::consts::FRAC_PI_2;

        // The unit quarter-circle cubic has squared radial error
        // (9k² + 6k - 6)t²(1-t)²(2t-1)², at most (9k² + 6k - 6)/108.
        // Thus its radial error is below 0.000273, but it is not an exact
        // rational circle. Only its analytic cylinder supplies that circle.
        let k = 4.0 / 3.0 * (2.0_f64.sqrt() - 1.0);
        assert!((9.0 * k * k + 6.0 * k - 6.0) / 216.0 < 0.000273);
        for quarters in [1u32, 3, 5] {
            let mut points = Vec::new();
            let mut knots = vec![0.0; 4];
            for quarter in 0..quarters {
                if quarter > 0 {
                    knots.extend([f64::from(quarter); 3]);
                }
                for (i, [x, y]) in [[1.0, 0.0], [1.0, k], [k, 1.0], [0.0, 1.0]]
                    .into_iter()
                    .enumerate()
                {
                    if quarter > 0 && i == 0 {
                        continue;
                    }
                    let [x, y] = match quarter % 4 {
                        0 => [x, y],
                        1 => [-y, x],
                        2 => [-x, -y],
                        _ => [y, -x],
                    };
                    points.push([x, y, 0.0]);
                }
            }
            knots.extend([f64::from(quarters); 4]);
            let curve = Curve::Spline { knots, points };
            let interval = [0.0, f64::from(quarters)];
            let ends = interval.map(|t| at(&curve, t));
            let image = |radius| {
                cylinder_projection(&curve, interval, ends, (&frame(), radius), &frame(), 0.001)
            };
            assert!(image(1.1).is_none(), "a different support is not this rim");
            if quarters == 5 {
                assert!(
                    image(1.0).is_none(),
                    "a turn and a quarter is not a quarter arc"
                );
                continue;
            }
            let pieces = image(1.0).unwrap();
            let [PlanarPiece::Seg(Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            })] = pieces.as_slice()
            else {
                panic!("{pieces:?}")
            };
            assert!(center.length() < 1e-12);
            assert_eq!(*radius, 1.0);
            assert!((*sweep - f64::from(quarters) * FRAC_PI_2).abs() < 1e-12);
        }
    }

    #[test]
    fn a_curve_square_to_one_circle_at_both_ends_reads_as_it_where_it_keeps_to_it() {
        use crate::prism::profile::Seg2;
        use std::f64::consts::FRAC_PI_2;

        // The unit quarter-circle cubic of the test above: its ends and its directions there are
        // the circle's exactly, and between them it stands up to (9k^2 + 6k - 6)/216, 0.000273,
        // off it. So it reads as that circle within 0.001, from no cylinder, and not within
        // 0.00025. Three of them end to end read as three quarters of it.
        let k = 4.0 / 3.0 * (2.0_f64.sqrt() - 1.0);
        let error = (9.0 * k * k + 6.0 * k - 6.0) / 216.0;
        assert!(error > 0.00025 && error < 0.000273);
        let quarter = [[1.0, 0.0], [1.0, k], [k, 1.0], [0.0, 1.0]];
        let turned = |quarters: u32| {
            let mut points = Vec::new();
            let mut knots = vec![0.0; 4];
            for q in 0..quarters {
                if q > 0 {
                    knots.extend([f64::from(q); 3]);
                }
                for (i, [x, y]) in quarter.into_iter().enumerate() {
                    if q > 0 && i == 0 {
                        continue;
                    }
                    let [x, y] = match q % 4 {
                        0 => [x, y],
                        1 => [-y, x],
                        2 => [-x, -y],
                        _ => [y, -x],
                    };
                    points.push([x, y, 0.0]);
                }
            }
            knots.extend([f64::from(quarters); 4]);
            Curve::Spline { knots, points }
        };
        let read = |c: &Curve, interval: [f64; 2], tol: f64| {
            let ends = interval.map(|t| at(c, t));
            end_tangent_circle_projection(c, interval, ends, &frame(), tol)
        };
        for quarters in [1u32, 3] {
            let curve = turned(quarters);
            let interval = [0.0, f64::from(quarters)];
            let pieces = read(&curve, interval, 0.001).unwrap();
            let [PlanarPiece::Seg(Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            })] = pieces.as_slice()
            else {
                panic!("{pieces:?}")
            };
            assert!(center.length() < 1e-12, "{pieces:?}");
            assert!((*radius - 1.0).abs() < 1e-12, "{pieces:?}");
            assert!(
                (*sweep - f64::from(quarters) * FRAC_PI_2).abs() < 1e-12,
                "{pieces:?}"
            );
            assert!(read(&curve, interval, 0.00025).is_none(), "{quarters}");
        }
        // A whole turn ends where it starts: one point gives no one circle. So does an exact
        // circle stopped 0.0001 of a quarter short of a whole turn, its ends 0.00014 apart; three
        // quarters of it read.
        assert!(read(&turned(4), [0.0, 4.0], 0.001).is_none());
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let circle = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            homogeneous: vec![
                [1.0, 0.0, 0.0, 1.0],
                [w, w, 0.0, w],
                [0.0, 1.0, 0.0, 1.0],
                [-w, w, 0.0, w],
                [-1.0, 0.0, 0.0, 1.0],
                [-w, -w, 0.0, w],
                [0.0, -1.0, 0.0, 1.0],
                [w, -w, 0.0, w],
                [1.0, 0.0, 0.0, 1.0],
            ],
        };
        assert!(read(&circle, [0.0, 3.0], 0.001).is_some());
        assert!(read(&circle, [0.0, 4.0 - 1e-4], 0.001).is_none());
        let cubic = |points: Vec<[f64; 3]>| Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points,
        };
        // Twice as wide: the circle its start gives is centred at (0.75, 0) with radius 1.25,
        // and its end, along -x, is 0.6 off square to that circle's radius there.
        let wide = cubic(vec![
            [2.0, 0.0, 0.0],
            [2.0, k, 0.0],
            [2.0 * k, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        assert!(read(&wide, [0.0, 1.0], 0.001).is_none());
        // The quarter with its third control 0.00055 higher keeps within 0.00048 of the unit
        // circle its start gives, but its end is 0.001 off square to that circle's radius: its
        // end data give no one circle.
        let turned_end = cubic(vec![
            [1.0, 0.0, 0.0],
            [1.0, k, 0.0],
            [k, 1.00055, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        assert!(read(&turned_end, [0.0, 1.0], 0.001).is_none());
        // A straight curve leaves its start along its chord: no circle. One that leaves it and
        // meets its end 1e-6 off its chord gives a circle of radius 1.5e6 that stands only 7.5e-7
        // off the chord: the curve is as much its chord, so no radius either.
        for points in [
            [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [3.0, 0.0, 0.0],
            ],
            [
                [0.0, 0.0, 0.0],
                [1.0, 1e-6, 0.0],
                [2.0, 1e-6, 0.0],
                [3.0, 0.0, 0.0],
            ],
        ] {
            assert!(read(&cubic(points.to_vec()), [0.0, 1.0], 0.001).is_none());
        }
        // A quarter between two straight pieces that meet it at corners, read on the quarter's
        // span alone: each end is read on the quarter's side of its knot.
        let cornered = Curve::Spline {
            knots: vec![
                0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
            ],
            points: vec![
                [2.0, -1.0, 0.0],
                [5.0 / 3.0, -2.0 / 3.0, 0.0],
                [4.0 / 3.0, -1.0 / 3.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, k, 0.0],
                [k, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [-1.0 / 3.0, 4.0 / 3.0, 0.0],
                [-2.0 / 3.0, 5.0 / 3.0, 0.0],
                [-1.0, 2.0, 0.0],
            ],
        };
        let pieces = read(&cornered, [1.0, 2.0], 0.001).unwrap();
        let [PlanarPiece::Seg(Seg2::Arc { center, radius, .. })] = pieces.as_slice() else {
            panic!("{pieces:?}")
        };
        assert!(
            center.length() < 1e-12 && (*radius - 1.0).abs() < 1e-12,
            "{pieces:?}"
        );
    }

    #[test]
    fn parallel_projection_eligibility_follows_the_selected_spline_interval() {
        let knots = vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.];
        let points = vec![
            [0., 0., 0., 1.],
            [1., 1., 0., 1.],
            [2., 0., 0., 1.],
            [3., -1., 1., 1.],
            [4., 0., 1., 1.],
        ];
        let curve = Curve::RationalSpline {
            knots: knots.clone(),
            homogeneous: points.clone(),
        };
        let parallel = |c: &Curve, interval: [f64; 2]| {
            has_parallel_projection(
                c,
                interval,
                [at(c, interval[0]), at(c, interval[1])],
                &frame(),
                1e-6,
                &mut 262_144,
            )
        };
        assert!(
            parallel(&curve, [0., 0.5]),
            "the selected first span is parallel"
        );
        assert!(
            !parallel(&curve, [0., 1.]),
            "the later span leaves the plane"
        );
        assert!(
            project(&curve, [0., 1.], true, &frame()).is_some(),
            "general projection still preserves a nonplanar curve"
        );
        let planar = Curve::RationalSpline {
            knots,
            homogeneous: points
                .into_iter()
                .map(|[x, y, _, w]| [x, y, 7. * w, w])
                .collect(),
        };
        assert!(
            parallel(&planar, [0., 1.]),
            "a shifted multi-span curve is parallel"
        );
    }

    #[test]
    fn closed_circle_projects_as_one_circle_while_outline_keeps_two_halves() {
        use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};
        let circle = Curve::Circle {
            frame: frame(),
            radius: 2.,
        };
        let assert_whole = |c: &Curve, interval: [f64; 2], forward: bool| {
            let pieces = project(c, interval, forward, &frame()).unwrap();
            let [PlanarPiece::Seg(crate::prism::profile::Seg2::Arc { sweep, radius, .. })] =
                pieces.as_slice()
            else {
                panic!("{pieces:?}")
            };
            assert!((*sweep - if forward { TAU } else { -TAU }).abs() < 1e-12);
            assert!((*radius - 2.).abs() < 1e-12);
        };
        assert_whole(&circle, [0., TAU], true);
        assert_whole(&circle, [0., TAU], false);
        let pts = [
            [2., 0.],
            [2., 2.],
            [0., 2.],
            [-2., 2.],
            [-2., 0.],
            [-2., -2.],
            [0., -2.],
            [2., -2.],
            [2., 0.],
        ];
        let rational = Curve::RationalSpline {
            knots: vec![0., 0., 0., 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1., 1., 1.],
            homogeneous: pts
                .iter()
                .enumerate()
                .map(|(i, [x, y])| {
                    let w = if i % 2 == 0 { 1. } else { FRAC_1_SQRT_2 };
                    [x * w, y * w, 0., w]
                })
                .collect(),
        };
        assert_whole(&rational, [0., 1.], true);
        assert_whole(&rational, [0., 1.], false);
        let partial = project(&circle, [0., PI], true, &frame()).unwrap();
        assert!(
            matches!(partial.as_slice(), [PlanarPiece::Seg(crate::prism::profile::Seg2::Arc { sweep, .. })] if (*sweep-PI).abs()<1e-12)
        );
        let k = crate::Kernel::default();
        let native =
            crate::curve::from_parameters::from_parameters(&k, &circle, [0., TAU]).unwrap();
        let ends = [at(&circle, 0.), at(&circle, TAU)];
        let run = Run {
            curve: &native.curve,
            interval: native.interval,
            forward: true,
            ends,
        };
        let outline =
            crate::prism::read::planar_pieces(&k, &run, &frame(), 1e-6, &mut 262_144, false)
                .unwrap();
        assert_eq!(outline.len(), 2);
        assert!(outline.iter().all(|p| matches!(p, crate::prism::profile::Seg2::Arc { sweep, .. } if (*sweep-PI).abs()<1e-12)));
    }

    fn labelled_ellipse() -> (Curve, Curve) {
        let definition = Curve::Ellipse {
            frame: frame(),
            radii: [3.0, 2.0],
        };
        let points = [
            [3., 0.],
            [3., 2.],
            [0., 2.],
            [-3., 2.],
            [-3., 0.],
            [-3., -2.],
            [0., -2.],
            [3., -2.],
            [3., 0.],
        ];
        let homogeneous = points
            .into_iter()
            .enumerate()
            .map(|(i, [x, y])| {
                let w = if i % 2 == 0 {
                    1.0
                } else {
                    core::f64::consts::FRAC_1_SQRT_2
                };
                [x * w, y * w, 0.0, w]
            })
            .collect();
        let form = Curve::RationalSpline {
            knots: vec![2., 2., 2., 3., 3., 4., 4., 5., 5., 6., 6., 6.],
            homogeneous,
        };
        (definition, form)
    }

    #[test]
    fn analytic_ellipse_keeps_its_shifted_nurbs_interval_and_projected_image() {
        use super::super::conic_projection::Projection;
        let (definition, form) = labelled_ellipse();
        for target in [
            frame(),
            Frame {
                origin: [1., 2., 3.],
                x_axis: [0.6, 0.8, 0.],
                y_axis: [-0.48, 0.36, 0.8],
            },
        ] {
            let geometry =
                full_ellipse_projection(&definition, Some(&form), [2., 6.], &target, 1e9)
                    .unwrap()
                    .unwrap();
            let [Projection::Ellipse {
                center,
                major,
                minor,
            }] = geometry.as_slice()
            else {
                panic!("{geometry:?}")
            };
            let a = major.distance(*center);
            let axis = (*major - *center) / a;
            let Curve::RationalSpline { homogeneous, .. } = &form else {
                unreachable!()
            };
            for span in homogeneous.windows(3).step_by(2) {
                let h: Vec<_> = span
                    .iter()
                    .map(|p| {
                        let q =
                            to_local(&target, Vec3::new(p[0] / p[3], p[1] / p[3], 0.0)) - *center;
                        [
                            q.dot(axis) / a * p[3],
                            (-q.x * axis.y + q.y * axis.x) / minor * p[3],
                            p[3],
                        ]
                    })
                    .collect();
                for k in 0..=4 {
                    let mut coefficient = 0.0;
                    for i in 0..=2 {
                        if k >= i && k - i <= 2 {
                            let j = k - i;
                            let product = h[i][0] * h[j][0] + h[i][1] * h[j][1] - h[i][2] * h[j][2];
                            coefficient += [1., 2., 1.][i] * [1., 2., 1.][j]
                                / [1., 4., 6., 4., 1.][k]
                                * product;
                        }
                    }
                    assert!(
                        coefficient.abs() < 2e-14,
                        "whole-span coefficient {coefficient}"
                    );
                }
            }
        }
        for interval in [
            [2., 5.9],
            [2.1, 6.],
            [2., f64::from_bits(6.0_f64.to_bits() - 1)],
        ] {
            assert!(
                full_ellipse_projection(&definition, Some(&form), interval, &frame(), 1e9)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            full_ellipse_projection(&form, None, [2., 6.], &frame(), 1e9)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn ellipse_label_does_not_hide_a_perturbed_form_or_a_collapsed_image() {
        let (definition, mut form) = labelled_ellipse();
        let edge_on = Frame {
            origin: [0.; 3],
            x_axis: [1., 0., 0.],
            y_axis: [0., 0., 1.],
        };
        assert!(
            full_ellipse_projection(&definition, Some(&form), [2., 6.], &edge_on, 1e9)
                .unwrap()
                .is_none()
        );
        if let Curve::RationalSpline { homogeneous, .. } = &mut form {
            homogeneous[1][0] += 1e-8;
        }
        assert!(
            full_ellipse_projection(&definition, Some(&form), [2., 6.], &frame(), 1e9).is_err()
        );
    }

    #[test]
    fn unclamped_ellipse_controls_do_not_prove_the_selected_curve_is_closed() {
        let (definition, _) = labelled_ellipse();
        let points = [
            [3., -2.],
            [3., 0.],
            [3., 2.],
            [0., 2.],
            [-3., 2.],
            [-3., 0.],
            [-3., -2.],
            [0., -2.],
            [3., -2.],
        ];
        let homogeneous = points
            .into_iter()
            .enumerate()
            .map(|(i, [x, y])| {
                let w = if i % 2 == 1 {
                    1.0
                } else {
                    core::f64::consts::FRAC_1_SQRT_2
                };
                [x * w, y * w, 0.0, w]
            })
            .collect();
        let form = Curve::RationalSpline {
            knots: vec![-1., -1., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4.],
            homogeneous,
        };
        assert!(
            full_ellipse_projection(&definition, Some(&form), [0., 3.], &frame(), 1e9)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn projected_ellipse_respects_the_sketch_ceiling_and_storage_precision() {
        let mut source = frame();
        let boundary = Curve::Ellipse {
            frame: source.clone(),
            radii: [1e9, 1e8],
        };
        assert!(full_ellipse_projection(
            &boundary,
            None,
            [0., core::f64::consts::TAU],
            &frame(),
            1e9
        )
        .is_err());
        source.origin = [9e8, 0., 0.];
        let tiny = Curve::Ellipse {
            frame: source,
            radii: [1.3e-7, 1.1e-7],
        };
        assert!(
            full_ellipse_projection(&tiny, None, [0., core::f64::consts::TAU], &frame(), 1e9)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn planar_rational_spline_keeps_unequal_endpoint_weights_and_speed() {
        let curve = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 20.0, 0.0, 2.0],
                [40.0, 40.0, 0.0, 4.0],
            ],
        };
        let pieces = project(&curve, [0.0, 1.0], true, &frame()).unwrap();
        let [PlanarPiece::Spline(s)] = pieces.as_slice() else {
            panic!("source NURBS must remain a spline: {pieces:?}")
        };
        let projected = projected_curve(s);
        for i in 0..=32 {
            let t = f64::from(i) / 32.0;
            assert!(at(&curve, t).distance(at(&projected, t)) < 1e-12);
        }
        assert!(at(&projected, 0.5).distance(Vec3::new(40.0 / 9.0, 80.0 / 9.0, 0.0)) < 1e-12);
    }

    #[test]
    fn tilted_spline_projection_preserves_the_selected_interval() {
        let frame = Frame {
            origin: [2.0, 3.0, 4.0],
            x_axis: [0.8, 0.0, 0.6],
            y_axis: [0.0, 1.0, 0.0],
        };
        for multispan in [false, true] {
            let mut points = vec![
                [0.0, 0.0, 0.0],
                [6.0, 18.0, 5.0],
                [18.0, -12.0, -3.0],
                [40.0, 9.0, 12.0],
            ];
            let knots = if multispan {
                points.extend([[48.0, -4.0, 3.0], [55.0, 2.0, 8.0]]);
                vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0, 1.0]
            } else {
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
            };
            for rational in [false, true] {
                let curve = if rational {
                    Curve::RationalSpline {
                        knots: knots.clone(),
                        homogeneous: points
                            .iter()
                            .zip([1.0, 0.8, 1.4, 1.0, 0.9, 1.2])
                            .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w])
                            .collect(),
                    }
                } else {
                    Curve::Spline {
                        knots: knots.clone(),
                        points: points.clone(),
                    }
                };
                for interval in [[0.0, 1.0], [0.2, 0.8], [0.3, 0.7], [0.35, 0.65]] {
                    for forward in [false, true] {
                        let pieces = project(&curve, interval, forward, &frame);
                        assert!(
                            pieces.is_some(),
                            "a spline must project exactly over {interval:?}, forward={forward}"
                        );
                        let pieces = pieces.unwrap();
                        let [PlanarPiece::Spline(s)] = pieces.as_slice() else {
                            panic!("expected one spline: {pieces:?}")
                        };
                        let projected = projected_curve(s);
                        let (lo, hi) = (s.knots[s.degree], s.knots[s.points.len()]);
                        for i in 0..=32 {
                            let u = f64::from(i) / 32.0;
                            let t = if forward { u } else { 1.0 - u };
                            let expected = to_local(
                                &frame,
                                at(&curve, interval[0] + (interval[1] - interval[0]) * t),
                            );
                            let actual = at(&projected, lo + (hi - lo) * u);
                            assert!(
                                Vec2::new(actual.x, actual.y).distance(expected) < 1e-8,
                                "interval={interval:?}, forward={forward}, u={u}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn splitting_preserves_knots_geometry_and_shared_endpoints() {
        let knots = [0.0, 0.0, 0.0, 0.0, 0.2, 0.7, 0.7, 1.0, 1.0, 1.0, 1.0];
        let controls: Vec<_> = (0..7)
            .map(|i| {
                let x = f64::from(i);
                let w = 1.0 + x * 0.1;
                [x * w, det::sin(x) * w, 0.0, w]
            })
            .collect();
        let pieces = split_clamped(3, &knots, &controls, 5).unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].1.last(), pieces[1].1.first());
        let source = EvalCurve::new(3, knots.to_vec(), controls.clone());
        for (knots, controls) in &pieces {
            assert!(controls.len() <= 5);
            let (a, b) = (knots[3], knots[controls.len()]);
            let curve = EvalCurve::new(3, knots.clone(), controls.clone());
            for i in 0..=64 {
                let t = a + (b - a) * f64::from(i) / 64.0;
                assert!(source.eval(t).unwrap().0.distance(curve.eval(t).unwrap().0) < 1e-12);
            }
        }
        let controls = [0.0, 1.0, 2.0, 3.0].map(|x| [x, 0.0, 0.0, 1.0]);
        assert!(split_clamped(
            2,
            &[-1e308, -1e308, -1e308, 0.0, 1e308, 1e308, 1e308],
            &controls,
            3
        )
        .is_err());
    }

    #[test]
    fn heavy_weight_knot_insertion_keeps_the_small_blend_factor() {
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let controls = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1e12, 0.0, 1e12],
            [10.0, 0.0, 0.0, 1.0],
        ];
        let u = 1.0 - f64::EPSILON;
        let (k, c) = insert_knot(2, &knots, &controls, u).unwrap();
        let source = EvalCurve::new(2, knots.to_vec(), controls.to_vec());
        let curve = EvalCurve::new(2, k, c);
        for t in [0.0, 0.2, 0.7, u, 1.0] {
            assert!(source.eval(t).unwrap().0.distance(curve.eval(t).unwrap().0) < 1e-11);
        }
        let (_, trim) = segment(2, &knots, &controls, 0.0, u).unwrap();
        assert!(trim.last().unwrap()[3] > 1.0);
    }

    /// The merge of a spline is charged one unit for each control for each distinct interior
    /// knot, and nothing where it merges nothing. Degree 3 on 7 controls, knots 0 0 0 0 1 2 3 4
    /// 4 4 4 (11 knots, 7 controls): the interior knots 1, 2, 3 are 3 distinct, 3 * 7 = 21. With
    /// 1 and 3 doubled (0 0 0 0 1 1 2 3 3 4 4 4 4: 13 knots, 9 controls) the distinct ones are
    /// still 1, 2, 3 and the cost is 3 * 9 = 27. A degree 1 spline, and a rational one
    /// (a weight other than 1), cost nothing.
    #[test]
    fn the_merge_cost_counts_distinct_interior_knots_on_every_control() {
        let spline = |degree: usize, knots: &[f64], weights: Vec<f64>| PlanarSpline {
            degree,
            knots: knots.to_vec(),
            points: (0..knots.len() - degree - 1)
                .map(|i| Vec2::new(i as f64, 0.0))
                .collect(),
            weights,
        };
        let simple = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0];
        assert_eq!(merge_planar_joints_cost(&spline(3, &simple, vec![])), 21);
        let doubled = [
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0,
        ];
        assert_eq!(merge_planar_joints_cost(&spline(3, &doubled, vec![])), 27);
        let line = [0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
        assert_eq!(merge_planar_joints_cost(&spline(1, &line, vec![])), 0);
        let mut weights = vec![1.0; 7];
        weights[3] = 2.0;
        assert_eq!(merge_planar_joints_cost(&spline(3, &simple, weights)), 0);
    }

    /// The control cap of `insert_knot` is `MAX_CONTROLS` = 131072 + 2 * 32 = 131136, past the
    /// record's 131072: a net of 131135 controls takes a knot (it then has 131136) and a net of
    /// 131136 is refused. The net is degree 1 over `n` controls, whose `n + 2` knots are
    /// 0, 0, 1, ..., n - 2, n - 1, n - 1 (clamped, the domain 0 to n - 1, a span of 1 each); 0.5
    /// is inside the first span, 1.5 the second.
    #[test]
    fn insert_knot_grows_a_net_past_the_record_cap_to_the_edge_of_its_own() {
        let net = |n: usize| {
            let mut knots = vec![0.0];
            knots.extend((0..n).map(|i| i as f64));
            knots.push((n - 1) as f64);
            let controls: Vec<[f64; 4]> = (0..n).map(|i| [i as f64, 0.0, 0.0, 1.0]).collect();
            (knots, controls)
        };
        assert_eq!(MAX_CONTROLS, 131_136);
        let (knots, controls) = net(MAX_CONTROLS - 1);
        assert_eq!(knots.len(), controls.len() + 2);
        let (k, c) = insert_knot(1, &knots, &controls, 0.5).unwrap();
        assert_eq!(
            c.len(),
            131_136,
            "one control more than the net had, past 131072"
        );
        assert_eq!(k.len(), c.len() + 2);
        assert!(
            insert_knot(1, &k, &c, 1.5).is_err(),
            "refused at the cap itself"
        );
    }

    /// Hermite pieces of an ellipse, one per station, each interior knot three times: a
    /// fillet's rail is stored so, hundreds of pieces long.
    fn hermite_ellipse(pieces: usize) -> PlanarSpline {
        let at = |t: f64| Vec2::new(30.0 * det::cos(t), 18.0 * det::sin(t));
        let speed = |t: f64| Vec2::new(-30.0 * det::sin(t), 18.0 * det::cos(t));
        let step = std::f64::consts::TAU / pieces as f64;
        let mut points = vec![at(0.0)];
        let mut knots = vec![0.0; 4];
        for i in 0..pieces {
            let (a, b) = (i as f64 * step, (i + 1) as f64 * step);
            let (pa, pb) = (at(a), if i + 1 == pieces { at(0.0) } else { at(b) });
            let (da, db) = (speed(a), speed(b));
            points.push(Vec2::new(
                pa.x + da.x * step / 3.0,
                pa.y + da.y * step / 3.0,
            ));
            points.push(Vec2::new(
                pb.x - db.x * step / 3.0,
                pb.y - db.y * step / 3.0,
            ));
            points.push(pb);
            knots.extend([(i + 1) as f64 * step; 3]);
        }
        knots.truncate(knots.len() - 3);
        knots.extend([std::f64::consts::TAU; 4]);
        PlanarSpline {
            degree: 3,
            knots,
            points,
            weights: Vec::new(),
        }
    }

    fn eval_planar(s: &PlanarSpline) -> EvalCurve {
        let controls = s.points.iter().map(|p| [p.x, p.y, 0.0, 1.0]).collect();
        EvalCurve::new(s.degree, s.knots.clone(), controls)
    }

    #[test]
    fn hermite_pieces_merge_into_one_spline_in_place() {
        let source = hermite_ellipse(40);
        let merged = merge_planar_joints(&source).unwrap();
        // One copy of each of the 39 interior knots goes: 3 n + 1 controls become 2 n + 2.
        assert_eq!(source.points.len(), 121);
        assert_eq!(merged.points.len(), 82);
        let mut distinct = merged.knots.clone();
        distinct.dedup();
        assert_eq!(distinct.len(), 41, "every station keeps its knot");
        for u in &distinct[1..40] {
            assert_eq!(merged.knots.iter().filter(|k| *k == u).count(), 2, "{u}");
        }
        assert_eq!(merged.points.first(), source.points.first());
        assert_eq!(merged.points.last(), source.points.last());
        let (a, b) = (eval_planar(&source), eval_planar(&merged));
        for i in 0..=2000 {
            let t = std::f64::consts::TAU * f64::from(i) / 2000.0;
            let moved = a.eval(t).unwrap().0.distance(b.eval(t).unwrap().0);
            assert!(moved < 1e-9, "{moved} at {t}");
        }
    }

    #[test]
    fn a_spline_that_turns_at_a_knot_keeps_it_there() {
        // An L of two cubic pieces meeting at a right angle at (3, 0).
        let corner = PlanarSpline {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0],
            points: [
                (0.0, 0.0),
                (1.0, 0.0),
                (2.0, 0.0),
                (3.0, 0.0),
                (3.0, 1.0),
                (3.0, 2.0),
                (3.0, 3.0),
            ]
            .iter()
            .map(|(x, y)| Vec2::new(*x, *y))
            .collect(),
            weights: Vec::new(),
        };
        assert_eq!(merge_planar_joints(&corner).unwrap(), corner);
        // A rational spline is given back as it is.
        let mut rational = hermite_ellipse(4);
        rational.weights = vec![1.0; rational.points.len()];
        rational.weights[1] = 2.0;
        assert_eq!(merge_planar_joints(&rational).unwrap(), rational);
    }

    #[test]
    fn a_merged_spline_cuts_back_into_its_saved_pieces() {
        let source = hermite_ellipse(40);
        let merged = merge_planar_joints(&source).unwrap();
        // The point at station 25 (a knot of both), where a saved split met.
        let u = source.knots[4 + 3 * 24];
        let joint = eval_planar(&source).eval(u).unwrap().0;
        let at = [Vec2::new(joint.x, joint.y)];
        let pieces = split_planar_at(&merged, &at, 1e-9).unwrap().unwrap();
        assert_eq!(pieces.len(), 2);
        let (head, tail) = (&pieces[0], &pieces[1]);
        assert_eq!(head.points.first(), merged.points.first());
        assert_eq!(tail.points.last(), merged.points.last());
        assert!(head.points.last().unwrap().distance(at[0]) < 1e-9);
        assert_eq!(head.points.last(), tail.points.first());
        assert_eq!((head.knots[0], *head.knots.last().unwrap()), (0.0, u));
        // The pieces are the spline: points along each match it at the same parameter.
        let whole = eval_planar(&merged);
        for (piece, (lo, hi)) in [(head, (0.0, u)), (tail, (u, std::f64::consts::TAU))] {
            let e = eval_planar(piece);
            for i in 0..=100 {
                let t = lo + (hi - lo) * f64::from(i) / 100.0;
                assert!(e.eval(t).unwrap().0.distance(whole.eval(t).unwrap().0) < 1e-9);
            }
        }
        // A held end a little off the knot (the edge moved) still cuts at the nearest knot.
        let near = [Vec2::new(joint.x + 1e-4, joint.y)];
        let moved = split_planar_at(&merged, &near, 1e-3).unwrap().unwrap();
        assert_eq!(moved, pieces);
        // The same curve re-read on other knots (its stations moved): a saved joint no knot
        // passes cuts it at its nearest point, exactly there.
        let other = hermite_ellipse(37);
        let off_knot = split_planar_at(&other, &at, 1e-3).unwrap().unwrap();
        assert_eq!(off_knot.len(), 2);
        let (h2, t2) = (&off_knot[0], &off_knot[1]);
        assert_eq!(h2.points.last(), t2.points.first());
        let cut = *h2.points.last().unwrap();
        // the ellipse's pieces lie within about 1e-5 of it at 37 stations: the cut is on the
        // curve, nearest the saved joint, so within that of it
        assert!(cut.distance(at[0]) < 1e-4, "{cut:?} against {:?}", at[0]);
        let u2 = *h2.knots.last().unwrap();
        assert!(!other.knots.contains(&u2), "cut between knots");
        let whole2 = eval_planar(&other);
        assert!(
            eval_planar(h2)
                .eval(u2)
                .unwrap()
                .0
                .distance(whole2.eval(u2).unwrap().0)
                < 1e-12
        );
        // An end of the spline, or a point away from it, cuts nothing.
        let end = merged.points[0];
        assert!(split_planar_at(&merged, &[end], 1e-9).unwrap().is_none());
        assert!(split_planar_at(&merged, &[Vec2::new(0.0, 0.0)], 1e-9)
            .unwrap()
            .is_none());
        assert!(split_planar_at(&merged, &at, f64::NAN).is_err());
    }
}
