//! Offset of a curve along a face: the curve whose every point is a given distance from a source
//! curve on the face, measured along the face. Each point is the end of the geodesic (the
//! straightest path on the surface) of that length leaving the source square to it, so the band
//! between the source and its offset has the same width along the face everywhere.
//!
//! The geometry is scx's: `scx_surface::geodesic_offset`, on the face's surface over its uv box. It
//! integrates the geodesic equation in the surface's own (u, v) with its metric, fits a cubic
//! B-spline through the geodesics' ends and measures it against the geodesic shot at the middle of
//! every span, doubling the stations until that deviation is within the tolerance. On a plane the
//! geodesics are straight lines (the ordinary offset); on a developable face (a cylinder, cone or
//! extrusion) they unroll to straight lines, so the ends are where the offset in the unrolled flat
//! maps back to.
//!
//! This module picks the source (the face's edge nearest a point, with the side the face is on;
//! or curves lying on the face, with the side a point is on), calls the kernel, and cuts the
//! result to the face: the kernel keeps the geodesics on the face's surface box, and the parts of
//! the offset outside the face's own boundary (its trims, as the isoparametric curves read them)
//! are cut off at that boundary. An offset that leaves the face everywhere, a source not on the
//! face, and the kernel's refusals (a geodesic leaving the surface, a singular point, an offset
//! that folds over itself, a fit past the tolerance) are refused.

use scx_curve::Curve;
use scx_num::extent1d::Extent1d;
use scx_num::extent2d::Extent2d;
use scx_num::units::Length;
use scx_surface::{GeodesicOffsetError, Side as OffsetSide, Surface};
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::iso::FaceTrims;
use crate::{KernelError, Result};

/// Points along a curve the source and the offset are read at.
const SAMPLES: usize = 128;
/// The points along an edge (less one) that vote on which side of it the face is.
const SIDE_VOTES: usize = 32;
/// Bisection steps that find where the offset crosses the face's boundary.
const EDGE_STEPS: usize = 48;

/// What the offset is taken from.
#[derive(Clone, Copy, Debug)]
pub enum OffsetFrom<'a> {
    /// The face's edge nearest the point.
    Edge(Vec3),
    /// Curves lying on the face, each its exact scx curve on its interval.
    Curves(&'a [(Curve, [f64; 2])]),
}

/// An offset of a curve along a face ([`offset_on_face`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FaceOffset {
    /// The offset curve's pieces, each its scx curve on its interval, in the source's order.
    pub curves: Vec<(Curve, [f64; 2])>,
    /// The largest distance (mm) found between the curves and the ends of geodesics shot between
    /// the ones they were made through: measured, not proved.
    pub deviation: f64,
    /// The offset was cut where it left the face's boundary.
    pub clipped: bool,
    /// From an edge: the edge's point nearest the point asked, where the link finds the edge
    /// again next time (so it follows the edge as the model changes).
    pub edge_at: Option<Vec3>,
    /// From curves: the side of them that was asked for (before any flip), which
    /// [`OffsetToward::Side`] asks for again wherever the curves go. None from an edge, and where
    /// a point lies on the left of some of the curves and on the right of others.
    pub side: Option<CurveSide>,
}

/// A side of a curve lying on a face, seen along the curve's direction with the normal of the
/// face's surface (`S_u x S_v`) pointing up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveSide {
    Left,
    Right,
}

/// The side of curves lying on a face that their offset goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OffsetToward {
    /// The side of each curve that this point of the face is on.
    Point(Vec3),
    /// This side of every curve, which stays the same side however the curves move.
    Side(CurveSide),
}

impl From<Vec3> for OffsetToward {
    fn from(point: Vec3) -> Self {
        Self::Point(point)
    }
}

/// One source curve on its range, and the side to offset to.
struct Source {
    curve: Curve,
    range: [f64; 2],
    side: OffsetSide,
}

/// A face's surface over its uv box: what scx's geodesic offset runs on.
struct OnSurface<'a> {
    surface: &'a Surface,
    domain: Extent2d,
}

/// An offset scx made: the curve and the largest deviation it measured.
struct Made {
    curve: Curve,
    deviation: f64,
}

impl OnSurface<'_> {
    /// `curve` over `range` offset `distance` along the surface to `side`, within `tolerance`.
    fn offset(
        &self,
        curve: &Curve,
        range: [f64; 2],
        distance: f64,
        side: OffsetSide,
        tolerance: f64,
    ) -> std::result::Result<Made, GeodesicOffsetError> {
        let interval = Extent1d::new(range[0], range[1]).ok_or(GeodesicOffsetError::Interval)?;
        crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            scx_surface::geodesic_offset(
                self.surface,
                &self.domain,
                curve,
                interval,
                Length::from_mm(distance),
                side,
                Length::from_mm(tolerance),
                &mut budget,
                cx.stop,
            )
            .map(|o| Made { curve: o.curve, deviation: o.worst.mm() })
        })
    }
}

