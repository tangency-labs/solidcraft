//! A control spline's own knots and weights ([`Nurbs`]): the exact form of a free-form edge a
//! sketch projects, whose knots need not be evenly spaced and whose weights need not be 1. A
//! control spline without them is the clamped uniform B-spline over its points.

use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::bspline::{self, HPoint};

use crate::model::{Result, SketchError};

/// Polyline samples per knot span.
const SPAN_SAMPLES: usize = 24;
/// The most chords [`Nurbs::chords`] follows a knot span by.
const MAX_SPAN_CHORDS: usize = 2048;

/// The knot vector and weights of a control spline of `degree` over `n` points: clamped (each
/// end knot `degree + 1` times, no interior knot more than `degree` times), `n + degree + 1`
/// non-decreasing knots, and one positive weight per point (none: all 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nurbs {
    pub knots: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<f64>,
}

fn bad<T>(why: &str) -> Result<T> {
    Err(SketchError::Invalid(format!("spline knots: {why}")))
}

/// The Bézier spans of the B-spline of degree `d` with `knots` over `c` (homogeneous points),
/// in parameter order, over the knot domain `[lo, hi]`: every knot of the domain, its ends too,
/// inserted until it repeats `d` times (Boehm). The ends matter for an open knot vector: without
/// them the first span keeps a control point off the curve. A clamped vector's ends already
/// repeat `d + 1` times, so inserting them there changes nothing. Exact up to rounding.
fn bezier_spans(knots: &[f64], c: &[HPoint], d: usize, (lo, hi): (f64, f64)) -> Option<Vec<Vec<HPoint>>> {
    let mut domain: Vec<f64> = knots.iter().copied().filter(|x| *x >= lo && *x <= hi).collect();
    domain.dedup();
    let (k, c) = bspline::insert_to_multiplicity(d, knots, c, &domain, d).ok()?;
    let mut spans = Vec::new();
    for i in d..c.len() {
        if k.get(i)? < k.get(i + 1)? {
            spans.push(c.get(i - d..=i)?.to_vec());
        }
    }
    Some(spans)
}

/// How far a span raised in degree may miss its lower-degree form and still be read as it, per
/// control point: relative to that point's own weight (times the span's largest plane coordinate
/// for x, y and z). Raising a degree and inserting knots are convex combinations of homogeneous
/// points with positive weights, so each point's rounding is about 1e-16 of its own weight (times
/// that size): 4e-16 on T-4688's projected rims, conics the kernel raised to cubics. A miss
/// within this moves the point it is read as by at most twice this of the span's size, however
/// small its weight (#34064: a miss of 2·10⁻¹² against a whole span's weight 1 moved an end
/// of weight 2·10⁻¹² by 1); a span truly of its degree misses by far more.
const RAISED_ROUNDOFF: f64 = 1e-12;

/// The homogeneous Bézier `span` of degree `n` as the one of degree `n - 1` it was raised from
/// (`P_i = i/n Q_(i-1) + (1 - i/n) Q_i`), when it is one to within [`RAISED_ROUNDOFF`]: the
/// lower points solved from the first `n` and the raised curve checked against every point,
/// the last too. `None` for a span below degree two, a weight that is not positive, or a span
/// not raised from a lower degree. With `whole`, the miss is held against the whole span's
/// largest point and weight instead of each point's own weight, and the weights are not looked
/// at: how a curve drawn in chords ([`crate::Curve::chords`]) was read.
fn lowered_exactly(span: &[HPoint], whole: bool) -> Option<Vec<HPoint>> {
    let n = span.len().checked_sub(1)?;
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let mut q = Vec::with_capacity(n);
    q.push(*span.first()?);
    for i in 1..n {
        let (fi, prev) = (i as f64, *q.last()?);
        q.push((*span.get(i)? * nf - prev * fi) * (1.0 / (nf - fi)));
    }
    let size = |p: &HPoint| p.x.abs().max(p.y.abs()).max(p.z.abs());
    let (mut scale, mut top) = (0.0_f64, 0.0_f64);
    for p in span {
        if !whole && !(p.w > 0.0 && p.w.is_finite()) {
            return None;
        }
        scale = scale.max(if whole { size(p) } else { size(p) / p.w });
        top = top.max(p.w.abs());
    }
    for (i, p) in span.iter().enumerate() {
        let fi = i as f64;
        let left = if i == 0 { HPoint::ZERO } else { *q.get(i - 1)? * (fi / nf) };
        let right = if i == n { HPoint::ZERO } else { *q.get(i)? * (1.0 - fi / nf) };
        let miss = left + right - *p;
        let (reach, weight) = if whole { (scale, top) } else { (scale * p.w, p.w) };
        if !(size(&miss) <= RAISED_ROUNDOFF * reach && miss.w.abs() <= RAISED_ROUNDOFF * weight) {
            return None;
        }
    }
    Some(q)
}

