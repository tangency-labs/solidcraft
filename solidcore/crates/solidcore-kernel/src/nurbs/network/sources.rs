//! The curves and faces of a curve-network surface ([`super::network_surface`]) on the kernel's
//! geometry: a chain of curves run end to end ([`CurveChain`]), a smooth curve through 3D points
//! ([`Polyline`]), and the faces beside a chain of a body's open edges ([`EdgeFaces`], for G1
//! and G2 conditions).
//!
//! Upstream: none (not upstream; solidcore-native). Moved from SolidCraft's
//! `crates/kernel/src/boundary_network.rs` with the curve-network surface (#23840): each source
//! measures and evaluates its curves as that file did, on the kernel's curves and surfaces.
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`CurveChain`]  | none     |
//! | [`Polyline`]    | none     |
//! | [`EdgeFaces`]   | none     |
//!
//! Deviations: none (no upstream counterpart). A face's foot is found by the kernel's
//! [`Surface::drop_point`] from the last foot, where the SolidCraft copy used its own
//! projection; the two agree where the drop converges. A piece is the kernel's curve
//! ([`curve_from_parameters`]), except a traced intersection curve, which the kernel cannot make
//! from its numbers: that one is evaluated by its definition ([`CurveEval`]), as the SolidCraft
//! copy evaluated every edge. No recursion.

use crate::curve::curve::{Curve as KCurve, CurveKind};
use crate::curve::from_parameters::from_parameters as curve_from_parameters;
use crate::error::{Result, SolidError};
use crate::eval::{Curve as CurveRecord, CurveEval, EvalError, Surface as SurfaceRecord};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::{interp_given_params, interp_knot_vector};
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::nurbs_crv::CrvPieces;
use crate::surface::from_parameters::from_parameters as surface_from_parameters;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

use super::{dist_to_segment, finite, unit, CrossFace, FaceFrame, NetCurve};

const OP: &str = "nurbs::network::sources";

/// Most pieces of one chain of sketch curves. A chain of a body's edges has no limit here: the
/// network refuses any curve of more than its `MAX_JOINTS` joints (1024,
/// [`super::NetworkSurfaceRefusal::TooManyPieces`]). This limit is below that one, so the network
/// never refuses a chain of sketch curves for its pieces.
pub const MAX_CHAIN_CURVES: usize = 1000;
/// Most points a curve through 3D points follows (a longer list is resampled).
pub const MAX_WIRE_POINTS: usize = 400;
/// How far apart two pieces of a sketch chain may end and still meet (mm).
const SKETCH_GAP: f64 = 1e-6;
/// Samples of an edge along which it is measured, and found nearest a point.
const EDGE_SAMPLES: usize = 16;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Why a source of a network cannot be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRefusal {
    /// No pieces, or more than [`MAX_CHAIN_CURVES`] sketch curves.
    Count,
    /// Pieces that do not meet end to end.
    Apart,
    /// A curve of no length.
    NoLength,
    /// A curve that cannot be evaluated.
    NotEvaluated,
    /// A point that is not a finite number.
    NotFinite,
    /// A curve the kernel cannot make from its numbers, and why.
    Refused(&'static str),
    /// A face beside an edge that the kernel cannot make from its numbers, and why.
    FaceRefused(&'static str),
    /// Points no smooth curve can be found through, and why.
    NotFollowed(&'static str),
}

/// Why an error stops a source: its reason for a refusal of the input, `None` for a signal the
/// caller must see (a cancel, the fuel running out, a preparation needed).
fn refusal_reason(e: &SolidError) -> Option<&'static str> {
    match e {
        SolidError::Cancelled { .. }
        | SolidError::OutOfFuel { .. }
        | SolidError::PreparationRequired { .. } => None,
        SolidError::InvalidInput { reason, .. }
        | SolidError::Unsupported { reason, .. }
        | SolidError::PortInvariant { reason, .. } => Some(reason),
        SolidError::Degenerate { .. } => Some("degenerate geometry"),
        SolidError::NotConverged { .. } => Some("a solve did not converge"),
        _ => Some("the kernel refuses it"),
    }
}

/// The reason of an evaluator's refusal of a curve.
fn eval_reason(e: &EvalError) -> &'static str {
    match e {
        EvalError::Unsupported(_) => "a kind the evaluator does not take",
        EvalError::Invalid(_) => "invalid geometry",
        EvalError::TooLarge(_) => "too large",
        _ => "it cannot be evaluated",
    }
}

/// How a chain measures its pieces: by their exact lengths (sketch curves), or along
/// [`EDGE_SAMPLES`] samples of each (a body's edges).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// Each piece's length.
    Exact,
    /// The length of the polyline through samples of each piece.
    Sampled,
}

/// The curve of a piece: the kernel's, or a traced intersection curve by its definition.
pub enum PieceCurve {
    /// The kernel's curve, on the kernel's parameter.
    Kernel(Box<KCurve>),
    /// A traced intersection curve (which the kernel cannot make from its numbers), on its
    /// record's parameter: the point of both surfaces in the plane through its leader's point
    /// normal to the leader there ([`CurveEval`]).
    Traced(CurveEval),
}

/// A piece of a chain: a curve over a directed interval of its parameter.
pub struct Piece {
    /// The curve.
    pub curve: PieceCurve,
    /// The interval, from where the chain enters the piece to where it leaves it.
    pub interval: [f64; 2],
}