/// The offset of `from` on face `face` of `body` by `distance` (mm, > 0) measured along the face,
/// within `tolerance` mm. From a face's edge the offset goes into the face; from curves lying on
/// the face it goes to the side `toward` (a point on the face) lies on. See the module notes for
/// what is cut and what is refused.
pub fn offset_on_face(body: &Body, face: usize, from: OffsetFrom<'_>, distance: f64, toward: Vec3, tolerance: f64) -> Result<FaceOffset> {
    offset_on_face_to(body, face, from, distance, toward, tolerance, false)
}

/// [`offset_on_face`], to the side of curves lying on the face that `toward` gives (the side a
/// point is on, or a side named by the curves' own direction), or to the other side when `flip`
/// (`toward` stays what was picked; the offset goes the other way). From a face's edge the offset
/// always goes into the face, so `toward` is not read and `flip` is refused there.
pub fn offset_on_face_to(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: impl Into<OffsetToward>,
    tolerance: f64,
    flip: bool,
) -> Result<FaceOffset> {
    if flip && matches!(from, OffsetFrom::Edge(_)) {
        return Err(KernelError::Invalid(
            "offset curve: from an edge of the face the curve always goes into the face; Flip is for a curve lying on the face".into(),
        ));
    }
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance must be a positive number".into()));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the tolerance must be a positive number".into()));
    }
    let trims = FaceTrims::new(body, face)?;
    let brep = body.scx()?;
    let f = brep.face(body.face_id(face)?).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let domain = f.uv_box().ok_or_else(|| KernelError::Failed("offset curve: the face has no bounded uv box".into()))?;
    let sheet = OnSurface { surface: f.surface(), domain };
    let size = body.size().max(1e-9);
    let on = OnFace { trims: &trims, accept: size * 1e-6 + 1e-6, eps: trims.widths(size * 1e-6 + 1e-7) };
    let mut edge_at = None;
    let mut picked = None;
    let sources = match from {
        OffsetFrom::Edge(at) => {
            let (mut s, on_edge) = edge_source(body, face, at, size)?;
            s.side = on.edge_side(&s, &sheet, (size * 1e-3).min(0.5 * distance))?;
            edge_at = Some(on_edge);
            vec![s]
        }
        OffsetFrom::Curves(curves) => {
            if curves.is_empty() {
                return Err(KernelError::Invalid("offset curve: no curve to offset".into()));
            }
            let toward = toward.into();
            let mut out = Vec::new();
            let mut sides = Vec::new();
            for (curve, range) in curves {
                on.check_on_face(curve, *range)?;
                let side = match toward {
                    OffsetToward::Point(point) => curve_side(curve, *range, &sheet, point, distance, size, on.accept)?,
                    OffsetToward::Side(side) => side,
                };
                sides.push(side);
                let side = match (flip, side) {
                    (false, CurveSide::Left) | (true, CurveSide::Right) => OffsetSide::Left,
                    (false, CurveSide::Right) | (true, CurveSide::Left) => OffsetSide::Right,
                };
                out.push(Source { curve: curve.clone(), range: *range, side });
            }
            picked = sides.first().copied().filter(|first| sides.iter().all(|side| side == first));
            out
        }
    };
    let mut out = FaceOffset { curves: Vec::new(), deviation: 0.0, clipped: false, edge_at, side: picked };
    for s in sources {
        let offset = |range: [f64; 2]| sheet.offset(&s.curve, range, distance, s.side, tolerance);
        let offsets = match offset(s.range) {
            Ok(o) => vec![(o, s.range)],
            // Some geodesics leave the face's surface: the runs of the source whose geodesics stay.
            Err(GeodesicOffsetError::LeavesSurface) => {
                out.clipped = true;
                staying_runs(&s, &sheet, distance)?.into_iter().map(|r| offset(r).map(|o| (o, r)).map_err(refused)).collect::<Result<Vec<_>>>()?
            }
            Err(e) => return Err(refused(e)),
        };
        // The offset is on the source's own parameters.
        for (o, range) in offsets {
            out.deviation = out.deviation.max(o.deviation);
            // The offset is a fit within `tolerance` of the geodesics' ends, which lie on the
            // surface: its points are read on the face with that much room.
            let (pieces, clipped) = on.cut(&o.curve, range, tolerance)?;
            out.clipped |= clipped;
            out.curves.extend(pieces.into_iter().map(|r| (o.curve.clone(), r)));
        }
    }
    if out.curves.is_empty() {
        return Err(KernelError::Invalid(format!("offset curve: at {distance} mm the offset runs off the face everywhere; use a smaller distance")));
    }
    Ok(out)
}