/// The factor taking the spline's homogeneous weights (its weights over the largest, as
/// [`Nurbs::homogeneous`] gives them) to the weights a piece or record carries: the spline's own
/// scale (the largest weight) when every weight lies within 10⁻⁹…10⁹, the range the kernel takes;
/// otherwise the scale whose least and largest weight are reciprocal (`√(top / low)` on the
/// homogeneous ones), which brings any ratio the spline check allows (up to 10¹²) within
/// 10⁻⁶…10⁶. A common factor of the weights leaves the curve and its parameter as they are.
fn weight_scale(weights: &[f64]) -> f64 {
    let (top, low) = weights.iter().fold((0.0_f64, f64::INFINITY), |(t, l), w| (t.max(*w), l.min(*w)));
    if low > 1e-9 && top < 1e9 { top } else { (top / low).sqrt() }
}

/// Whether a profile takes this conic: its weight within 10⁻⁹…10⁹ and its apex within 10⁹ of the
/// origin. A raised conic's middle weight is 0 for half an ellipse, whose end tangents are parallel
/// and meet nowhere, and near 0 it puts the apex far off; the span's own points lie by the curve.
fn held_by_a_profile(conic: &Seg2) -> bool {
    let Seg2::Conic { apex, w, .. } = *conic else { return false };
    w > 1e-9 && w < 1e9 && apex.x.abs() < 1e9 && apex.y.abs() < 1e9
}

/// The homogeneous span `span` (degree 3 to [`cad_values::MAX_BEZIER_DEGREE`]) as the rational
/// piece of its degree: its control points and their homogeneous weights times `scale` (from
/// [`weight_scale`]). A span's weights are convex combinations of the spline's, so they keep
/// within the spline's least and largest weight on that scale.
fn rational_piece(span: &[HPoint], scale: f64) -> Option<Seg2> {
    let n = u8::try_from(span.len().checked_sub(1)?).ok()?;
    if !(3..=cad_values::MAX_BEZIER_DEGREE).contains(&usize::from(n)) {
        return None;
    }
    let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
    let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
    for ((slot, weight), q) in p.iter_mut().zip(w.iter_mut()).zip(span) {
        if !(q.w > 0.0 && q.w.is_finite()) {
            return None;
        }
        let at = q.project()?;
        *slot = Vec2::new(at.x, at.y);
        *weight = q.w * scale;
    }
    Some(Seg2::Rational { n, p, w })
}

/// The Bézier pieces of the closed control spline of `degree` over `ctrl`: the closed uniform
/// B-spline with one piece per control point. The wrap takes the first `degree` points again
/// after the last, so the open uniform knot vector `0, 1, …, n + 2·degree` covers the `n` spans
/// of one turn over `[degree, n + degree]`. Piece `k` runs over the span starting at knot
/// `degree + k`, so the pieces join with the spline's own continuity around the closing point.
/// `None` for fewer than `degree + 1` points.
pub(crate) fn closed_control_beziers(ctrl: &[Vec2], degree: u8) -> Option<Vec<Vec<Vec2>>> {
    let d = usize::from(degree);
    let n = ctrl.len();
    if d == 0 || n < d + 1 {
        return None;
    }
    let wrapped: Vec<HPoint> = (0..n + d).map(|i| ctrl.get(i % n).map(|p| HPoint { x: p.x, y: p.y, z: 0.0, w: 1.0 })).collect::<Option<_>>()?;
    let knots: Vec<f64> = (0..=n + 2 * d).map(|i| i as f64).collect();
    let spans = bezier_spans(&knots, &wrapped, d, (d as f64, (n + d) as f64))?;
    let mut pieces: Vec<Vec<Vec2>> =
        spans.iter().map(|span| span.iter().map(|q| q.project().map(|v| Vec2::new(v.x, v.y))).collect::<Option<Vec<_>>>()).collect::<Option<_>>()?;
    // The last piece ends where the first begins: one point of the curve, reached from its two
    // ends by different roundings, so the joint is made the same point exactly.
    let first = *pieces.first()?.first()?;
    *pieces.last_mut()?.last_mut()? = first;
    Some(pieces)
}