impl Piece {
    /// The record curve `record` over `interval` (the record's parameter, from where the chain
    /// enters it to where it leaves it): the kernel's curve ([`curve_from_parameters`]), or a
    /// traced intersection curve by its definition.
    ///
    /// # Errors
    ///
    /// The kernel's signals (a cancel, the fuel running out); a curve it refuses is
    /// [`SourceRefusal::Refused`], an interval that is not finite
    /// [`SourceRefusal::NotEvaluated`].
    pub fn of_record(
        k: &Kernel,
        record: &CurveRecord,
        interval: [f64; 2],
    ) -> Result<std::result::Result<Piece, SourceRefusal>> {
        let [a, z] = interval;
        if !(a.is_finite() && z.is_finite()) {
            return Ok(Err(SourceRefusal::NotEvaluated));
        }
        if let CurveRecord::SurfaceIntersection { .. } = record {
            return Ok(match CurveEval::new(record) {
                Ok(c) => Ok(Piece {
                    curve: PieceCurve::Traced(c),
                    interval,
                }),
                Err(e) => Err(SourceRefusal::Refused(eval_reason(&e))),
            });
        }
        let made = match curve_from_parameters(k, record, [a.min(z), a.max(z)]) {
            Ok(made) => made,
            Err(e) => {
                return match refusal_reason(&e) {
                    Some(why) => Ok(Err(SourceRefusal::Refused(why))),
                    None => Err(e),
                }
            }
        };
        let (lo, hi) = (made.interval.min(), made.interval.max());
        Ok(Ok(Piece {
            curve: PieceCurve::Kernel(Box::new(made.curve)),
            interval: if z < a { [hi, lo] } else { [lo, hi] },
        }))
    }

    /// The point at the parameter `t`.
    fn at(&self, k: &Kernel, t: f64) -> Option<Vec3> {
        let q = match &self.curve {
            PieceCurve::Kernel(c) => c.evaluate_point(k, t).ok()?,
            PieceCurve::Traced(c) => c.point(t)?,
        };
        finite(q).then_some(q)
    }

    /// The parameters strictly inside the interval, in the chain's direction, where the
    /// kernel's curve has a knot of full multiplicity (at least its degree: a rational
    /// quadratic arc past a quarter turn has one at each quarter, a body's circle edge at each
    /// quarter of its frame). The curve's parameter changes pace there, and its derivatives jump.
    /// None for a traced curve or a kernel curve with no knots of its own (a line).
    ///
    /// # Errors
    ///
    /// Those of reading the knots.
    fn breaks(&self) -> Result<Vec<f64>> {
        let PieceCurve::Kernel(c) = &self.curve else {
            return Ok(Vec::new());
        };
        let spline = match c.kind() {
            CurveKind::BSpline(b) => b,
            CurveKind::Ellipse(e) => e.base(),
            _ => return Ok(Vec::new()),
        };
        let [a, z] = self.interval;
        let (lo, hi) = (a.min(z), a.max(z));
        let degree = spline.degree()?;
        let (knots, mults) = spline.knots(None)?;
        let mut out: Vec<f64> = knots
            .iter()
            .zip(&mults)
            .filter(|(t, m)| **m >= degree && **t > lo && **t < hi)
            .map(|(t, _)| *t)
            .collect();
        if z < a {
            out.reverse();
        }
        Ok(out)
    }

    /// The heights of the piece over a plane ([`NetCurve::heights`]): bounds from its control
    /// points; of a curve without any that bound it, those of [`TRACED_HEIGHTS`] points.
    fn heights(&self, k: &Kernel, origin: Vec3, normal: Vec3, slack: f64) -> Option<[f64; 2]> {
        if let PieceCurve::Kernel(c) = &self.curve {
            if let Some(pieces) = c.pieces() {
                let hull = |part: &Extent1d| pieces.hull_points(part);
                let bounds = heights_over(&hull, self.interval, origin, normal, slack);
                if bounds.is_some() {
                    return bounds;
                }
            }
        }
        let mut out = [f64::INFINITY, f64::NEG_INFINITY];
        for i in 0..=TRACED_HEIGHTS {
            let p = along(k, self, f64::from(i) / f64::from(TRACED_HEIGHTS))?;
            let h = (p - origin).dot(normal);
            out = [out[0].min(h), out[1].max(h)];
        }
        Some(out)
    }

    /// The first derivative at the parameter `t`; at a knot, of the span above `t` where
    /// `above`, else of the span below it. (The kernel's `from_left` takes the span that
    /// starts at `t`, [`Side::Left`].)
    fn derivative(&self, k: &Kernel, t: f64, above: bool) -> Option<Vec3> {
        match &self.curve {
            PieceCurve::Kernel(c) => c.evaluate(k, t, 1, above, true).ok()?.get(1).copied(),
            PieceCurve::Traced(c) => c.parameter_derivs(t).map(|(_, d1)| d1),
        }
    }
}

/// Most pieces a curve is halved into for its heights. Past it a piece's hull stands for it, which
/// is wider than the piece and never narrower.
const MAX_HEIGHT_PIECES: usize = 1 << 16;
/// Points of a traced curve its heights are read at: it has no control points that bound it.
const TRACED_HEIGHTS: u32 = 256;