/// Runs of the source probed along it.
const PROBES: usize = 32;

/// The parts of the source whose geodesics stay on the face's surface: the source probed at
/// [`PROBES`] + 1 points (scx's offset of a sliver of it there), each change between
/// staying and leaving found by bisection, each run pulled in by a millionth of the source's range
/// at an end found so. Empty when every probe leaves.
fn staying_runs(s: &Source, sheet: &OnSurface<'_>, distance: f64) -> Result<Vec<[f64; 2]>> {
    let [a, b] = s.range;
    let sliver = (b - a) * 1e-6;
    let stays = |t: f64| -> Result<bool> {
        let r = if t + sliver <= b { [t, t + sliver] } else { [t - sliver, t] };
        match sheet.offset(&s.curve, r, distance, s.side, distance) {
            Ok(_) => Ok(true),
            Err(GeodesicOffsetError::LeavesSurface) => Ok(false),
            Err(e) => Err(refused(e)),
        }
    };
    let at = |k: usize| probe(s.range, k);
    let mut valid = Vec::with_capacity(PROBES + 1);
    for k in 0..=PROBES {
        valid.push(stays(at(k))?);
    }
    let edge = |out: f64, inn: f64| -> Result<f64> {
        let (mut out, mut inn) = (out, inn);
        for _ in 0..EDGE_STEPS / 2 {
            let mid = 0.5 * (out + inn);
            if stays(mid)? { inn = mid } else { out = mid }
        }
        // Pulled in, so the run's own end stays too.
        Ok(inn + (out - inn).signum() * -sliver)
    };
    let mut runs = Vec::new();
    let mut k = 0;
    while k <= PROBES {
        if !valid.get(k).copied().unwrap_or(false) {
            k += 1;
            continue;
        }
        let start = k;
        while valid.get(k + 1).copied().unwrap_or(false) {
            k += 1;
        }
        let lo = if start == 0 { a } else { edge(at(start - 1), at(start))? };
        let hi = if k == PROBES { b } else { edge(at(k + 1), at(k))? };
        if hi > lo {
            runs.push([lo, hi]);
        }
        k += 1;
    }
    Ok(runs)
}

/// The `k`th of the [`PROBES`] + 1 probes over `range`, its ends exactly the range's own (in
/// floating point `a + (b - a)` need not be `b`: over [-0.1, 0.2] it is 0.20000000000000004,
/// past the curve's interval).
pub(crate) fn probe([a, b]: [f64; 2], k: usize) -> f64 {
    if k >= PROBES { b } else { a + (b - a) * k as f64 / PROBES as f64 }
}

fn refused(e: GeodesicOffsetError) -> KernelError {
    match e {
        GeodesicOffsetError::Distance | GeodesicOffsetError::Tolerance | GeodesicOffsetError::Interval => {
            KernelError::Invalid("offset curve: the kernel does not take this curve or distance".into())
        }
        GeodesicOffsetError::LeavesSurface => KernelError::Invalid("offset curve: a geodesic leaves the surface".into()),
        GeodesicOffsetError::Singular => KernelError::Invalid("offset curve: the surface is singular on the offset's way".into()),
        GeodesicOffsetError::Folds => KernelError::Invalid(
            "offset curve: at this distance the offset folds over itself (the distance is past the curve's radius of curvature on the face); use a smaller distance".into(),
        ),
        GeodesicOffsetError::Winds => KernelError::Invalid(
            "offset curve: the distance winds round the face's surface too many times; use a smaller distance".into(),
        ),
        other => KernelError::Invalid(format!("offset curve: {other:?}")),
    }
}

/// The point of `curve` over `range` nearest `p`, and its distance; `None` where scx finds none.
fn closest(curve: &Curve, range: [f64; 2], p: Vec3) -> Option<(f64, Vec3)> {
    foot(curve, range, p).map(|(d, q, _)| (d, q))
}

/// [`closest`] with the point's parameter.
fn foot(curve: &Curve, range: [f64; 2], p: Vec3) -> Option<(f64, Vec3, f64)> {
    let domain = Extent1d::new(range[0], range[1])?;
    let q = crate::scx::point(p.into());
    crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        let inv = curve.invert_within(q, Some(&domain), &mut budget, cx.stop).ok()?;
        let foot = curve.foot_within(&domain, q, inv);
        Some((foot.distance, Vec3::from(foot.point.to_array()), foot.at))
    })
}

