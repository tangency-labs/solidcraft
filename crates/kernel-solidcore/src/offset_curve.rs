//! Offset of a curve along a face: the curve whose every point is a given distance from a source
//! curve on the face, measured along the face. Each point is the end of the geodesic (the
//! straightest path on the surface) of that length leaving the source square to it, so the band
//! between the source and its offset has the same width along the face everywhere.
//!
//! The geometry is the kernel's: `solidcore::curve::geodesic_offset`, through
//! `solidcore_ops::curve::offset_on_surface_over`, on the face alone as a one-face sheet. It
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

use solidcore_ops::curve::OffsetSide;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep;

use crate::body::Body;
use crate::iso::FaceTrims;
use crate::{KernelError, Result};

/// Points along a curve the source and the offset are read at.
const SAMPLES: usize = 128;
/// The points along an edge (less one) that vote on which side of it the face is.
const SIDE_VOTES: usize = 32;
/// Bisection steps that find where the offset crosses the face's boundary.
const EDGE_STEPS: usize = 48;

pub use solidcraft_kernel_api::op_values::OffsetFrom;

pub use solidcraft_kernel_api::op_values::FaceOffset;

use solidcraft_kernel_api::op_values::{CurveSide, OffsetToward};

/// One source curve on its range, and the side to offset to.
struct Source {
    curve: brep::Curve,
    range: [f64; 2],
    side: OffsetSide,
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
    flips(&from, flip)?;
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance must be a positive number".into()));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the tolerance must be a positive number".into()));
    }
    let trims = FaceTrims::new(body, face)?;
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let size = body.size().max(1e-9);
    let accept = size * 1e-6 + 1e-6;
    let on = OnFace { trims: &trims, accept, strays: accept, eps: trims.widths(size * 1e-6 + 1e-7) };
    let Sources { sources, edge_at, side } = sources(&on, &sheet, body, face, from, distance, toward.into(), flip)?;
    let mut out = offset_sources(&on, &sheet, sources, distance, tolerance)?;
    out.edge_at = edge_at;
    out.side = side;
    if out.curves.is_empty() {
        return Err(KernelError::Invalid(format!("offset curve: at {distance} mm the offset runs off the face everywhere; use a smaller distance")));
    }
    Ok(out)
}

/// Where a handle for an offset's distance stands: the middle of what is offset (of its middle
/// piece), and the unit way the offset goes there, square to it along the face. The side is the one
/// [`offset_on_face_to`] offsets to.
///
/// # Errors
/// [`KernelError::Invalid`] for what [`offset_on_face_to`] refuses to offset.
pub fn offset_on_face_way(body: &Body, face: usize, from: OffsetFrom<'_>, toward: impl Into<OffsetToward>, flip: bool) -> Result<(Vec3, Vec3)> {
    flips(&from, flip)?;
    let trims = FaceTrims::new(body, face)?;
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let size = body.size().max(1e-9);
    let accept = size * 1e-6 + 1e-6;
    let on = OnFace { trims: &trims, accept, strays: accept, eps: trims.widths(size * 1e-6 + 1e-7) };
    let Sources { sources, .. } = sources(&on, &sheet, body, face, from, size, toward.into(), flip)?;
    let unread = || KernelError::Failed("offset curve: the curve does not evaluate".into());
    let source = sources.get(sources.len() / 2).ok_or_else(unread)?;
    let curve = ExactCurve::read(&source.curve).map_err(|_| unread())?;
    let middle = source.range[0].midpoint(source.range[1]);
    let (at, along) = (curve.point(middle).ok_or_else(unread)?, curve.jet(middle).ok_or_else(unread)?.tangent);
    let surface = sheet.record().faces.first().and_then(|f| ExactSurface::new(f.parameters()).ok()).ok_or_else(unread)?;
    let [u, v] = surface.project(at, None, f64::INFINITY).ok_or_else(unread)?;
    let (_, su, sv) = surface.derivs(u, v).ok_or_else(unread)?;
    let left = cad_geom::strip_frame::left_on_surface(along, su, sv).ok_or_else(unread)?;
    Ok((at, if source.side == OffsetSide::Left { left } else { left * -1.0 }))
}