impl Nurbs {
    /// The existing fit curve as exact control splines. Chord knots compact its C2 spans;
    /// very ill-conditioned joins retain their original Bezier controls instead.
    pub fn from_fit_points(points: &[Vec2], periodic: bool) -> Result<Vec<(Vec<Vec2>, Nurbs)>> {
        if !(2..=crate::MAX_SPLINE_POINTS).contains(&points.len()) || points.iter().any(|p| !p.is_finite()) {
            return bad("fit points must be finite and within the spline point limit");
        }
        solidcraft_kernel::curves::fit_splines(points, periodic, crate::MAX_SPLINE_POINTS)
            .map(|curves| curves.into_iter().map(|s| (s.points, Nurbs { knots: s.knots, weights: s.weights })).collect())
            .map_err(|e| SketchError::Invalid(e.to_string()))
    }

    /// Whether these knots and weights fit a control spline of `degree` over `n` points.
    pub fn check(&self, n: usize, degree: u8) -> Result<()> {
        solidcraft_kernel::curves::check_control(n, usize::from(degree), &self.knots, &self.weights, crate::MAX_SPLINE_POINTS)
            .map_err(|e| SketchError::Invalid(e.to_string()))
    }

    /// A weighted spline with no exact `Seg2` form, as a rational curve over [0, 1].
    /// Its weights as given, or brought into 10⁻⁹…10⁹ by a common factor (as [`rational_piece`]'s,
    /// [`weight_scale`]): a common weight scale preserves the shape and keeps the homogeneous
    /// coordinates finite.
    pub fn rational_record(&self, points: &[Vec2], degree: u8) -> Option<solidcraft_kernel::api::record::brep::Curve> {
        if degree == 2 || !self.weights.windows(2).any(|pair| pair[0] != pair[1]) {
            return None;
        }
        self.check(points.len(), degree).ok()?;
        let (lo, hi) = self.domain(points.len(), usize::from(degree))?;
        let knots = self.knots.iter().map(|t| (t - lo) / (hi - lo)).collect();
        // The spline's weights on the scale `weight_scale` gives the homogeneous points: each over
        // the largest first, then times that scale, so weights below the least normal number
        // (10⁻³¹⁰, a ratio of 2) don't overflow the factor taking them there; as given where
        // they need no scale.
        let (top, scale) = (self.weights.iter().copied().fold(0.0, f64::max), weight_scale(&self.weights));
        if !(top > 0.0 && top.is_finite() && scale > 0.0 && scale.is_finite()) {
            return None;
        }
        let homogeneous: Vec<[f64; 4]> = points
            .iter()
            .zip(&self.weights)
            .map(|(p, w)| {
                let w = if scale == top { *w } else { w / top * scale };
                [p.x * w, p.y * w, 0.0, w]
            })
            .collect();
        if !homogeneous.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        Some(solidcraft_kernel::api::record::brep::Curve::RationalSpline { knots, homogeneous })
    }

    /// The control points with a common homogeneous weight normalization.
    fn homogeneous(&self, p: &[Vec2]) -> Vec<HPoint> {
        solidcraft_kernel::curves::homogeneous_controls(p, &self.weights)
            .unwrap_or_default()
            .into_iter()
            .map(|[x, y, z, w]| HPoint { x, y, z, w })
            .collect()
    }

    /// The knot domain `[lo, hi]` for `n` points of `degree`.
    fn domain(&self, n: usize, degree: usize) -> Option<(f64, f64)> {
        Some((*self.knots.get(degree)?, *self.knots.get(n)?))
    }