/// The point of `curve` at `t`.
fn point_at(curve: &Curve, t: f64) -> Option<Vec3> {
    let p = Vec3::from(curve.point(t).to_array());
    p.is_finite().then_some(p)
}

/// The face's edge nearest `at` (each edge's closest point to it over its whole interval, scx's),
/// on its interval, with the side the face lies on: the face is to the left of its loop's
/// direction about the surface's own normal, so to the left of the edge's curve where the loop
/// runs along it, else to the right. Also that closest point, where the link keeps the edge.
fn edge_source(body: &Body, face: usize, at: Vec3, size: f64) -> Result<(Source, Vec3)> {
    let brep = body.scx()?;
    let f = brep.face(body.face_id(face)?).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let mut best: Option<(f64, Vec3, Curve, [f64; 2], bool)> = None;
    for use_ in f.uses() {
        let scx_brep::EdgeShape::Curve { curve, interval } = use_.edge().shape() else { continue };
        let range = [interval.min(), interval.max()];
        let Some((d, p)) = closest(curve, range, at) else { continue };
        if best.as_ref().is_none_or(|(bd, ..)| d < *bd) {
            best = Some((d, p, curve.clone(), range, use_.sense() == scx_num::frame::Sense::Forward));
        }
    }
    let (d, p, curve, range, forward) = best.ok_or_else(|| KernelError::Invalid("offset curve: the face has no edges".into()))?;
    if d > size * 0.05 {
        return Err(KernelError::Invalid("offset curve: the edge point is not on an edge of the face".into()));
    }
    let side = if forward { OffsetSide::Left } else { OffsetSide::Right };
    Ok((Source { curve, range, side }, p))
}

/// The side of a curve on the face `toward` lies on: an offset by a small step to the left, and
/// whether its nearest point to `toward` is nearer than the curve's (each scx's closest point). A
/// point within `on` (the face's own tolerance) of the curve lies on it; the step is less than
/// the point's distance, so a point near the curve still has its side.
fn curve_side(curve: &Curve, range: [f64; 2], sheet: &OnSurface<'_>, toward: Vec3, distance: f64, size: f64, on: f64) -> Result<CurveSide> {
    let (here, at_foot, at) = foot(curve, range, toward).ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
    let on_curve = || KernelError::Invalid("offset curve: the side point lies on the curve; pick a point on the side to offset to".into());
    if here <= on {
        return Err(on_curve());
    }
    let step = (size * 1e-3).min(0.5 * distance).min(0.5 * here);
    let probes = [(OffsetSide::Left, [CurveSide::Left, CurveSide::Right]), (OffsetSide::Right, [CurveSide::Right, CurveSide::Left])];
    // Keep the whole curve whenever either side fits.
    let mut both_leave = true;
    for (probe, [nearer, farther]) in probes {
        let o = match sheet.offset(curve, range, step, probe, step * 1e-2) {
            Ok(o) => o,
            Err(GeodesicOffsetError::LeavesSurface) => continue,
            Err(_) if crate::blend::cancelled() => return Err(crate::watch::cancelled_error("offset curve")),
            Err(_) => {
                both_leave = false;
                continue;
            }
        };
        both_leave = false;
        let Some((there, _)) = closest(&o.curve, range, toward) else { continue };
        if (there - here).abs() <= step * 1e-3 {
            break;
        }
        return Ok(if there < here { nearer } else { farther });
    }
    if !both_leave {
        return Err(on_curve());
    }
    // At opposite edges both probes can leave the surface, one at each end (#40261). Then the ends
    // are pulled halfway toward the nearest parameter, so the probe still includes the foot, even
    // for a pick near an end. The foot may be an end, where the distance to the probe is mostly
    // along the curve, so the side is read across it: how far the point is from the foot in the
    // direction the probe moved.
    let [a, b] = range;
    let at = at.clamp(a.min(b), a.max(b));
    let span = [a.midpoint(at), b.midpoint(at)];
    for (probe, [nearer, farther]) in probes {
        let o = match sheet.offset(curve, span, step, probe, step * 1e-2) {
            Ok(o) => o,
            Err(_) if crate::blend::cancelled() => return Err(crate::watch::cancelled_error("offset curve")),
            Err(_) => continue,
        };
        use solidcraft_math::Vec3Geom as _;
        let Some(dir) = closest(&o.curve, span, at_foot).and_then(|(_, q)| (q - at_foot).normalized()) else { continue };
        let across = (toward - at_foot).dot(dir);
        if across.abs() <= on.max(step * 1e-3) {
            break;
        }
        return Ok(if across > 0.0 { nearer } else { farther });
    }
    Err(on_curve())
}