/// Flip is refused for an offset of a face's edge.
fn flips(from: &OffsetFrom<'_>, flip: bool) -> Result<()> {
    if flip && matches!(from, OffsetFrom::Edge(_)) {
        return Err(KernelError::Invalid(
            "offset curve: from an edge of the face the curve always goes into the face; Flip is for a curve lying on the face".into(),
        ));
    }
    Ok(())
}

/// The curves [`offset_on_face_to`] offsets, with what it reports of them.
struct Sources {
    sources: Vec<Source>,
    /// The edge's point nearest the one asked ([`FaceOffset::edge_at`]).
    edge_at: Option<Vec3>,
    /// The side asked for, before any flip ([`FaceOffset::side`]).
    side: Option<CurveSide>,
}

/// `from` read on the face `on`, each curve with the side it is offset to by `distance`.
#[allow(clippy::too_many_arguments)]
fn sources(
    on: &OnFace<'_>,
    sheet: &Body,
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: OffsetToward,
    flip: bool,
) -> Result<Sources> {
    let size = body.size().max(1e-9);
    let mut edge_at = None;
    let mut picked = None;
    let sources = match from {
        OffsetFrom::Edge(at) => {
            let (mut s, on_edge) = edge_source(body, face, at, size)?;
            s.side = on.edge_side(&s, sheet.record(), (size * 1e-3).min(0.5 * distance), Vote::AsMade)?;
            edge_at = Some(on_edge);
            vec![s]
        }
        OffsetFrom::Curves(curves) => {
            if curves.is_empty() {
                return Err(KernelError::Invalid("offset curve: no curve to offset".into()));
            }
            let mut out = Vec::new();
            let mut sides = Vec::new();
            for (curve, range) in curves {
                on.check_on_face(curve, *range)?;
                let side = match toward {
                    OffsetToward::Point(point) => curve_side(curve, *range, sheet.record(), point, distance, size, on.accept)?,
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
    Ok(Sources { sources, edge_at, side: picked })
}

/// The offset of the edge `edge` of face `face` of `body` into the face by `distance` (mm, > 0)
/// along it, within `tolerance`: [`offset_on_face`] from that edge, picked by its index rather
/// than a point near it, the side the face is on voted as there. Its pieces on the face, none
/// where the offset runs off the face everywhere. Inset Surface offsets each edge of a face so.
pub(crate) fn offset_edge_into_face(body: &Body, face: usize, edge: usize, forward: bool, distance: f64, tolerance: f64) -> Result<FaceOffset> {
    if !(distance.is_finite() && distance > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance and the tolerance must be positive numbers".into()));
    }
    let trims = FaceTrims::new(body, face)?;
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let size = body.size().max(1e-9);
    // The fit leaves the surface by up to the tolerance between the geodesics' ends: an offset cut
    // where it does would be in pieces, none of which reaches the face's boundary.
    let accept = size * 1e-6 + 1e-6;
    let on = OnFace { trims: &trims, accept, strays: accept.max(tolerance), eps: trims.widths(size * 1e-6 + 1e-7) };
    let e = body.record().edges.get(edge).ok_or_else(|| KernelError::Invalid(format!("offset curve: the body has no edge {edge}")))?;
    let mut s = Source { curve: e.parameters().clone(), range: e.interval, side: if forward { OffsetSide::Left } else { OffsetSide::Right } };
    // On a plane the edge is offset on a sheet no geodesic leaves. On this face's own, the geodesics
    // of an edge that leans over another run off its box: it would get no vote on the side the face
    // is on, and its offset would stop a little short of the boundary.
    let wide = wider_plane(&sheet, distance)?;
    let sheet = wide.as_ref().unwrap_or(&sheet);
    s.side = on.edge_side(&s, sheet.record(), (size * 1e-3).min(0.5 * distance), Vote::WhereBothStay)?;
    offset_sources(&on, sheet, vec![s], distance, tolerance)
}

/// The parts of `curve` over `range`, a curve on the surface of face `face` of `body` within
/// `tolerance`, that lie on the face, each cut where it crosses the face's boundary as an offset
/// is. Inset Surface cuts its arcs round the corners so.
pub(crate) fn parts_on_face(body: &Body, face: usize, curve: &brep::Curve, range: [f64; 2], tolerance: f64) -> Result<Vec<[f64; 2]>> {
    let trims = FaceTrims::new(body, face)?;
    let size = body.size().max(1e-9);
    let accept = size * 1e-6 + 1e-6;
    let on = OnFace { trims: &trims, accept, strays: accept.max(tolerance), eps: trims.widths(size * 1e-6 + 1e-7) };
    Ok(on.cut(curve, range)?.0)
}

/// The offsets of `sources` by `distance` along the one-face `sheet`, cut to the face `on`
/// reads: the runs whose geodesics stay on the surface where some leave it, each piece cut where
/// it crosses the face's boundary. Empty where every piece lies off the face.
///
/// On a flat face whose runs are refused (at the end of a run a geodesic stops at the side of the
/// surface's box, a little short of the distance: on a small face with a slanted edge that is
/// past the tolerance), the whole source is offset on a wider sheet of the same plane, which no
/// geodesic leaves, and cut to the face like any other.
fn offset_sources(on: &OnFace<'_>, face: &Body, sources: Vec<Source>, distance: f64, tolerance: f64) -> Result<FaceOffset> {
    let mut out = FaceOffset { curves: Vec::new(), deviation: 0.0, clipped: false, edge_at: None, side: None };
    let sheet = face.record();
    for s in sources {
        let offset_on =
            |sheet: &brep::Brep, range: [f64; 2]| solidcore_ops::curve::offset_on_surface_over(&s.curve, range, sheet, distance, s.side, tolerance);
        let offset = |range: [f64; 2]| offset_on(sheet, range);
        let offsets = match offset(s.range) {
            Ok(o) => vec![o],
            // Some geodesics leave the face's surface: the runs of the source whose geodesics stay.
            Err(e) if leaves_surface(&e) => {
                out.clipped = true;
                let runs = staying_runs(&s, sheet, distance)
                    .and_then(|runs| runs.into_iter().map(|r| offset(r).map_err(refused)).collect::<Result<Vec<_>>>());
                match runs {
                    Ok(runs) => runs,
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    Err(e) => match wider_plane(face, distance)?.map(|wide| offset_on(wide.record(), s.range).map_err(refused)) {
                        Some(Ok(whole)) => vec![whole],
                        Some(Err(stop @ KernelError::Stopped(_))) => return Err(stop),
                        _ => return Err(e),
                    },
                }
            }
            Err(e) => return Err(refused(e)),
        };
        for o in offsets {
            out.deviation = out.deviation.max(o.deviation);
            let range = curve_range(&o.curve).ok_or_else(|| KernelError::Failed("offset curve: the kernel's offset has no range".into()))?;
            let (pieces, clipped) = on.cut(&o.curve, range)?;
            out.clipped |= clipped;
            out.curves.extend(pieces.into_iter().map(|r| (o.curve.clone(), r)));
        }
    }
    Ok(out)
}

/// The plane of the one-face sheet `face` as a square sheet that reaches past every one of its
/// points by more than `distance`; none where the face is not flat or the sheet can't be made. A
/// stop is passed on.
fn wider_plane(face: &Body, distance: f64) -> Result<Option<Body>> {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let r = face.record();
    let (Some(f), Some(at)) = (r.faces.first(), r.vertices.first()) else { return Ok(None) };
    let brep::Surface::Plane { u_axis, v_axis, .. } = f.surface else { return Ok(None) };
    let plane = Plane { origin: at.point.into(), x: u_axis.into(), y: v_axis.into() };
    let w = 2.0 * (face.size() + distance);
    let outer = Loop2::polygon(&[Vec2::new(-w, -w), Vec2::new(w, -w), Vec2::new(w, w), Vec2::new(-w, w)]);
    match crate::patch_region(&plane, &Region2 { outer, holes: Vec::new() }) {
        Ok(wide) => Ok(Some(wide)),
        Err(e @ KernelError::Stopped(_)) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The kernel's refusal of a geodesic that runs out of the surface's parameter box.
fn leaves_surface(e: &solidcore_ops::Error) -> bool {
    e.to_string().contains("leaves the surface")
}

/// Runs of the source probed along it.
const PROBES: usize = 32;

/// The parts of the source whose geodesics stay on the face's surface: the source probed at
/// [`PROBES`] + 1 points (the kernel's geodesics from both ends of a sliver of it there), each change between
/// staying and leaving found by bisection, each run pulled in by a millionth of the source's range
/// at an end found so. Empty when every probe leaves.
fn staying_runs(s: &Source, sheet: &brep::Brep, distance: f64) -> Result<Vec<[f64; 2]>> {
    let [a, b] = s.range;
    let sliver = (b - a) * 1e-6;
    let stays = |t: f64| -> Result<bool> {
        let r = if t + sliver <= b { [t, t + sliver] } else { [t - sliver, t] };
        match solidcore_ops::curve::offset_ends_on_surface_over(&s.curve, r, sheet, distance, s.side, distance) {
            Ok(_) => Ok(true),
            Err(e) if leaves_surface(&e) => Ok(false),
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

fn refused(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Argument => KernelError::Invalid("offset curve: the kernel does not take this curve or distance".into()),
        // Stopped work is no refusal of the curve: passed on as a stop.
        e if crate::body::ops_stopped(&e) => crate::body::ops_failure("offset curve", e),
        other => KernelError::Invalid(format!("offset curve: {other}")),
    }
}

/// The face's edge nearest `at` (each edge's closest point to it over its whole interval, the
/// kernel's), on its interval, with the side the face lies on: the face is to the left of its
/// loop's direction about the surface's own normal, so to the left of the edge's curve where the
/// loop runs along it, else to the right. Also that closest point, where the link keeps the edge.
fn edge_source(body: &Body, face: usize, at: Vec3, size: f64) -> Result<(Source, Vec3)> {
    let r = body.record();
    let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let mut best: Option<(f64, [f64; 3], &brep::Edge, bool)> = None;
    for wire in &f.loops {
        let brep::Loop::Edges { edges } = wire else { continue };
        for use_ in edges {
            let edge = r.edges.get(use_.edge as usize).ok_or_else(|| KernelError::Invalid("offset curve: a loop names a missing edge".into()))?;
            let Ok(Some(c)) = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, at.into(), size * 1e-9) else { continue };
            if best.is_none_or(|(bd, ..)| c.distance < bd) {
                best = Some((c.distance, c.point, edge, use_.forward));
            }
        }
    }
    let (d, p, edge, forward) = best.ok_or_else(|| KernelError::Invalid("offset curve: the face has no edges".into()))?;
    if d > size * 0.05 {
        return Err(KernelError::Invalid("offset curve: the edge point is not on an edge of the face".into()));
    }
    let side = if forward { OffsetSide::Left } else { OffsetSide::Right };
    Ok((Source { curve: edge.parameters().clone(), range: edge.interval, side }, Vec3::from(p)))
}

/// The side of a curve on the face `toward` lies on: an offset by a small step to the left, and
/// whether its nearest point to `toward` is nearer than the curve's (each the kernel's closest
/// point). A point within `on` (the face's own tolerance) of the curve lies on it; the step is
/// less than the point's distance, so a point near the curve still has its side.
fn curve_side(curve: &brep::Curve, range: [f64; 2], sheet: &brep::Brep, toward: Vec3, distance: f64, size: f64, on: f64) -> Result<CurveSide> {
    let nearest = |c: &brep::Curve, r: [f64; 2]| solidcore_ops::curve::closest_point_over(c, r, toward.into(), size * 1e-9).ok().flatten();
    let foot = nearest(curve, range).ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
    let here = foot.distance;
    let on_curve = || KernelError::Invalid("offset curve: the side point lies on the curve; pick a point on the side to offset to".into());
    if here <= on {
        return Err(on_curve());
    }
    let step = (size * 1e-3).min(0.5 * distance).min(0.5 * here);
    // Keep the whole curve whenever either side fits. At opposite edges both probes can leave
    // the surface, one at each end. Then pull the ends halfway toward the nearest parameter so
    // the distance comparison still includes the foot, even for a pick near an end.
    let [a, b] = range;
    let at = foot.parameter.clamp(a.min(b), a.max(b));
    let local = [a.midpoint(at), b.midpoint(at)];
    for (idx, span) in [range, local].into_iter().enumerate() {
        let mut both_leave = true;
        for (probe, [nearer, farther]) in
            [(OffsetSide::Left, [CurveSide::Left, CurveSide::Right]), (OffsetSide::Right, [CurveSide::Right, CurveSide::Left])]
        {
            let offset = solidcore_ops::curve::offset_on_surface_over(curve, span, sheet, step, probe, step * 1e-2);
            if matches!(&offset, Err(e) if leaves_surface(e)) {
                continue;
            }
            both_leave = false;
            let o = match offset {
                Ok(o) => o,
                Err(e) if crate::body::ops_stopped(&e) => return Err(crate::body::ops_failure("offset curve", e)),
                Err(_) => continue,
            };
            let Some(r) = curve_range(&o.curve) else { continue };
            if idx == 0 {
                let Some(there) = nearest(&o.curve, r) else { continue };
                if (there.distance - here).abs() <= step * 1e-3 {
                    return Err(on_curve());
                }
                return Ok(if there.distance < here { nearer } else { farther });
            }
            // For a local retry (which may have an endpoint foot whose total distance is dominated
            // by tangential offset past the end), compare the signed transverse projection onto the
            // probe's displacement from `foot.point` so probe step size cannot overshoot and invert
            // the side.
            let Some(o_foot) = solidcore_ops::curve::closest_point_over(&o.curve, r, foot.point, size * 1e-9).ok().flatten() else {
                continue;
            };
            let Some(dir) = cad_geom::vector::direction_between(foot.point, o_foot.point) else {
                continue;
            };
            let signed = cad_geom::vector::distance_along(toward.into(), foot.point, dir);
            if signed.abs() <= on.max(step * 1e-3) {
                return Err(on_curve());
            }
            return Ok(if signed > 0.0 { nearer } else { farther });
        }
        if !both_leave {
            break;
        }
    }
    Err(on_curve())
}

/// A record curve's own parameter range: a line's [0, 1], a spline's knots'.
fn curve_range(c: &brep::Curve) -> Option<[f64; 2]> {
    match c {
        brep::Curve::Line { .. } => Some([0.0, 1.0]),
        brep::Curve::Spline { knots, .. } | brep::Curve::RationalSpline { knots, .. } => Some([*knots.first()?, *knots.last()?]),
        _ => None,
    }
}

/// Which votes on an edge's side [`OnFace::edge_side`] counts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Vote {
    /// A side whose offset can't be made has none.
    AsMade,
    /// Only over a range where the offsets on both sides can be made, where there is one: an
    /// offset that runs off the surface says nothing of the side the face is on.
    WhereBothStay,
}

/// The face's trims, read for points on it.
struct OnFace<'a> {
    trims: &'a FaceTrims<'a>,
    /// How far from the surface a point may lie and still be on it (mm).
    accept: f64,
    /// How far from the surface a point of an offset may lie and still be on it (mm).
    strays: f64,
    /// The (u, v) widths of the boundary's tolerance.
    eps: [f64; 2],
}

impl OnFace<'_> {
    /// The side of an edge the face is on: the side whose offset by a small `step` along the
    /// whole edge lies in the face at more of [`SIDE_VOTES`] points spread along it inside its
    /// ends (the loop's guess on a tie), so a narrow place on the edge (a notch near it) does not
    /// decide; the boundary cut then keeps the parts where the offset fits.
    fn edge_side(&self, s: &Source, sheet: &brep::Brep, step: f64, count: Vote) -> Result<OffsetSide> {
        let other = match s.side {
            OffsetSide::Left => OffsetSide::Right,
            OffsetSide::Right => OffsetSide::Left,
        };
        let votes = |side: OffsetSide, range: [f64; 2]| -> Option<usize> {
            let o = solidcore_ops::curve::offset_on_surface_over(&s.curve, range, sheet, step, side, step * 1e-2).ok()?;
            let [lo, hi] = curve_range(&o.curve)?;
            let e = ExactCurve::read(&o.curve).ok()?;
            Some((1..SIDE_VOTES).filter(|&k| e.point(lo + (hi - lo) * k as f64 / SIDE_VOTES as f64).is_some_and(|p| self.inside(p))).count())
        };
        // The whole edge; where its offset leaves the surface on both sides, its middle half.
        let [a, b] = s.range;
        let counted = [s.range, [a + 0.25 * (b - a), b - 0.25 * (b - a)]].map(|range| (votes(s.side, range), votes(other, range)));
        let both = counted.iter().filter(|(g, o)| count == Vote::WhereBothStay && g.is_some() && o.is_some());
        for (guess, against) in both.chain(&counted) {
            let (guess, against) = (guess.unwrap_or(0), against.unwrap_or(0));
            if guess > 0 || against > 0 {
                return Ok(if against > guess { other } else { s.side });
            }
        }
        Err(KernelError::Invalid("offset curve: the face lies on neither side of the edge".into()))
    }

    fn inside(&self, p: Vec3) -> bool {
        self.within(p, self.accept)
    }

    /// Whether `p`, within `accept` of the surface, lies on the face.
    fn within(&self, p: Vec3, accept: f64) -> bool {
        self.trims.uv_of(p, accept).is_some_and(|uv| self.trims.contains(uv, self.eps))
    }

    /// Refused unless the curve lies on the face at every sample.
    fn check_on_face(&self, curve: &brep::Curve, [a, b]: [f64; 2]) -> Result<()> {
        let c = ExactCurve::read(curve).map_err(|e| KernelError::Invalid(format!("offset curve: {e}")))?;
        if !(a.is_finite() && b.is_finite() && b > a) {
            return Err(KernelError::Invalid("offset curve: the curve's interval is empty".into()));
        }
        for k in 0..=SAMPLES {
            let p = c
                .point(a + (b - a) * k as f64 / SAMPLES as f64)
                .ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
            if !self.inside(p) {
                return Err(KernelError::Invalid(format!("offset curve: the curve is not on the face (at {:.4}, {:.4}, {:.4})", p.x, p.y, p.z)));
            }
        }
        Ok(())
    }

    /// The parts of `curve` over `[a, b]` inside the face, each cut where it crosses the face's
    /// boundary (found by bisection between samples), and whether anything was cut off.
    fn cut(&self, curve: &brep::Curve, [a, b]: [f64; 2]) -> Result<(Vec<[f64; 2]>, bool)> {
        let c = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("offset curve: {e}")))?;
        let at = |k: usize| a + (b - a) * k as f64 / SAMPLES as f64;
        let inside = |t: f64| c.point(t).is_some_and(|p| self.within(p, self.strays));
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