/// Points whose convex hull holds a curve over a part of it, each with the error bound of its
/// coordinates; the first and last are on the curve.
type Hull<'a> = dyn Fn(&Extent1d) -> Option<Vec<(Vec3, f64)>> + 'a;

/// The least and the greatest height over the plane through `origin` with unit normal `normal` of
/// a curve over `[a, z]` ([`NetCurve::heights`]). A part whose hull reaches more than `slack` past
/// the heights found on the curve is halved.
fn heights_over(
    hull: &Hull,
    [a, z]: [f64; 2],
    origin: Vec3,
    normal: Vec3,
    slack: f64,
) -> Option<[f64; 2]> {
    let height = |p: Vec3| (p - origin).dot(normal);
    let mut on = [f64::INFINITY, f64::NEG_INFINITY];
    let mut all = on;
    let mut error = 0.0_f64;
    let mut parts = vec![[a.min(z), a.max(z)]];
    let mut left = MAX_HEIGHT_PIECES;
    while let Some([lo, hi]) = parts.pop() {
        let points = hull(&Extent1d::from_min_max(lo, hi))?;
        for (p, _) in points.first().into_iter().chain(points.last()) {
            on = [on[0].min(height(*p)), on[1].max(height(*p))];
        }
        let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
        for (p, e) in &points {
            let h = height(*p);
            if !h.is_finite() {
                return None;
            }
            reach = [reach[0].min(h), reach[1].max(h)];
            error = error.max(*e);
        }
        let middle = lo + (hi - lo) * 0.5;
        let past = reach[0] < on[0] - slack || reach[1] > on[1] + slack;
        if past && left > 0 && middle > lo && middle < hi {
            left -= 1;
            parts.push([middle, hi]);
            parts.push([lo, middle]);
        } else {
            all = [all[0].min(reach[0]), all[1].max(reach[1])];
        }
    }
    // an error of each coordinate moves the height by at most their sum
    let error = error * (normal.x.abs() + normal.y.abs() + normal.z.abs());
    (all[0] <= all[1]).then_some([all[0] - error, all[1] + error])
}

/// The point `f` (0 to 1) of the way along a piece.
fn along(k: &Kernel, p: &Piece, f: f64) -> Option<Vec3> {
    span_point(k, p, p.interval, f)
}

/// The point `f` (0 to 1) of the way along the span `[a, z]` of a piece.
fn span_point(k: &Kernel, p: &Piece, [a, z]: [f64; 2], f: f64) -> Option<Vec3> {
    p.at(k, a + (z - a) * f.clamp(0.0, 1.0))
}

/// The tangent of a piece at the fraction `f` of the way along it, in the chain's direction.
/// At a knot it is taken on the side the piece covers: above the knot where the chain enters a
/// piece that runs toward higher parameters or leaves one that runs toward lower ones, below
/// it otherwise.
fn tangent(k: &Kernel, p: &Piece, f: f64) -> Option<Vec3> {
    let [a, z] = p.interval;
    let t = a + (z - a) * f.clamp(0.0, 1.0);
    let d1 = p.derivative(k, t, (f < 1.0) != (z < a))?;
    Some(if z < a { -d1 } else { d1 })
}

/// Curves run end to end by length, each piece in spans between its knots of full multiplicity
/// ([`Piece::breaks`]): a point a fraction of the way along a span is at that fraction of its
/// interval, and each span ends a joint ([`NetCurve::joints`]).
pub struct CurveChain<'k> {
    k: &'k Kernel,
    pieces: Vec<Piece>,
    /// Each span: its piece and its interval in the chain's direction.
    spans: Vec<(usize, [f64; 2])>,
    /// The length of the chain at the start of each span.
    starts: Vec<f64>,
    total: f64,
    sharpest: Option<(Vec3, f64)>,
}