    /// The same curve run the other way: negate and reverse the knots and reverse weights
    /// (the points reverse with them). Reflection about zero preserves every knot exactly,
    /// including intervals too narrow to survive subtraction from a large domain endpoint.
    pub fn reversed(&self) -> Nurbs {
        let (knots, weights) = solidcraft_kernel::curves::reversed_metadata(&self.knots, &self.weights);
        Nurbs { knots, weights }
    }

    /// The point of the spline over `p` (of `degree`) at `t` in [0, 1] across its knot domain.
    /// `None` when the knots don't fit the points.
    pub fn point(&self, p: &[Vec2], degree: u8, t: f64) -> Option<Vec2> {
        self.check(p.len(), degree).ok()?;
        let d = usize::from(degree);
        let (lo, hi) = self.domain(p.len(), d)?;
        self.eval(&self.homogeneous(p), d, lo + (hi - lo) * t.clamp(0.0, 1.0))
    }

    /// The point at knot parameter `u` of the spline of degree `d` over the homogeneous points
    /// `h` (de Boor), the knots already checked.
    fn eval(&self, h: &[HPoint], d: usize, u: f64) -> Option<Vec2> {
        let k = &self.knots;
        let n = h.len();
        // The span holding u: the last knot ≤ u that starts a non-empty span.
        let mut s = d;
        while s + 1 < n && k.get(s + 1).is_some_and(|x| *x <= u) {
            s += 1;
        }
        let mut c: Vec<HPoint> = h.get(s - d..=s)?.to_vec();
        for r in 1..=d {
            for j in (r..=d).rev() {
                let i = s + j - d;
                let (a, b) = (k.get(i).copied()?, k.get(i + d + 1 - r).copied()?);
                let alpha = if b > a { (u - a) / (b - a) } else { 0.0 };
                c[j] = c[j - 1] * (1.0 - alpha) + c[j] * alpha;
            }
        }
        let q = c.get(d)?.project()?;
        Some(Vec2::new(q.x, q.y))
    }

    /// The Bézier spans of the spline over `p`, homogeneous, in parameter order (see
    /// [`bezier_spans`]).
    fn spans(&self, p: &[Vec2], degree: u8) -> Option<Vec<Vec<HPoint>>> {
        self.check(p.len(), degree).ok()?;
        let d = usize::from(degree);
        let (lo, hi) = self.domain(p.len(), d)?;
        bezier_spans(&self.knots, &self.homogeneous(p), d, (lo, hi))
    }

    /// A point or the complete line interval when every control lies on one line
    /// within affine-map roundoff. `None` retains a genuinely two-dimensional curve.
    pub fn linear_image(&self, p: &[Vec2], degree: u8, roundoff: f64) -> Result<Option<[Vec2; 2]>> {
        self.check(p.len(), degree)?;
        solidcraft_kernel::curves::linear_image(p, usize::from(degree), &self.knots, &self.weights, roundoff)
            .map_err(|e| SketchError::Invalid(e.to_string()))
    }

    /// The spline over `p` as its exact [`Seg2`] pieces, one a knot span: Béziers; for a
    /// rational spline, conics where a span is one, of degree two or raised from it (a conic's
    /// edge the kernel carries as a cubic, T-4688), lines at degree one (weights only move the
    /// parameter along a straight span), and rational Béziers of the spline's degree otherwise
    /// (#34064): also for a raised conic whose middle weight a profile's conic cannot hold (0 for
    /// half an ellipse), and as two or more for a span that ends where it starts, as a segment of a
    /// profile ends apart from its start ([`cad_geom::rational_piece::opened`]). `None` for knots
    /// that do not fit the points.
    pub fn segs(&self, p: &[Vec2], degree: u8) -> Option<Vec<Seg2>> {
        self.segs_as(p, degree, false)
    }