/// The face's trims, read for points on it.
struct OnFace<'a> {
    trims: &'a FaceTrims<'a>,
    /// How far from the surface a point may lie and still be on it (mm).
    accept: f64,
    /// The (u, v) widths of the boundary's tolerance.
    eps: [f64; 2],
}

impl OnFace<'_> {
    /// The side of an edge the face is on: the side whose offset by a small `step` along the
    /// whole edge lies in the face at more of [`SIDE_VOTES`] points spread along it inside its
    /// ends (the loop's guess on a tie), so a narrow place on the edge (a notch near it) does not
    /// decide; the boundary cut then keeps the parts where the offset fits.
    fn edge_side(&self, s: &Source, sheet: &OnSurface<'_>, step: f64) -> Result<OffsetSide> {
        let other = match s.side {
            OffsetSide::Left => OffsetSide::Right,
            OffsetSide::Right => OffsetSide::Left,
        };
        let votes = |side: OffsetSide, range: [f64; 2]| -> usize {
            let Ok(o) = sheet.offset(&s.curve, range, step, side, step * 1e-2) else { return 0 };
            let [lo, hi] = range;
            (1..SIDE_VOTES).filter(|&k| point_at(&o.curve, lo + (hi - lo) * k as f64 / SIDE_VOTES as f64).is_some_and(|p| self.inside(p))).count()
        };
        // The whole edge; where its offset leaves the surface on both sides, its middle half.
        let [a, b] = s.range;
        for range in [s.range, [a + 0.25 * (b - a), b - 0.25 * (b - a)]] {
            let (guess, against) = (votes(s.side, range), votes(other, range));
            if guess > 0 || against > 0 {
                return Ok(if against > guess { other } else { s.side });
            }
        }
        Err(KernelError::Invalid("offset curve: the face lies on neither side of the edge".into()))
    }

    fn inside(&self, p: Vec3) -> bool {
        self.inside_within(p, 0.0)
    }

    /// [`Self::inside`] for a point that may lie up to `slack` mm further off the surface.
    fn inside_within(&self, p: Vec3, slack: f64) -> bool {
        self.trims.uv_of(p, self.accept + slack).is_some_and(|uv| self.trims.contains(uv, self.eps))
    }

    /// Refused unless the curve lies on the face at every sample.
    fn check_on_face(&self, curve: &Curve, [a, b]: [f64; 2]) -> Result<()> {
        if !(a.is_finite() && b.is_finite() && b > a) {
            return Err(KernelError::Invalid("offset curve: the curve's interval is empty".into()));
        }
        for k in 0..=SAMPLES {
            let p = point_at(curve, a + (b - a) * k as f64 / SAMPLES as f64)
                .ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
            if !self.inside(p) {
                return Err(KernelError::Invalid(format!("offset curve: the curve is not on the face (at {:.4}, {:.4}, {:.4})", p.x, p.y, p.z)));
            }
        }
        Ok(())
    }

    /// The parts of `curve` over `[a, b]` inside the face, each cut where it crosses the face's
    /// boundary (found by bisection between samples), and whether anything was cut off. The
    /// curve lies within `slack` mm of the surface.
    fn cut(&self, curve: &Curve, [a, b]: [f64; 2], slack: f64) -> Result<(Vec<[f64; 2]>, bool)> {
        let at = |k: usize| a + (b - a) * k as f64 / SAMPLES as f64;
        let inside = |t: f64| point_at(curve, t).is_some_and(|p| self.inside_within(p, slack));
        let valid: Vec<bool> = (0..=SAMPLES).map(|k| inside(at(k))).collect();
        let edge = |out: f64, inn: f64| {
            let (mut out, mut inn) = (out, inn);
            for _ in 0..EDGE_STEPS {
                let mid = 0.5 * (out + inn);
                if inside(mid) { inn = mid } else { out = mid }
            }
            inn
        };
        let mut pieces = Vec::new();
        let mut k = 0;
        while k <= SAMPLES {
            if !valid.get(k).copied().unwrap_or(false) {
                k += 1;
                continue;
            }
            let start = k;
            while valid.get(k + 1).copied().unwrap_or(false) {
                k += 1;
            }
            let lo = if start == 0 { a } else { edge(at(start - 1), at(start)) };
            let hi = if k == SAMPLES { b } else { edge(at(k + 1), at(k)) };
            if hi > lo {
                pieces.push([lo, hi]);
            }
            k += 1;
        }
        Ok((pieces, valid.iter().any(|v| !v)))
    }
}