impl<'k> CurveChain<'k> {
    /// The chain of `pieces`, measured by `measure`. `sketch` pieces are at most
    /// [`MAX_CHAIN_CURVES`], must meet end to end within [`SKETCH_GAP`], and name the joint where
    /// they turn most when the chain cannot be fitted. A traced piece has no exact length here:
    /// measured [`Measure::Exact`] it is refused as not evaluated (a sketch has none).
    ///
    /// # Errors
    ///
    /// Those of measuring a piece.
    pub fn new(
        k: &'k Kernel,
        pieces: Vec<Piece>,
        measure: Measure,
        sketch: bool,
    ) -> Result<std::result::Result<CurveChain<'k>, SourceRefusal>> {
        if pieces.is_empty() || (sketch && pieces.len() > MAX_CHAIN_CURVES) {
            return Ok(Err(SourceRefusal::Count));
        }
        if sketch {
            for w in pieces.windows(2) {
                if let [p, q] = w {
                    let (Some(end), Some(start)) = (along(k, p, 1.0), along(k, q, 0.0)) else {
                        return Ok(Err(SourceRefusal::NotEvaluated));
                    };
                    if end.distance(start) > SKETCH_GAP {
                        return Ok(Err(SourceRefusal::Apart));
                    }
                }
            }
        }
        let mut spans = Vec::new();
        for (i, p) in pieces.iter().enumerate() {
            let [a, z] = p.interval;
            let mut from = a;
            for t in p.breaks()?.into_iter().chain([z]) {
                spans.push((i, [from, t]));
                from = t;
            }
        }
        let mut starts = Vec::new();
        let mut total = 0.0;
        for &(i, interval) in &spans {
            let Some(p) = pieces.get(i) else {
                return Err(bad("a span's piece"));
            };
            starts.push(total);
            let length = match measure {
                Measure::Exact => {
                    let PieceCurve::Kernel(c) = &p.curve else {
                        return Ok(Err(SourceRefusal::NotEvaluated));
                    };
                    let [a, z] = interval;
                    let range = Extent1d::from_min_max(a.min(z), a.max(z));
                    c.length(k, &range, 1e-12)?
                }
                Measure::Sampled => {
                    let mut pts = Vec::new();
                    for j in 0..=EDGE_SAMPLES {
                        match span_point(k, p, interval, j as f64 / EDGE_SAMPLES as f64) {
                            Some(q) => pts.push(q),
                            None => return Ok(Err(SourceRefusal::NotEvaluated)),
                        }
                    }
                    pts.windows(2)
                        .filter_map(|w| match w {
                            [a, b] => Some(a.distance(*b)),
                            _ => None,
                        })
                        .sum()
                }
            };
            total += length;
        }
        if !(total > 0.0 && total.is_finite()) {
            return Ok(Err(SourceRefusal::NoLength));
        }
        let mut sharpest: Option<(Vec3, f64)> = None;
        if sketch {
            for w in pieces.windows(2) {
                if let [p, q] = w {
                    let (Some(a), Some(b), Some(at)) =
                        (tangent(k, p, 1.0), tangent(k, q, 0.0), along(k, p, 1.0))
                    else {
                        continue;
                    };
                    let Ok(angle) = a.angle_between(b) else {
                        continue;
                    };
                    if sharpest.is_none_or(|(_, most)| angle > most) {
                        sharpest = Some((at, angle));
                    }
                }
            }
        }
        Ok(Ok(CurveChain {
            k,
            pieces,
            spans,
            starts,
            total,
            sharpest,
        }))
    }
}

