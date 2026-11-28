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
//! projection; the two agree where the drop converges. No recursion.

use crate::curve::curve::Curve as KCurve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::{interp_given_params, interp_knot_vector};
use crate::nurbs::knots::{KnotVector, Side};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

use super::{dist, dist_to_segment, finite, unit, CrossFace, FaceFrame, NetCurve};

const OP: &str = "nurbs::network::sources";

/// Most pieces of one chain.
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
    /// No pieces, or more than [`MAX_CHAIN_CURVES`].
    Count,
    /// Pieces that do not meet end to end.
    Apart,
    /// A curve of no length.
    NoLength,
    /// A curve that cannot be evaluated.
    NotEvaluated,
    /// A point that is not a finite number.
    NotFinite,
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

/// A piece of a chain: a kernel curve over a directed interval of its parameter.
pub struct Piece {
    /// The curve.
    pub curve: KCurve,
    /// The interval, from where the chain enters the piece to where it leaves it.
    pub interval: [f64; 2],
}

/// The point `f` (0 to 1) of the way along a piece.
fn along(k: &Kernel, p: &Piece, f: f64) -> Option<Vec3> {
    let [a, z] = p.interval;
    let t = a + (z - a) * f.clamp(0.0, 1.0);
    let q = p.curve.evaluate_point(k, t).ok()?;
    finite(q).then_some(q)
}

/// The tangent of a piece at the fraction `f` of the way along it, in the chain's direction.
fn tangent(k: &Kernel, p: &Piece, f: f64) -> Option<Vec3> {
    let [a, z] = p.interval;
    let t = a + (z - a) * f.clamp(0.0, 1.0);
    let d = p.curve.evaluate(k, t, 1, f >= 1.0, true).ok()?;
    let d1 = *d.get(1)?;
    Some(if z < a { -d1 } else { d1 })
}

/// Curves run end to end by length: a point a fraction of the way along a piece is at that
/// fraction of its interval.
pub struct CurveChain<'k> {
    k: &'k Kernel,
    pieces: Vec<Piece>,
    starts: Vec<f64>,
    total: f64,
    sharpest: Option<(Vec3, f64)>,
}

impl<'k> CurveChain<'k> {
    /// The chain of `pieces`, measured by `measure`. `sketch` pieces must meet end to end
    /// within [`SKETCH_GAP`], and name the joint where they turn most when the chain cannot be
    /// fitted.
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
        if pieces.is_empty() || pieces.len() > MAX_CHAIN_CURVES {
            return Ok(Err(SourceRefusal::Count));
        }
        if sketch {
            for w in pieces.windows(2) {
                if let [p, q] = w {
                    let (Some(end), Some(start)) = (along(k, p, 1.0), along(k, q, 0.0)) else {
                        return Ok(Err(SourceRefusal::NotEvaluated));
                    };
                    if dist(end, start) > SKETCH_GAP {
                        return Ok(Err(SourceRefusal::Apart));
                    }
                }
            }
        }
        let mut starts = Vec::new();
        let mut total = 0.0;
        for p in &pieces {
            starts.push(total);
            let length = match measure {
                Measure::Exact => {
                    let [a, z] = p.interval;
                    let range = Extent1d::from_min_max(a.min(z), a.max(z));
                    p.curve.length(k, &range, 1e-12)?
                }
                Measure::Sampled => {
                    let mut pts = Vec::new();
                    for i in 0..=EDGE_SAMPLES {
                        match along(k, p, i as f64 / EDGE_SAMPLES as f64) {
                            Some(q) => pts.push(q),
                            None => return Ok(Err(SourceRefusal::NotEvaluated)),
                        }
                    }
                    pts.windows(2)
                        .filter_map(|w| match w {
                            [a, b] => Some(dist(*a, *b)),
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
        along(self.k, self.pieces.get(i)?, local)
    }

    fn sharpest_joint(&self) -> Option<(Vec3, f64)> {
        self.sharpest
    }

    fn joints(&self) -> Vec<f64> {
        self.starts.iter().skip(1).map(|s| s / self.total).collect()
    }
}

/// A 3D polyline followed smoothly: a cubic through its points by chord length (fewer points, a
/// lower degree; a long one resampled first).
pub struct Polyline {
    curve: Curve,
    end: f64,
}

impl Polyline {
    /// The curve through `pts`.
    ///
    /// # Errors
    ///
    /// Those of the interpolation.
    pub fn new(pts: &[Vec3]) -> Result<std::result::Result<Polyline, SourceRefusal>> {
        let mut clean: Vec<Vec3> = Vec::new();
        for p in pts {
            if !finite(*p) {
                return Ok(Err(SourceRefusal::NotFinite));
            }
            if clean.last().is_none_or(|q| dist(*q, *p) > 1e-9) {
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
                params.push(params.last().copied().unwrap_or(0.0) + dist(*a, *b));
            }
        }
        let end = params.last().copied().unwrap_or(0.0);
        let degree = (pts.len() - 1).min(3);
        let knots = interp_knot_vector(&params, degree)?;
        let curve = interp_given_params(&pts, &params, &KnotVector::from_slice(&knots)?, degree)?;
        Ok(Ok(Polyline { curve, end }))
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
}

/// At most `max` points evenly along a polyline by arc length, its ends kept.
fn resample(pts: &[Vec3], max: usize) -> Vec<Vec3> {
    if pts.len() <= max || max < 2 {
        return pts.to_vec();
    }
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        if let [a, b] = w {
            cum.push(cum.last().copied().unwrap_or(0.0) + dist(*a, *b));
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
        let [_, su, sv, suv, suu, svv] = s.evaluate_2nd_derivatives(k, uv, false, false).ok()?;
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