    /// [`Nurbs::segs`], or with `chords` ([`crate::Curve::chords`]) as designs saved before the
    /// rational pieces read them: a rational spline has pieces only where every span is a conic,
    /// and `None` leaves it to its polyline.
    pub(crate) fn segs_as(&self, p: &[Vec2], degree: u8, chords: bool) -> Option<Vec<Seg2>> {
        let spans = self.spans(p, degree)?;
        let rational = self.weights.windows(2).any(|w| w[0] != w[1]);
        let scale = weight_scale(&self.weights);
        let flat = |q: &HPoint| q.project().map(|v| Vec2::new(v.x, v.y));
        let pieces: Vec<Seg2> = spans
            .iter()
            .map(|span| {
                if !rational {
                    let pts: Vec<Vec2> = span.iter().map(flat).collect::<Option<_>>()?;
                    return solidcraft_geom::bezier(&pts);
                }
                if let [a, b] = span.as_slice() {
                    if chords {
                        return None;
                    }
                    return Some(Seg2::Line { a: flat(a)?, b: flat(b)? });
                }
                let mut h = span.clone();
                while h.len() > 3 {
                    match lowered_exactly(&h, chords) {
                        Some(lower) => h = lower,
                        None if chords => return None,
                        None => return rational_piece(span, scale),
                    }
                }
                // The conic ends on the span's own last point: the check above holds the lowered
                // one within rounding of it, and the next span starts on it exactly.
                if !chords && let (Some(last), Some(end)) = (h.last_mut(), span.last()) {
                    *last = *end;
                }
                let [a, apex, b] = h.as_slice() else { return None };
                let w = apex.w / (a.w * b.w).sqrt();
                let conic = || (w.is_finite() && w > 0.0).then_some(Seg2::Conic { a: flat(a)?, apex: flat(apex)?, b: flat(b)?, w });
                if chords || span.len() == 3 {
                    return conic();
                }
                conic().filter(held_by_a_profile).or_else(|| rational_piece(span, scale))
            })
            .collect::<Option<_>>()?;
        if chords || !rational {
            return Some(pieces);
        }
        Some(
            pieces
                .into_iter()
                .flat_map(|piece| match piece {
                    Seg2::Rational { .. } => cad_geom::rational_piece::opened(&piece, crate::profiles::MERGE_TOL),
                    _ => vec![piece],
                })
                .collect(),
        )
    }

    /// The spline over `p`, sampled evenly within each knot span.
    pub fn polyline(&self, p: &[Vec2], degree: u8) -> Vec<Vec2> {
        let d = usize::from(degree);
        let Some((lo, hi)) = self.check(p.len(), degree).ok().and_then(|()| self.domain(p.len(), d)) else { return Vec::new() };
        let mut breaks: Vec<f64> = self.knots.iter().copied().filter(|x| *x >= lo && *x <= hi).collect();
        breaks.dedup();
        let h = self.homogeneous(p);
        let mut out = Vec::with_capacity(breaks.len() * SPAN_SAMPLES + 1);
        for w in breaks.windows(2) {
            for i in 0..SPAN_SAMPLES {
                out.extend(self.eval(&h, d, w[0] + (w[1] - w[0]) * i as f64 / SPAN_SAMPLES as f64));
            }
        }
        out.extend(self.eval(&h, d, hi));
        out
    }

    /// Points along the spline over `p` for chords within `tol` of it, and a distance it leaves them by at
    /// most: more than `tol` only when a knot span needs more than [`MAX_SPAN_CHORDS`]. Each span is
    /// followed by itself, so what a short one does isn't stepped over. `None` when the knots don't fit
    /// the points.
    pub fn chords(&self, p: &[Vec2], degree: u8, tol: f64) -> Option<(Vec<Vec2>, f64)> {
        let (mut out, mut left) = (Vec::new(), 0.0_f64);
        for span in self.spans(p, degree)? {
            let (points, off) = cad_geom::bezier::bezier_chords(&span, tol, MAX_SPAN_CHORDS)?;
            // A span starts where the one before it ended.
            out.extend(points.iter().skip(usize::from(!out.is_empty())).map(|q| Vec2::new(q.x, q.y)));
            left = left.max(off);
        }
        (!out.is_empty()).then_some((out, left))
    }
}

impl crate::Sketch {
    /// Every spline's own knots and weights fit it: on an open control spline, the right count,
    /// clamped, with positive weights (a loaded design is checked before it is used).
    pub fn validate_spline_knots(&self) -> Result<()> {
        for curve in &self.curves {
            if let crate::CurveKind::Spline { pts, control, degree, periodic, nurbs: Some(nurbs), .. } = &curve.kind {
                if !*control || *periodic {
                    return bad("only an open control spline has its own knots");
                }
                nurbs.check(pts.len(), *degree)?;
            }
        }
        Ok(())
    }
}