impl NetCurve for CurveChain<'_> {
    fn point(&mut self, t: f64) -> Option<Vec3> {
        let at = t.clamp(0.0, 1.0) * self.total;
        let i = self.starts.partition_point(|s| *s <= at).saturating_sub(1);
        let start = *self.starts.get(i)?;
        let end = self.starts.get(i + 1).copied().unwrap_or(self.total);
        let local = if end > start {
            ((at - start) / (end - start)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let &(piece, interval) = self.spans.get(i)?;
        span_point(self.k, self.pieces.get(piece)?, interval, local)
    }

    fn sharpest_joint(&self) -> Option<(Vec3, f64)> {
        self.sharpest
    }

    fn joints(&self) -> Vec<f64> {
        self.starts.iter().skip(1).map(|s| s / self.total).collect()
    }

    fn heights(&self, origin: Vec3, normal: Vec3, slack: f64) -> Option<[f64; 2]> {
        let mut out = [f64::INFINITY, f64::NEG_INFINITY];
        for p in &self.pieces {
            let [low, high] = p.heights(self.k, origin, normal, slack)?;
            out = [out[0].min(low), out[1].max(high)];
        }
        Some(out)
    }
}

/// A 3D polyline followed smoothly: a cubic through its points by chord length (fewer points, a
/// lower degree; a long one resampled first).
pub struct Polyline {
    curve: Curve,
    end: f64,
}

impl Polyline {
    /// The curve through `pts`. An interpolation the kernel refuses is
    /// [`SourceRefusal::NotFollowed`].
    ///
    /// # Errors
    ///
    /// The kernel's signals (a cancel, the fuel running out).
    pub fn new(pts: &[Vec3]) -> Result<std::result::Result<Polyline, SourceRefusal>> {
        let mut clean: Vec<Vec3> = Vec::new();
        for p in pts {
            if !finite(*p) {
                return Ok(Err(SourceRefusal::NotFinite));
            }
            if clean.last().is_none_or(|q| q.distance(*p) > 1e-9) {
                clean.push(*p);
            }
        }
        let pts = resample(&clean, MAX_WIRE_POINTS);
        if pts.len() < 2 {
            return Ok(Err(SourceRefusal::NoLength));
        }
        let mut params = vec![0.0];
        for w in pts.windows(2) {
            if let [a, b] = w {
                params.push(params.last().copied().unwrap_or(0.0) + a.distance(*b));
            }
        }
        let end = params.last().copied().unwrap_or(0.0);
        let degree = (pts.len() - 1).min(3);
        let made = interp_knot_vector(&params, degree).and_then(|knots| {
            interp_given_params(&pts, &params, &KnotVector::from_slice(&knots)?, degree)
        });
        match made {
            Ok(curve) => Ok(Ok(Polyline { curve, end })),
            Err(e) => match refusal_reason(&e) {
                Some(why) => Ok(Err(SourceRefusal::NotFollowed(why))),
                None => Err(e),
            },
        }
    }
}

impl NetCurve for Polyline {
    fn point(&mut self, t: f64) -> Option<Vec3> {
        let q = self
            .curve
            .eval(t.clamp(0.0, 1.0) * self.end, Side::Left)
            .ok()?;
        finite(q).then_some(q)
    }

    fn heights(&self, origin: Vec3, normal: Vec3, slack: f64) -> Option<[f64; 2]> {
        let pieces = CrvPieces::new(&self.curve)?;
        let hull = |part: &Extent1d| pieces.hull_points(part);
        heights_over(&hull, [0.0, self.end], origin, normal, slack)
    }
}

/// At most `max` points evenly along a polyline by arc length, its ends kept.
fn resample(pts: &[Vec3], max: usize) -> Vec<Vec3> {
    if pts.len() <= max || max < 2 {
        return pts.to_vec();
    }
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        if let [a, b] = w {
            cum.push(cum.last().copied().unwrap_or(0.0) + a.distance(*b));
        }
    }
    let total = cum.last().copied().unwrap_or(0.0);
    (0..max)
        .filter_map(|i| {
            let at = total * i as f64 / (max - 1) as f64;
            let j = cum
                .partition_point(|c| *c <= at)
                .saturating_sub(1)
                .min(pts.len().saturating_sub(2));
            let (c0, c1) = (*cum.get(j)?, *cum.get(j + 1)?);
            let w = if c1 > c0 {
                ((at - c0) / (c1 - c0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (p, q) = (*pts.get(j)?, *pts.get(j + 1)?);
            Some(p + (q - p) * w)
        })
        .collect()
}

/// One edge of a chain beside its face: the edge, its face's surface, and whether the face's
/// loop runs the edge the way the chain does (`along`).
pub struct EdgeSide {
    /// The edge's curve over its interval in the chain's direction.
    pub edge: Piece,
    /// The face's surface.
    pub surface: Surface,
    /// Whether the face's loop runs the edge the way the chain does.
    pub along: bool,
}

struct Side3 {
    pts: Vec<Vec3>,
    surface: Surface,
    along: bool,
    hint: Option<Point2>,
}

/// The faces along a chain of a body's open edges: their frames and second fundamental forms
/// where a network surface meets them (G1 and G2 conditions).
pub struct EdgeFaces<'k> {
    k: &'k Kernel,
    sides: Vec<Side3>,
}

impl EdgeSide {
    /// The edge `edge` beside the face of the record surface `surface` over its `domain`
    /// (`[[u0, u1], [v0, v1]]`), `along` as [`EdgeSide::along`]: the kernel's surface
    /// ([`surface_from_parameters`]).
    ///
    /// # Errors
    ///
    /// The kernel's signals (a cancel, the fuel running out); a surface it refuses is
    /// [`SourceRefusal::FaceRefused`].
    pub fn of_record(
        k: &Kernel,
        edge: Piece,
        surface: &SurfaceRecord,
        domain: [[f64; 2]; 2],
        along: bool,
    ) -> Result<std::result::Result<EdgeSide, SourceRefusal>> {
        match surface_from_parameters(k, surface, domain) {
            Ok((surface, _)) => Ok(Ok(EdgeSide {
                edge,
                surface,
                along,
            })),
            Err(e) => match refusal_reason(&e) {
                Some(why) => Ok(Err(SourceRefusal::FaceRefused(why))),
                None => Err(e),
            },
        }
    }
}

impl<'k> EdgeFaces<'k> {
    /// The faces beside `sides`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for no sides.
    pub fn new(
        k: &'k Kernel,
        sides: Vec<EdgeSide>,
    ) -> Result<std::result::Result<EdgeFaces<'k>, SourceRefusal>> {
        if sides.is_empty() {
            return Err(bad("no edges beside a condition"));
        }
        let mut out = Vec::new();
        for s in sides {
            let mut pts = Vec::new();
            for i in 0..=EDGE_SAMPLES {
                match along(k, &s.edge, i as f64 / EDGE_SAMPLES as f64) {
                    Some(q) => pts.push(q),
                    None => return Ok(Err(SourceRefusal::NotEvaluated)),
                }
            }
            out.push(Side3 {
                pts,
                surface: s.surface,
                along: s.along,
                hint: None,
            });
        }
        Ok(Ok(EdgeFaces { k, sides: out }))
    }
}

/// The distance from `p` to the polyline `pts`, and the nearest segment's direction.
fn nearest(pts: &[Vec3], p: Vec3) -> Option<(f64, Vec3)> {
    pts.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((dist_to_segment(p, *a, *b), *b - *a)),
            _ => None,
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
}

impl CrossFace for EdgeFaces<'_> {
    fn frame(&mut self, at: Vec3, tangent: Vec3) -> Option<FaceFrame> {
        // The edge nearest the point, and the chain's direction along it there.
        let k = self.k;
        let side = self
            .sides
            .iter_mut()
            .filter_map(|s| nearest(&s.pts, at).map(|n| (n, s)))
            .min_by(|x, y| x.0 .0.total_cmp(&y.0 .0))
            .map(|(n, s)| (n.1, s));
        let (chain_dir, side) = side?;
        let s = &side.surface;
        let domain = s.natural_uv_domain_with_nurb(k).ok()?;
        let drop = |guess: Option<Point2>| {
            s.drop_point::<NoObject>(
                k,
                at,
                &domain,
                &DropPointOptions {
                    guess_uv: guess,
                    ..DropPointOptions::default()
                },
            )
            .ok()
            .filter(|d| d.success)
            .map(|d| d.result_uv)
        };
        let uv = drop(side.hint).or_else(|| drop(None))?;
        side.hint = Some(uv);
        // The surface's own derivatives: where a first one vanishes (a pole, a cone's apex) the
        // face has no normal from them, and the frame is refused there, as the SolidCraft copy
        // refused it. (`Surface::evaluate_2nd_derivatives` would put short stand-ins there.)
        let flags = EvaluateFlags {
            u_side: Side::Right,
            v_side: Side::Right,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let d = s.evaluate(k, uv, 2, 2, flags).ok()?;
        let at = |i: usize, j: usize| d.get(i).and_then(|r| r.get(j)).copied();
        let (su, sv, suv, suu, svv) = (at(1, 0)?, at(0, 1)?, at(1, 1)?, at(2, 0)?, at(0, 2)?);
        let normal = unit(su.cross(sv))?;
        // The face's loop runs counter-clockwise about its surface's normal, so the face lies to
        // the left of it: outward is the loop's direction × the normal.
        let wire = if side.along { chain_dir } else { -chain_dir };
        let outward = unit(wire.cross(normal))?;
        // The second fundamental form, in the basis of the tangent asked about and outward.
        let t = unit(tangent - normal * tangent.dot(normal))?;
        let b = unit(outward - t * outward.dot(t))?;
        let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = e * g - f * f;
        if !super::gt(det.abs(), 1e-24) {
            return None;
        }
        // II(w, w) = L·α² + 2M·αβ + N·β² for w = α·S_u + β·S_v, with L, M, N the surface's
        // second derivatives along its unit normal (do Carmo, §3-3): exact, rational surfaces
        // included, and with nothing sampled beyond the edge, where the face's domain ends.
        let (l, m, nn) = (suu.dot(normal), suv.dot(normal), svv.dot(normal));
        let ii = |w: Vec3| -> Option<f64> {
            let (p, q) = (w.dot(su), w.dot(sv));
            let (alpha, beta) = ((p * g - q * f) / det, (q * e - p * f) / det);
            let out = l * alpha * alpha + 2.0 * m * alpha * beta + nn * beta * beta;
            out.is_finite().then_some(out)
        };
        let (tt, bb) = (ii(t)?, ii(b)?);
        let tb = (ii(t + b)? - tt - bb) / 2.0;
        let form = [tt, tb, bb];
        form.iter().all(|x| x.is_finite()).then_some(FaceFrame {
            normal,
            outward: b,
            form,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::Frame;
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn near(a: Vec3, b: Vec3, tol: f64) -> bool {
        a.distance(b) <= tol
    }

    fn line(k: &Kernel, a: [f64; 3], b: [f64; 3]) -> Piece {
        let record = CurveRecord::Line { start: a, end: b };
        Piece::of_record(k, &record, [0.0, 1.0]).unwrap().unwrap()
    }

    /// Two lines end to end, 10 and 5 long, at a right angle: a point a fraction of the way is
    /// that fraction of the length along them, the joint is at 10/15, and it turns by π/2.
    #[test]
    fn a_chain_of_two_lines_runs_by_length() {
        let k = Kernel::default();
        let pieces = vec![
            line(&k, [0.0; 3], [10.0, 0.0, 0.0]),
            line(&k, [10.0, 0.0, 0.0], [10.0, 5.0, 0.0]),
        ];
        let mut chain = CurveChain::new(&k, pieces, Measure::Exact, true)
            .unwrap()
            .unwrap();
        assert!(near(chain.point(0.5).unwrap(), v(7.5, 0.0, 0.0), 1e-12));
        assert!(near(chain.point(0.8).unwrap(), v(10.0, 2.0, 0.0), 1e-12));
        assert!(near(chain.point(1.0).unwrap(), v(10.0, 5.0, 0.0), 1e-12));
        let joints = chain.joints();
        assert!(joints.len() == 1 && (joints[0] - 10.0 / 15.0).abs() < 1e-12);
        let (at, angle) = chain.sharpest_joint().unwrap();
        assert!(near(at, v(10.0, 0.0, 0.0), 1e-12));
        assert!((angle - FRAC_PI_2).abs() < 1e-12, "{angle}");
    }

    /// A half circle of radius 1 as a rational quadratic of two spans (a double knot at its
    /// quarter): a joint there, halfway along, and each span run by its own fraction, so the
    /// quarter and three quarters of the way are at 45° and 135° (each span is symmetric).
    #[test]
    fn a_half_circle_has_a_joint_at_its_quarter() {
        let k = Kernel::default();
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let record = CurveRecord::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [1.0, 0.0, 0.0, 1.0],
                [w, w, 0.0, w],
                [0.0, 1.0, 0.0, 1.0],
                [-w, w, 0.0, w],
                [-1.0, 0.0, 0.0, 1.0],
            ],
        };
        let half = Piece::of_record(&k, &record, [0.0, 1.0]).unwrap().unwrap();
        let mut chain = CurveChain::new(&k, vec![half], Measure::Exact, true)
            .unwrap()
            .unwrap();
        let joints = chain.joints();
        assert!(
            joints.len() == 1 && (joints[0] - 0.5).abs() < 1e-9,
            "{joints:?}"
        );
        assert!(near(chain.point(0.25).unwrap(), v(w, w, 0.0), 1e-12));
        assert!(near(chain.point(0.75).unwrap(), v(-w, w, 0.0), 1e-12));
    }

    /// A degree-one spline with a full knot at 0.5, from (0, 0, 0) to (1, 0, 0) to (1, 1, 0).
    /// Over [0.5, 0] the chain enters it at the knot, at (1, 0, 0), and runs toward the origin:
    /// its tangent there is the lower span's, −x, not the upper span's, −y. Over [0, 0.5] it
    /// leaves at the knot along +x, and over [0.5, 1] it enters there along +y.
    #[test]
    fn a_piece_takes_its_tangent_on_its_own_side_of_a_knot() {
        let k = Kernel::default();
        let record = CurveRecord::Spline {
            knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            points: vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        };
        let piece = |interval: [f64; 2]| Piece::of_record(&k, &record, interval).unwrap().unwrap();
        let unit_of = |d: Option<Vec3>| d.map(|d| d / d.length()).unwrap();
        let back = piece([0.5, 0.0]);
        // the knot is inside the kernel's curve: above it the curve runs along +y, below it
        // along +x
        let knot = back.interval[0];
        assert!(near(
            unit_of(back.derivative(&k, knot, true)),
            v(0.0, 1.0, 0.0),
            1e-9
        ));
        assert!(near(
            unit_of(back.derivative(&k, knot, false)),
            v(1.0, 0.0, 0.0),
            1e-9
        ));
        for f in [0.0, 1.0] {
            assert!(
                near(unit_of(tangent(&k, &back, f)), v(-1.0, 0.0, 0.0), 1e-9),
                "{f}"
            );
        }
        assert!(near(
            unit_of(tangent(&k, &piece([0.0, 0.5]), 1.0)),
            v(1.0, 0.0, 0.0),
            1e-9
        ));
        assert!(near(
            unit_of(tangent(&k, &piece([0.5, 1.0]), 0.0)),
            v(0.0, 1.0, 0.0),
            1e-9
        ));
        assert!(near(
            unit_of(tangent(&k, &piece([1.0, 0.5]), 1.0)),
            v(0.0, -1.0, 0.0),
            1e-9
        ));
    }

    /// Sketch pieces that miss each other by more than the sketch gap are refused; a chain of
    /// sketch pieces is at most [`MAX_CHAIN_CURVES`] long, a chain of edges has no such limit.
    #[test]
    fn sketch_chains_meet_end_to_end_and_are_capped() {
        let k = Kernel::default();
        let apart = vec![
            line(&k, [0.0; 3], [10.0, 0.0, 0.0]),
            line(&k, [10.0, 1e-3, 0.0], [10.0, 5.0, 0.0]),
        ];
        let r = CurveChain::new(&k, apart, Measure::Exact, true).unwrap();
        assert_eq!(r.err(), Some(SourceRefusal::Apart));
        let many = |k: &Kernel| -> Vec<Piece> {
            (0..=MAX_CHAIN_CURVES)
                .map(|i| line(k, [i as f64, 0.0, 0.0], [i as f64 + 1.0, 0.0, 0.0]))
                .collect()
        };
        let r = CurveChain::new(&k, many(&k), Measure::Exact, true).unwrap();
        assert_eq!(r.err(), Some(SourceRefusal::Count));
        let mut edges = CurveChain::new(&k, many(&k), Measure::Sampled, false)
            .unwrap()
            .unwrap();
        let end = (MAX_CHAIN_CURVES + 1) as f64;
        assert!(near(edges.point(1.0).unwrap(), v(end, 0.0, 0.0), 1e-9));
        assert_eq!(edges.joints().len(), MAX_CHAIN_CURVES);
    }

    /// A piece over an interval that is not finite is not evaluated (the min and max of a NaN
    /// would drop it); a traced intersection curve is evaluated by its definition: here the
    /// line where the planes z = 0 and x = y meet, traced from a leader 0.001 off it, whose
    /// normal plane at t meets that line at (10t + 0.0005, 10t + 0.0005, 0).
    #[test]
    fn pieces_refuse_a_nan_interval_and_trace_an_intersection() {
        let k = Kernel::default();
        let record = CurveRecord::Line {
            start: [0.0; 3],
            end: [1.0, 0.0, 0.0],
        };
        for interval in [[f64::NAN, 1.0], [0.0, f64::NAN], [0.0, f64::INFINITY]] {
            let r = Piece::of_record(&k, &record, interval).unwrap();
            assert_eq!(r.err(), Some(SourceRefusal::NotEvaluated));
        }
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let traced = CurveRecord::SurfaceIntersection {
            surfaces: [
                Box::new(SurfaceRecord::Plane {
                    origin: [0.0; 3],
                    u_axis: [1.0, 0.0, 0.0],
                    v_axis: [0.0, 1.0, 0.0],
                }),
                Box::new(SurfaceRecord::Plane {
                    origin: [0.0; 3],
                    u_axis: [h, h, 0.0],
                    v_axis: [0.0, 0.0, 1.0],
                }),
            ],
            leader: Box::new(CurveRecord::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[0.0, 0.001, 0.0], [10.0, 10.001, 0.0]],
            }),
            tolerance: 1e-6,
        };
        let p = Piece::of_record(&k, &traced, [0.0, 1.0]).unwrap().unwrap();
        assert!(matches!(p.curve, PieceCurve::Traced(_)));
        for f in [0.0, 0.25, 1.0] {
            let want = 10.0 * f + 0.0005;
            assert!(near(along(&k, &p, f).unwrap(), v(want, want, 0.0), 1e-9));
        }
        let d = tangent(&k, &p, 0.5).unwrap();
        assert!(near(d / d.length(), v(h, h, 0.0), 1e-9), "{d:?}");
    }

    /// Collinear points are followed by the straight line through them, by chord length; a
    /// point that is not finite is refused.
    #[test]
    fn a_polyline_of_collinear_points_is_their_line() {
        let pts = [
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(3.0, 0.0, 0.0),
            v(6.0, 0.0, 0.0),
        ];
        let mut p = Polyline::new(&pts).unwrap().unwrap();
        for t in [0.0, 0.1, 0.5, 0.9, 1.0] {
            assert!(near(p.point(t).unwrap(), v(6.0 * t, 0.0, 0.0), 1e-12));
        }
        let bad = [v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 0.0)];
        assert_eq!(
            Polyline::new(&bad).unwrap().err(),
            Some(SourceRefusal::NotFinite)
        );
    }

    fn faces<'k>(
        k: &'k Kernel,
        edge: Piece,
        s: &SurfaceRecord,
        d: [[f64; 2]; 2],
        along: bool,
    ) -> EdgeFaces<'k> {
        let side = EdgeSide::of_record(k, edge, s, d, along).unwrap().unwrap();
        EdgeFaces::new(k, vec![side]).unwrap().unwrap()
    }

    /// The flat face y ∈ [−10, 0] of z = 0 along its edge on the x axis, its loop running the
    /// edge from x = 10 to 0: normal +z, outward +y (away from the face), and no curvature.
    #[test]
    fn the_frame_of_a_plane() {
        let k = Kernel::default();
        let plane = SurfaceRecord::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let edge = line(&k, [0.0; 3], [10.0, 0.0, 0.0]);
        let mut f = faces(&k, edge, &plane, [[0.0, 10.0], [-10.0, 0.0]], false);
        let frame = f.frame(v(5.0, 0.0, 0.0), v(1.0, 0.0, 0.0)).unwrap();
        assert!(near(frame.normal, v(0.0, 0.0, 1.0), 1e-12));
        assert!(near(frame.outward, v(0.0, 1.0, 0.0), 1e-12));
        assert!(
            frame.form.iter().all(|x| x.abs() < 1e-12),
            "{:?}",
            frame.form
        );
    }

    /// A cylinder of radius 10 about the x axis, the face below its edge along (x, 10, 0) (u from
    /// −π/2 to 0): normal +y, outward +z, straight along the edge (II(t, t) = 0) and bending
    /// toward the axis across it (II(b, b) = −1/10).
    #[test]
    fn the_frame_of_a_cylinder() {
        let k = Kernel::default();
        let cylinder = SurfaceRecord::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [0.0, 1.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 10.0,
        };
        let edge = line(&k, [0.0, 10.0, 0.0], [10.0, 10.0, 0.0]);
        let mut f = faces(&k, edge, &cylinder, [[-FRAC_PI_2, 0.0], [0.0, 10.0]], true);
        for x in [1.0, 5.0, 9.0] {
            let frame = f.frame(v(x, 10.0, 0.0), v(1.0, 0.0, 0.0)).unwrap();
            assert!(near(frame.normal, v(0.0, 1.0, 0.0), 1e-9), "{frame:?}");
            assert!(near(frame.outward, v(0.0, 0.0, 1.0), 1e-9), "{frame:?}");
            let [tt, tb, bb] = frame.form;
            assert!(tt.abs() < 1e-9 && tb.abs() < 1e-9, "{:?}", frame.form);
            assert!((bb + 0.1).abs() < 1e-9, "{:?}", frame.form);
        }
    }

    /// A sphere's face (its NURBS form, as a body holds it) along a meridian that ends at the
    /// pole: the frame is the sphere's partway, and refused at the pole, where the surface's
    /// first derivative along the longitude vanishes and it has no normal from them.
    #[test]
    fn the_frame_of_a_sphere_is_refused_at_its_pole() {
        let k = Kernel::default();
        let sphere = SurfaceRecord::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let (form, domain) =
            crate::eval::form::surface(&sphere, [[0.0, FRAC_PI_2], [0.0, FRAC_PI_2]]).unwrap();
        let meridian = CurveRecord::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 10.0,
        };
        let edge = Piece::of_record(&k, &meridian, [0.0, FRAC_PI_2])
            .unwrap()
            .unwrap();
        let mut f = faces(&k, edge, &form, domain, false);
        let (s, c) = (
            crate::math::det::sin(FRAC_PI_4),
            crate::math::det::cos(FRAC_PI_4),
        );
        let mid = v(10.0 * c, 0.0, 10.0 * s);
        let frame = f.frame(mid, v(-s, 0.0, c)).unwrap();
        assert!(
            (frame.normal.dot(mid / 10.0).abs() - 1.0).abs() < 1e-9,
            "{frame:?}"
        );
        assert!(f.frame(v(0.0, 0.0, 10.0), v(-1.0, 0.0, 0.0)).is_none());
    }
}
