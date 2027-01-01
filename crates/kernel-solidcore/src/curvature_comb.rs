//! Curvature combs on a body's edges and along a face's isoparametric curves, from the exact
//! geometry: each tooth stands at an even step of the curve's own parameter and carries the
//! curvature vector there, worked out from the record's derivatives (never from the display
//! mesh), so a comb does not depend on the tessellation and has as many teeth as asked for.
//!
//! An edge's tooth is its curve's curvature vector `κ N` ([`ExactCurve::jet`]: lines, conics,
//! polylines, B-splines and NURBS from their first two derivatives, a traced intersection from
//! both surfaces' normal curvatures). A face's tooth along an iso line is the surface's normal
//! curvature in the line's direction times the surface normal, `κₙ n` with
//! `κₙ = n · S_tt / |S_t|²` (the second fundamental form over the first, in that direction).

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::picks::EdgeBeside;

use crate::body::Body;
use crate::iso::IsoLine;
use crate::{KernelError, Result};

/// Fewest and most teeth along one curve, and one tooth: kernel-api's, so every build names them.
pub use solidcraft_kernel_api::body_values::{CombTooth, MAX_COMB_TEETH, MIN_COMB_TEETH};

/// Samples along each edge for the first, coarse look for the edge nearest a point.
const PICK_SAMPLES: usize = 32;
/// Edges (nearest by the coarse look) whose distance is then found exactly.
const PICK_REFINED: usize = 8;
/// Golden-section steps of the exact distance: the bracket shrinks to 0.618⁹⁰ ≈ 10⁻¹⁹ of a sample step.
const PICK_STEPS: usize = 90;

fn check_density(density: usize) -> Result<()> {
    if (MIN_COMB_TEETH..=MAX_COMB_TEETH).contains(&density) {
        Ok(())
    } else {
        Err(KernelError::Invalid(format!("a comb has {MIN_COMB_TEETH}…{MAX_COMB_TEETH} teeth")))
    }
}

/// The station fractions of `density` teeth: both ends of an open curve, every step of a closed
/// one once (its end is its start).
fn fractions(density: usize, closed: bool) -> impl Iterator<Item = f64> {
    let steps = if closed { density } else { density.saturating_sub(1).max(1) };
    (0..density).map(move |k| k as f64 / steps as f64)
}

/// The edge of `body` nearest `at` and its exact distance: the distance to the edge's own curve
/// over its interval, not to a tessellation. A periodic face's own seam (an edge whose uses are
/// all on one face, the face meeting itself) and a degenerate edge (a pole) are not edges a comb
/// is drawn on. `None` when the body has no such edge.
pub fn comb_edge_near(body: &Body, at: Vec3) -> Result<Option<(f64, usize)>> {
    body.brep_query("a curvature comb", || {
        if !at.is_finite() {
            return Err(KernelError::Invalid("the point must be finite".into()));
        }
        crate::guard("curvature comb pick", || {
            let mut coarse: Vec<(f64, usize, usize, crate::EdgeCurve)> = Vec::new();
            for index in 0..body.topology().edge_count() {
                let Some((curve, d, k)) = coarse_near(body, index, at) else { continue };
                coarse.push((d, index, k, curve));
            }
            coarse.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut best: Option<(f64, usize)> = None;
            for (_, index, k, curve) in coarse.iter().take(PICK_REFINED) {
                let Some(d) = nearest_on(curve, *k, at) else { continue };
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, *index));
                }
            }
            Ok(best)
        })
    })
}

/// The point of edge `edge` of `body` closest to `at`, exactly; `None` when the body or the edge
/// cannot be measured.
pub fn edge_closest_point(body: &Body, edge: usize, at: Vec3) -> Result<Option<Vec3>> {
    body.require_brep("an edge point")?;
    if !at.is_finite() {
        return Err(KernelError::Invalid("the point must be finite".into()));
    }
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    if edge >= body.record().edges.len() {
        return Ok(None);
    }
    match ops.edge_closest_point(order, edge, [at.x, at.y, at.z]) {
        Ok(found) => Ok(found.map(|c| Vec3::new(c.point[0], c.point[1], c.point[2])).filter(|p| p.is_finite())),
        Err(solidcore_ops::Error::Argument) => Ok(None),
        Err(e) => Err(crate::body::ops_failure("edge point", e)),
    }
}

/// Ask for the edge, not its supporting curve: only the edge carries the trim and tolerance.
pub(crate) fn edge_closest_to_ray(body: &Body, edge: usize, origin: Vec3, direction: Vec3) -> Result<Option<Vec3>> {
    body.require_brep("an edge pick")?;
    if edge >= body.record().edges.len() {
        return Ok(None);
    }
    let form = body.ops_body_result("an edge pick", || KernelError::Invalid("an edge pick needs a solid body".into()))?;
    let (ops, order) = &*form;
    let found = ops.edge_closest_to_ray(order, edge, origin.into(), direction.into()).map_err(|e| crate::body::ops_failure("edge pick", e))?;
    Ok(found.map(|c| Vec3::from(c.point)).filter(|p| p.is_finite()))
}

/// The exact distance from `at` to edge `edge` of `body` (its index in the body's edge order):
/// to the edge's own curve over its interval, ends included, not to a tessellation, as
/// [`comb_edge_near`] measures it. `None` for an edge that is a periodic face's own seam or a
/// pole, or that is not there.
pub fn edge_distance(body: &Body, edge: usize, at: Vec3) -> Result<Option<f64>> {
    body.brep_query("an edge distance", || {
        if !at.is_finite() {
            return Err(KernelError::Invalid("the point must be finite".into()));
        }
        crate::guard("edge distance", || Ok(coarse_near(body, edge, at).and_then(|(curve, _, k)| nearest_on(&curve, k, at))))
    })
}

/// How edge `edge` of `body` (its index in the body's edge order) runs beside `at`, as solidcore-ops
/// measures it ([`solidcore_ops::datum::edge_beside`]). `None` for an edge that is not there or has
/// no direction where it is nearest `at`, and for a mesh body.
pub fn edge_beside(body: &Body, edge: usize, at: Vec3) -> Result<Option<EdgeBeside>> {
    if !at.is_finite() {
        return Err(KernelError::Invalid("the point must be finite".into()));
    }
    let Some(form) = body.ops_body() else { return Ok(None) };
    let (ops, order) = &*form;
    match solidcore_ops::datum::edge_beside(ops, order, body.record(), edge, at.into()) {
        Ok(found) => found
            .map(|b| {
                let normals = edge_normals(body, edge, at)?.map(|n| n.map(|(_, normal)| normal));
                Ok(EdgeBeside { direction: Vec3::from(b.direction), across: b.across, past: b.past, to_end: b.to_end, normals })
            })
            .transpose(),
        Err(solidcore_ops::Error::Argument) => Ok(None),
        Err(e) => Err(KernelError::Failed(format!("edge beside a point: {e}"))),
    }
}

/// The two faces of edge `edge` of `body`, each with its outward normal at the edge's point nearest
/// `at`. `None` for an edge that is not between two faces, or where a face has no normal.
pub(crate) fn edge_normals(body: &Body, edge: usize, at: Vec3) -> Result<Option<[(usize, Vec3); 2]>> {
    let Some(on) = edge_closest_point(body, edge, at)? else { return Ok(None) };
    let faces = body.topology().edge_faces(edge);
    let &[f, g] = faces.as_slice() else { return Ok(None) };
    let normal = |face: usize| body.face_normal_at(face, on).ok().flatten();
    Ok(normal(f).zip(normal(g)).filter(|_| f != g).map(|(a, b)| [(f, a), (g, b)]))
}

/// The point of edge `edge` of `body` (its index in the body's edge order) at the middle of its
/// parameter interval, on the edge's own curve: on that edge alone, clear of the vertices it
/// shares with the edges beside it. `None` for an edge that is not there or whose curve does not
/// evaluate.
pub fn edge_middle(body: &Body, edge: usize) -> Result<Option<Vec3>> {
    body.brep_query("an edge's middle", || {
        crate::guard("edge middle", || {
            let Some(curve) = body.edge_curve(edge) else { return Ok(None) };
            let [t0, t1] = curve.interval();
            Ok(curve.point(0.5 * (t0 + t1)).filter(|p| p.is_finite()))
        })
    })
}

/// The points of edge `edge` of `body` a quarter, a half and three quarters along its parameter
/// interval: three points of its own, also on a closed edge. `None` for an edge that is not there or
/// whose curve does not evaluate.
pub(crate) fn edge_quarters(body: &Body, edge: usize) -> Result<Option<[Vec3; 3]>> {
    body.brep_query("points along an edge", || {
        crate::guard("points along an edge", || {
            let Some(curve) = body.edge_curve(edge) else { return Ok(None) };
            let [t0, t1] = curve.interval();
            let at = |part: f64| curve.point(t0 + part * (t1 - t0)).filter(|p| p.is_finite());
            let (Some(a), Some(b), Some(c)) = (at(0.25), at(0.5), at(0.75)) else { return Ok(None) };
            Ok(Some([a, b, c]))
        })
    })
}

/// How far the middle of edge `edge` of `body` lies from `other`: the exact distance to `other`'s
/// nearest face however far it lies, as solidcore-ops measures it
/// ([`solidcore_ops::Body::edge_middle_nearest_distance`]). `None` for an edge that is not there,
/// or a mesh body on either side.
pub fn edge_middle_offset(body: &Body, edge: usize, other: &Body) -> Result<Option<f64>> {
    let (Some(form), Some(other_form)) = (body.ops_body(), other.ops_body()) else { return Ok(None) };
    let ((ops, order), (other_ops, other_order)) = (&*form, &*other_form);
    match ops.edge_middle_nearest_distance(order, edge, other_ops, other_order) {
        Ok(d) => Ok(d),
        Err(solidcore_ops::Error::Argument) => Ok(None),
        Err(e) => Err(KernelError::Failed(format!("edge middle offset: {e}"))),
    }
}

/// Edge `edge`'s curve, and its nearest of [`PICK_SAMPLES`] + 1 even samples to `at` (how far, and
/// which). `None` for a periodic face's own seam, a degenerate edge (a pole), or a curve that does
/// not evaluate.
fn coarse_near(body: &Body, edge: usize, at: Vec3) -> Option<(crate::EdgeCurve, f64, usize)> {
    let uses: Vec<_> = body.topology().edge_uses(edge)?.collect();
    let seam = uses.len() >= 2 && uses.iter().all(|u| uses.first().is_some_and(|f| f.face == u.face));
    let curve = body.edge_curve(edge)?;
    let [t0, t1] = curve.interval();
    if seam || curve.tangent(0.5 * (t0 + t1)).is_none() {
        return None;
    }
    let (d, k) = (0..=PICK_SAMPLES)
        .filter_map(|k| curve.point(t0 + (t1 - t0) * k as f64 / PICK_SAMPLES as f64).map(|q| (q.dist(at), k)))
        .filter(|(d, _)| d.is_finite())
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((curve, d, k))
}

/// The distance from `at` to `curve` over its interval: beside sample `k` (the nearest of
/// [`PICK_SAMPLES`] + 1, [`nearest_beside`]). The two ends of a closed curve are one point, so where
/// the nearest sample is an end, `at` may lie by the curve's first step or by its last, and both are
/// searched.
fn nearest_on(curve: &crate::EdgeCurve, k: usize, at: Vec3) -> Option<f64> {
    let near = nearest_beside(curve, k, at)?;
    let other = match k {
        0 => PICK_SAMPLES,
        PICK_SAMPLES => 0,
        _ => return Some(near),
    };
    let [t0, t1] = curve.interval();
    let (start, end, next) = (curve.point(t0)?, curve.point(t1)?, curve.point(t0 + (t1 - t0) / PICK_SAMPLES as f64)?);
    // ends nearer each other than the first step is long: closed, or as good as
    if start.dist(end) < start.dist(next) {
        return Some(nearest_beside(curve, other, at).map_or(near, |d| near.min(d)));
    }
    Some(near)
}

/// The distance from `at` to `curve`, by golden-section search on the sample steps either side of
/// sample `k`, ends included.
fn nearest_beside(curve: &crate::EdgeCurve, k: usize, at: Vec3) -> Option<f64> {
    let [t0, t1] = curve.interval();
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    let step = (t1 - t0) / PICK_SAMPLES as f64;
    let mid = t0 + step * k as f64;
    let span = step.abs();
    let (mut a, mut b) = ((mid - span).max(lo), (mid + span).min(hi));
    let dist = |t: f64| curve.point(t).map(|q| q.dist(at)).filter(|d| d.is_finite());
    let ratio = 0.5 * (5f64.sqrt() - 1.0);
    let mut best = dist(mid)?;
    let (mut x, mut y) = (b - (b - a) * ratio, a + (b - a) * ratio);
    let (mut fx, mut fy) = (dist(x)?, dist(y)?);
    for _ in 0..PICK_STEPS {
        if fx < fy {
            (b, y, fy) = (y, x, fx);
            x = b - (b - a) * ratio;
            fx = dist(x)?;
        } else {
            (a, x, fx) = (x, y, fy);
            y = a + (b - a) * ratio;
            fy = dist(y)?;
        }
    }
    for d in [fx, fy, dist(a)?, dist(b)?] {
        best = best.min(d);
    }
    Some(best)
}

/// The comb of edge `edge` of `body` (its index in the body's edge order): `density` teeth at
/// even steps of the edge curve's parameter over the edge, ends included (a closed edge's end is
/// its start, once), each with the curve's exact curvature vector. Stations where the curve has
/// no tangent are left out.
pub fn edge_comb(body: &Body, edge: usize, density: usize) -> Result<Vec<CombTooth>> {
    body.require_brep("a curvature comb")?;
    check_density(density)?;
    crate::guard("curvature comb", || {
        let e = body.record().edges.get(edge).ok_or_else(|| KernelError::Invalid(format!("the body has no edge {edge}")))?;
        let curve = ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("curvature comb: {err}")))?;
        let [t0, t1] = e.interval;
        let closed = e.vertices[0] == e.vertices[1];
        Ok(fractions(density, closed)
            .filter_map(|f| curve.jet(t0 + (t1 - t0) * f))
            .map(|j| CombTooth { at: j.point, curvature: j.curvature })
            .collect())
    })
}

/// The comb along `line`, an isoparametric curve of face `face` of `body` ([`crate::iso_grid`]):
/// `density` teeth at even steps of the surface parameter that runs along it, ends included, each
/// the surface's normal curvature in the line's direction along its normal, from the surface's
/// exact partial derivatives. Stations at a pole (no tangent along the line) are left out.
pub fn iso_comb(body: &Body, face: usize, line: &IsoLine, density: usize) -> Result<Vec<CombTooth>> {
    body.require_brep("a curvature comb")?;
    check_density(density)?;
    crate::guard("curvature comb", || {
        let f = body.record().faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
        let surface = ExactSurface::new(f.parameters()).map_err(|err| KernelError::Failed(format!("curvature comb: {err}")))?;
        let [s0, s1] = line.span;
        let mut out = Vec::with_capacity(density);
        for frac in fractions(density, false) {
            let s = s0 + (s1 - s0) * frac;
            let [u, v] = if line.along_u { [s, line.fixed] } else { [line.fixed, s] };
            let Some(d) = surface.partials(u, v) else { continue };
            let (along, bend) = if line.along_u { (d[1][0], d[2][0]) } else { (d[0][1], d[0][2]) };
            let speed2 = along.len2();
            let Some(n) = d[1][0].cross(d[0][1]).normalized() else { continue };
            if !(speed2 > 0.0) {
                continue;
            }
            let curvature = n * (n.dot(bend) / speed2);
            if d[0][0].is_finite() && curvature.is_finite() {
                out.push(CombTooth { at: d[0][0], curvature });
            }
        }
        Ok(out)
    })
}

/// Fewest rows across a face, and stations along each, of the look for its smallest radius.
const RADIUS_GRID: usize = 32;
/// Rows and stations the look takes in each knot span of a spline face, both ways: the first of
/// these with which the whole look has no more stations than beside it, else one. Two show a bend
/// that turns over between one knot and the next, which one in the middle can miss.
const SPAN_STATIONS: [(usize, usize); 3] = [(8, 4096), (4, 4096), (2, 65536)];
/// Peaks of the look, the sharpest first, that the search starts from: this many, or one to every
/// [`CELLS_PER_START`] of its cells where that is more.
const RADIUS_STARTS: usize = 32;
const CELLS_PER_START: usize = 64;
/// A peak under this part of the sharpest curvature reached so far is not climbed.
const WORTH_A_CLIMB: f64 = 0.25;
/// Rounds of the short climb each of them gets, and the part of its piece it closes in to.
const SHORT_CLIMB: (usize, f64) = (40, 1.0 / 16.0);
/// How many of them, the sharpest after that, are climbed to the end, and the most rounds and
/// the part of the face's parameter extent that ends it.
const FULL_CLIMBS: usize = 4;
const FULL_CLIMB: (usize, f64) = (400, 1e-9);
/// Curvatures of two neighbouring stations this close (relative) are one level, not two peaks:
/// a round bends the same all along, up to rounding.
const LEVEL: f64 = 1e-9;
/// Curvatures this small (1/mm) are a face with no bend: no radius.
const FLAT: f64 = 1e-6;
/// How near (mm) a pole of the surface's parameters a point is not read: the partials shrink to
/// nothing there, and the curvature worked out from them is rounding noise.
const POLE_REACH: f64 = 1e-3;

/// The knots strictly inside `[lo, hi]`, each once, in order; those of a closed surface moved by
/// whole periods into it.
fn knots_inside(knots: &[f64], [lo, hi]: [f64; 2], period: Option<f64>) -> Vec<f64> {
    let gap = 1e-9 * (hi - lo);
    let shift = |t: f64| period.filter(|p| *p > 0.0).map_or(t, |p| t + p * ((lo - t) / p).ceil());
    let mut inside: Vec<f64> = knots.iter().map(|t| shift(*t)).filter(|t| *t > lo + gap && *t < hi - gap).collect();
    inside.sort_by(f64::total_cmp);
    inside.dedup_by(|b, a| *b - *a <= gap);
    inside
}

/// The knots along u and v of the surface an offset face is offset from, in the face's own (u, v):
/// its base's parameter `i` is `a[i] + b[i] t`, `t` the face's u for `i = 0` and its v for `i = 1`,
/// or the other way round where the map swaps them.
fn offset_knots(d: &solidcore_record::brep::blend::OffsetDefinitionRecord) -> [Vec<f64>; 2] {
    let ([a0, a1], [b0, b1]) = (d.map.a, d.map.b);
    let along = |knots: &[f64], a: f64, b: f64| -> Vec<f64> { knots.iter().map(|k| (k - a) / b).filter(|t| t.is_finite()).collect() };
    let (first, second) = (along(&d.base.u_knots, a0, b0), along(&d.base.v_knots, a1, b1));
    if d.map.swapped { [second, first] } else { [first, second] }
}

/// `[lo, hi]` cut at `knots` (inside it, in order), and each span into `per_span` equal pieces,
/// or more where they would be longer than a [`RADIUS_GRID`]th of the whole.
fn look_pieces([lo, hi]: [f64; 2], knots: &[f64], per_span: usize) -> Vec<[f64; 2]> {
    let ends = knots.iter().copied().chain([hi]);
    let mut pieces = Vec::new();
    let mut a = lo;
    for b in ends {
        let share = (b - a) / (hi - lo) * RADIUS_GRID as f64;
        let n = per_span.max((share - 1e-6).ceil() as usize);
        let at = |k: usize| a + (b - a) * k as f64 / n as f64;
        pieces.extend((0..n).map(|k| [at(k), at(k + 1)]));
        a = b;
    }
    pieces
}

/// The look's pieces along u and along v over `extent`, whose knot spans `knots` cut
/// ([`SPAN_STATIONS`]).
fn look_grid(extent: [[f64; 2]; 2], knots: &[Vec<f64>; 2]) -> [Vec<[f64; 2]>; 2] {
    let ([u, v], [ku, kv]) = (extent, knots);
    let grid = |per_span| [look_pieces(u, ku, per_span), look_pieces(v, kv, per_span)];
    for (per_span, most) in SPAN_STATIONS {
        let [us, vs] = grid(per_span);
        if us.len().saturating_mul(vs.len()) <= most {
            return [us, vs];
        }
    }
    grid(1)
}

/// The cells of `look` (curvatures in rows of `across`) that no neighbour, corners included, is
/// sharper than, the sharpest first. Of neighbours on one level only the first counts.
fn look_peaks(look: &[(f64, [f64; 2])], across: usize) -> Vec<usize> {
    let beaten = |i: usize, k: f64| {
        let (row, col) = (i / across, i % across);
        (row.saturating_sub(1)..=row + 1).any(|r| {
            (col.saturating_sub(1)..=(col + 1).min(across - 1)).any(|c| {
                let n = r * across + c;
                look.get(n).is_some_and(|(h, _)| n != i && if n < i { *h >= k * (1.0 - LEVEL) } else { *h > k * (1.0 + LEVEL) })
            })
        })
    };
    let mut peaks: Vec<(f64, usize)> =
        look.iter().enumerate().filter(|(i, (k, _))| *k > FLAT && !beaten(*i, *k)).map(|(i, (k, _))| (*k, i)).collect();
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks.into_iter().map(|(_, i)| i).collect()
}

/// A point the search has reached: its curvature, where it is, and the size of the look's piece it
/// set out from.
struct Bend {
    k: f64,
    uv: [f64; 2],
    at: Vec3,
    piece: [f64; 2],
}

/// The smallest radius of curvature the search finds on face `face` of `body`, and where: the
/// largest principal curvature (either sign) it meets on the face's exact surface, from the
/// surface's own partial derivatives (never from the display mesh). A blend is read on its
/// definition, not its net; a sweep on its net, the face's geometry in the kernel (the sweep's
/// definition gives no second derivatives).
///
/// A first look samples points inside the face's trims, in every knot span of a spline that a
/// row of it crosses there ([`look_grid`]); a compass search then climbs from each of the look's
/// peaks ([`RADIUS_STARTS`]), staying inside the face, and the sharpest few are followed until
/// the step is a billionth of the face's parameter extent. The work is bounded by the look
/// ([`SPAN_STATIONS`]) and the climbs' rounds.
///
/// It is a sampled search, not a proved maximum: the radius is one the face has, but a bend that
/// is narrower than the look's pieces within one knot span can be missed. `None` for a face that
/// does not bend (a plane, or every curvature under [`FLAT`]) or whose surface has no point
/// inside its trims to sample.
///
/// # Errors
/// A face the body does not have, a mesh body, or a surface the kernel cannot read.
pub fn face_min_radius(body: &Body, face: usize) -> Result<Option<(f64, Vec3)>> {
    use solidcore_ops::eval_surface::{Form, principal_curvatures};
    use solidcore_record::brep as b;
    body.require_brep("a minimum radius")?;
    crate::guard("minimum radius", || {
        let f = body.record().faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
        if matches!(f.parameters(), solidcore_record::brep::Surface::Plane { .. } | solidcore_record::brep::Surface::PlaneThrough { .. }) {
            return Ok(None);
        }
        let surface = ExactSurface::new(f.parameters()).map_err(|err| KernelError::Failed(format!("minimum radius: {err}")))?;
        // A blend's net only comes within a distance of its definition, which bounds no
        // curvature: it is read on its definition, the face's exact surface. The net's bound is
        // taken as stated: no reading here depends on it, and a body built with "Certify
        // geometry" off states a sampled one, which the proof can refuse (#36576).
        let definition = match f.surface {
            b::Surface::Blend { .. } => Some(
                crate::rigor::with_rigor(crate::rigor::Rigor::Fast, || solidcore_ops::face_surface::FaceSurface::of(body.record(), face))
                    .map_err(|err| KernelError::Failed(format!("minimum radius: {err}")))?,
            ),
            _ => None,
        };
        let offset = match &f.surface {
            b::Surface::Blend { definition } => match definition.as_ref() {
                b::blend::BlendDefinition::Offset(d) => Some(d),
                _ => None,
            },
            _ => None,
        };
        // The largest principal curvature at (u, v), as a magnitude, and the point there, from the
        // first and second derivatives only: the higher partials cost more and are not read.
        let sharpness = |u: f64, v: f64| -> Option<(f64, Vec3)> {
            if let Some(exact) = &definition {
                let [k1, k2] = exact.principal_curvatures([u, v]).ok()?;
                let [x, y, z] = exact.curvature_point([u, v]).ok()?;
                let (k, at) = (k1.abs().max(k2.abs()), Vec3::new(x, y, z));
                return (k.is_finite() && at.is_finite()).then_some((k, at));
            }
            let (at, su, sv) = surface.derivs(u, v)?;
            let (suu, suv, svv) = surface.second(u, v)?;
            let mut d = solidcore_ops::eval_surface::Partials::default();
            (d[0][0], d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]) = (at, su, sv, suu, suv, svv);
            let [k1, k2] = principal_curvatures(&d)?;
            let k = k1.abs().max(k2.abs());
            (k.is_finite() && at.is_finite()).then_some((k, at))
        };
        let trims = crate::iso::FaceTrims::new(body, face)?;
        let [[u0, u1], [v0, v1]] = trims.extent();
        if !(u1 > u0 && v1 > v0 && (u1 - u0).is_finite() && (v1 - v0).is_finite()) {
            return Ok(None);
        }
        // A blend's definition has no knot spans: those of its net are the fit's. An offset's are
        // those of the surface it is offset from.
        let knots = match (offset, surface.form()) {
            (Some(d), _) => {
                let [pu, pv] = surface.domain().period;
                let [ku, kv] = offset_knots(d);
                [knots_inside(&ku, [u0, u1], pu), knots_inside(&kv, [v0, v1], pv)]
            }
            (None, Form::Nurbs { knots: [ku, kv], .. }) if definition.is_none() => {
                let [pu, pv] = surface.domain().period;
                [knots_inside(ku, [u0, u1], pu), knots_inside(kv, [v0, v1], pv)]
            }
            _ => [Vec::new(), Vec::new()],
        };
        let at_pole = |uv: [f64; 2]| (definition.is_none() || offset.is_some()) && surface.pole_within(uv, POLE_REACH).is_ok_and(|[a, b]| a || b);
        let [us, vs] = look_grid([[u0, u1], [v0, v1]], &knots);
        let across = us.len();
        // The sharpest station of each cell; a cell with none inside the face does not bend.
        let mut look = vec![(0.0, [0.0; 2]); across * vs.len()];
        let mut sharpest = 0.0;
        for (row, [a, b]) in vs.iter().enumerate() {
            let v = 0.5 * (a + b);
            for (a, b) in trims.ranges(true, v)? {
                // Each stretch of the row inside the face, its ends included.
                let inner = us.partition_point(|p| p[0] <= a)..us.partition_point(|p| p[0] < b);
                let inner = us.get(inner).unwrap_or_default().iter().map(|p| (p[0], false));
                for (u, end) in inner.chain([(a, true), (b, true)]) {
                    let Some((k, _)) = sharpness(u, v) else { continue };
                    // Only an end of the stretch can come this near a pole of a face's side; asked
                    // of the few that would be the sharpest yet, as it costs more than a curvature.
                    if end && k > sharpest && at_pole([u, v]) {
                        continue;
                    }
                    let col = us.partition_point(|p| p[0] <= u).saturating_sub(1);
                    if let Some(cell) = look.get_mut(row * across + col).filter(|cell| k > cell.0) {
                        *cell = (k, [u, v]);
                        sharpest = k.max(sharpest);
                    }
                }
            }
        }
        // The box of a piece each way round a station, where no trim runs through it: all of it is
        // inside the face, and away from the face's sides, where alone a face can have a pole.
        let open = |uv: [f64; 2], [pu, pv]: [f64; 2]| {
            let around = [[uv[0] - pu, uv[0] + pu], [uv[1] - pv, uv[1] + pv]];
            let within = around[0][0] > u0 && around[0][1] < u1 && around[1][0] > v0 && around[1][1] < v1;
            (within && trims.clear_of(around)).then_some(around)
        };
        // Close in: try a step each way in u and v, take the sharpest that stays in the face,
        // halve the step when none is sharper.
        let climb = |bend: &mut Bend, rounds: usize, mut step: [f64; 2], stop: [f64; 2]| {
            let around = open(bend.uv, bend.piece);
            // Asked only of a sharper point: the trims and the poles cost more than a curvature.
            let inside = |q: [f64; 2]| {
                around.is_some_and(|[bu, bv]| (bu[0]..=bu[1]).contains(&q[0]) && (bv[0]..=bv[1]).contains(&q[1]))
                    || (trims.contains(q, [0.0, 0.0]) && !at_pole(q))
            };
            for _ in 0..rounds {
                let [su, sv] = step;
                if su < stop[0] && sv < stop[1] {
                    break;
                }
                let mut moved = false;
                for [mu, mv] in [[su, 0.0], [-su, 0.0], [0.0, sv], [0.0, -sv]] {
                    let q = [bend.uv[0] + mu, bend.uv[1] + mv];
                    if let Some((k, at)) = sharpness(q[0], q[1]).filter(|(k, _)| *k > bend.k && inside(q)) {
                        (bend.k, bend.uv, bend.at) = (k, q, at);
                        moved = true;
                    }
                }
                if !moved {
                    step = [0.5 * su, 0.5 * sv];
                }
            }
        };
        let part = |[u, v]: [f64; 2], of: f64| [u * of, v * of];
        let starts = RADIUS_STARTS.max(look.len() / CELLS_PER_START);
        let mut bends: Vec<Bend> = Vec::new();
        let mut sharpest = 0.0;
        for i in look_peaks(&look, across).into_iter().take(starts) {
            let (Some((k, uv)), Some(pu), Some(pv)) = (look.get(i).copied(), us.get(i % across), vs.get(i / across)) else { continue };
            // The sharpest come first: the rest are no nearer.
            if k < sharpest * WORTH_A_CLIMB {
                break;
            }
            let piece = [pu[1] - pu[0], pv[1] - pv[0]];
            if open(uv, piece).is_none() && at_pole(uv) {
                continue;
            }
            let Some((k, at)) = sharpness(uv[0], uv[1]) else { continue };
            let mut bend = Bend { k, uv, at, piece };
            climb(&mut bend, SHORT_CLIMB.0, piece, part(piece, SHORT_CLIMB.1));
            sharpest = bend.k.max(sharpest);
            bends.push(bend);
        }
        bends.sort_by(|a, b| b.k.total_cmp(&a.k));
        bends.truncate(FULL_CLIMBS);
        for bend in &mut bends {
            climb(bend, FULL_CLIMB.0, part(bend.piece, SHORT_CLIMB.1), part([u1 - u0, v1 - v0], FULL_CLIMB.1));
        }
        let tightest = bends.into_iter().max_by(|a, b| a.k.total_cmp(&b.k));
        Ok(tightest.filter(|b| b.k > FLAT).map(|b| (1.0 / b.k, b.at)))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcore_record::brep as b;

    #[test]
    fn an_edge_pick_uses_the_forward_ray_not_the_whole_line() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 6.0, 3.0)).unwrap();
        let edge = (0..block.record().edges.len())
            .find(|&i| edge_middle(&block, i).unwrap().is_some_and(|p| p.dist(Vec3::new(5.0, 0.0, 0.0)) < 1e-8))
            .unwrap();
        let origin = Vec3::new(2.0, 0.0, 5.0);
        let direction = Vec3::new(1.0, 0.0, -1.0);
        // The line crosses the x axis at 7. Facing away, the ray starts over 2 and climbs.
        for (d, x) in [(direction, 7.0), (-direction, 2.0)] {
            let p = edge_closest_to_ray(&block, edge, origin, d).unwrap().unwrap();
            assert!(p.dist(Vec3::new(x, 0.0, 0.0)) < 1e-6, "{p:?}");
        }
        assert!(edge_closest_to_ray(&block, usize::MAX, origin, direction).unwrap().is_none());
    }

    /// Knots of a clamped cubic with the breaks `breaks`.
    fn cubic(breaks: &[f64]) -> Vec<f64> {
        let (first, last) = (breaks[0], breaks[breaks.len() - 1]);
        [vec![first; 3], breaks.to_vec(), vec![last; 3]].concat()
    }

    /// The breaks 0, 1, … `n`.
    fn whole(n: usize) -> Vec<f64> {
        (0..=n).map(|k| k as f64).collect()
    }

    /// One B-spline face, the graph `z = f(x) + g(y)` over `trim` in x and [0, 8] in y, with u = x
    /// and v = y (the controls stand at the knots' averages), in unit spans along y.
    ///
    /// `f` is a cubic spline over `breaks` with the one control of each of `bumps` (the break it
    /// is centred on, its height) off zero, and `g = 0.05 (y − 4)²`. Where the breaks round a bump
    /// are `h` apart, `f″` is piecewise linear with its extreme `−2a/h²` at the bump's centre,
    /// where `f′ = 0`. A graph's principal curvatures are at most the largest entry of its
    /// (diagonal) Hessian, `max(|f″|, |g″|)`, and reach it where the slope is zero. So the face's
    /// largest curvature is `2a/h²` of its sharpest bump inside the trim (over g″ = 0.1), at that
    /// bump's centre and y = 4 and nowhere else, at the height `f = 2a/3`.
    ///
    /// The trim's ends are breaks where `f` is zero.
    fn graph(breaks: &[f64], bumps: &[(usize, f64)], trim: [f64; 2]) -> Body {
        let (ku, kv) = (cubic(breaks), cubic(&whole(8)));
        let mean = |k: &[f64], i: usize| (k[i + 1] + k[i + 2] + k[i + 3]) / 3.0;
        let xs: Vec<[f64; 2]> =
            (0..ku.len() - 4).map(|i| [mean(&ku, i), bumps.iter().filter(|(at, _)| at + 1 == i).map(|(_, a)| *a).sum()]).collect();
        // The blossom of 0.05 (y − 4)².
        let ys: Vec<[f64; 2]> = (0..kv.len() - 4)
            .map(|j| {
                let [p, q, r] = [kv[j + 1], kv[j + 2], kv[j + 3]].map(|t| t - 4.0);
                [mean(&kv, j), 0.05 * (p * q + q * r + r * p) / 3.0]
            })
            .collect();
        let along_x = |y: [f64; 2]| b::Curve::Spline { knots: ku.clone(), points: xs.iter().map(|x| [x[0], y[0], x[1] + y[1]]).collect() };
        let along_y = |x: f64| b::Curve::Spline { knots: kv.clone(), points: ys.iter().map(|y| [x, y[0], y[1]]).collect() };
        let ([x0, x1], y1) = (trim, 8.0);
        let edge = |curve, interval, vertices| b::Edge { nurbs: None, curve, interval, vertices, tolerance: 1e-6, uses: Vec::new() };
        let edges = vec![
            edge(along_x(ys[0]), [x0, x1], [0, 1]),
            edge(along_y(x1), [0.0, y1], [1, 2]),
            edge(along_x(ys[ys.len() - 1]), [x0, x1], [3, 2]),
            edge(along_y(x0), [0.0, y1], [0, 3]),
        ];
        let line = |t: [f64; 2], from: [f64; 2], to: [f64; 2]| b::Curve2::Spline { knots: vec![t[0], t[0], t[1], t[1]], points: vec![from, to] };
        let uses = vec![
            b::OrientedEdge { edge: 0, forward: true, pcurve: line([x0, x1], [x0, 0.0], [x1, 0.0]).into() },
            b::OrientedEdge { edge: 1, forward: true, pcurve: line([0.0, y1], [x1, 0.0], [x1, y1]).into() },
            b::OrientedEdge { edge: 2, forward: false, pcurve: line([x0, x1], [x0, y1], [x1, y1]).into() },
            b::OrientedEdge { edge: 3, forward: false, pcurve: line([0.0, y1], [x0, 0.0], [x0, y1]).into() },
        ];
        let points = xs.iter().map(|x| ys.iter().map(|y| [x[0], y[0], x[1] + y[1]]).collect()).collect();
        let surface = b::Surface::Spline { u_knots: ku.clone(), v_knots: kv.clone(), points };
        let vertex = |x: f64, y: f64| b::Vertex { point: [x, y, 0.8], tolerance: 1e-7 };
        let loose = b::Brep {
            version: b::VERSION,
            tolerance: 1e-7,
            regions: vec![b::Region { shells: vec![0], void: false }],
            shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
            faces: vec![b::Face { nurbs: None, surface, domain: [[x0, x1], [0.0, y1]], loops: vec![b::Loop::Edges { edges: uses }] }],
            edges,
            vertices: vec![vertex(x0, 0.0), vertex(x1, 0.0), vertex(x1, y1), vertex(x0, y1)],
        };
        Body::from_record(loose.canonical().unwrap().brep).unwrap()
    }

    /// The radius read on the face, and that its place is (`x`, 4, `z`) and the radius `want`.
    fn reads(body: &Body, want: f64, x: f64, z: f64) {
        let (r, at) = face_min_radius(body, 0).unwrap().unwrap();
        assert!((r - want).abs() < 1e-6 * want, "radius {r} at {at:?}, not {want}");
        assert!(at.dist(Vec3::new(x, 4.0, z)) < 1e-5, "{at:?}, not ({x}, 4, {z})");
    }

    /// Two bends of 1 mm (at x = 21) and 1.5 mm (at x = 44) on one face of 64 spans: the 1 mm one
    /// is read (#36107). 32 even stations stand on every other knot, so on the wider bend's
    /// centre and a whole span off the tighter one's, where the face bends less: a search from
    /// the sharpest station alone read 1.5.
    #[test]
    fn the_tighter_of_two_bends_is_read() {
        reads(&graph(&whole(64), &[(21, 0.5), (44, 1.0 / 3.0)], [0.0, 64.0]), 1.0, 21.0, 1.0 / 3.0);
    }

    /// The same face cut at x = 30: the tighter bend is on the surface but not on the face, so the
    /// other one is its smallest radius; cut the other way, the tighter one stays.
    #[test]
    fn a_bend_the_trim_cuts_away_is_not_read() {
        let bumps = [(21, 0.5), (44, 1.0 / 3.0)];
        reads(&graph(&whole(64), &bumps, [30.0, 64.0]), 1.5, 44.0, 2.0 / 9.0);
        reads(&graph(&whole(64), &bumps, [0.0, 30.0]), 1.0, 21.0, 1.0 / 3.0);
    }

    /// A bend in spans of 0.03 mm, all of it between two of 32 even stations over the face, is
    /// read: every knot span has its own.
    #[test]
    fn a_bend_in_short_knot_spans_is_read() {
        let breaks = [0.0, 1.0, 2.0, 3.0, 4.0, 4.31, 4.34, 4.37, 4.4, 4.43, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0];
        // 2a/h² = 1 at 4.37 (break 7), 2/3 at 12 (break 17).
        let short = 0.5 * 0.03 * 0.03;
        reads(&graph(&breaks, &[(7, short), (17, 1.0 / 3.0)], [0.0, 16.0]), 1.0, 4.37, 2.0 * short / 3.0);
    }

    /// The look takes every knot span, with fewer stations to each the more there are, down to one.
    #[test]
    fn the_look_takes_every_span_within_its_budget() {
        for (n, stations) in [(1, 32 * 32), (4, 32 * 32), (8, 64 * 64), (10, 40 * 40), (100, 200 * 200), (300, 300 * 300)] {
            let breaks = whole(n);
            let extent = [0.0, n as f64];
            let knots = knots_inside(&cubic(&breaks), extent, None);
            assert_eq!(knots.len(), n - 1);
            let [us, vs] = look_grid([extent; 2], &[knots.clone(), knots]);
            assert_eq!(us.len() * vs.len(), stations, "{n} spans each way");
            assert!(breaks.windows(2).all(|s| us.iter().any(|p| p[0] >= s[0] - 1e-9 && p[1] <= s[1] + 1e-9)), "{n} spans each way");
        }
        // A closed surface's knots, seen from a face that starts elsewhere round it.
        assert_eq!(knots_inside(&whole(4), [2.5, 6.5], Some(4.0)), [3.0, 4.0, 5.0, 6.0]);
    }

    /// Several starts reach a sphere's poles, where its partials vanish and give rounding noise
    /// for a curvature: it is not taken for a bend.
    #[test]
    fn a_pole_is_not_read_as_a_bend() {
        let ball = crate::sphere(Vec3::new(100.0, 0.0, 50.0), 10.0).unwrap();
        for face in 0..ball.record().faces.len() {
            let (r, _) = face_min_radius(&ball, face).unwrap().unwrap();
            assert!((r - 10.0).abs() < 1e-8, "face {face}: {r}");
        }
    }

    /// The curvature-continuous corner patch of a box, a face with several bends (#36107): the radius
    /// read is no larger than that at any point of the face on a grid of 150 by 150, each a radius
    /// the face has. A search from one station alone read 2.57 where the face has 1.89.
    #[test]
    fn no_point_of_a_g2_corner_patch_bends_tighter_than_its_radius() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let edges = [Vec3::new(30.0, 40.0, 20.0), Vec3::new(60.0, 20.0, 20.0), Vec3::new(60.0, 40.0, 10.0)];
        let body = crate::fillet_g2_corners(&block, &edges, 5.0, &[]).unwrap();
        let patch = body.record().faces.iter().position(|f| matches!(f.surface, b::Surface::Spline { .. })).unwrap();
        let (r, _) = face_min_radius(&body, patch).unwrap().unwrap();
        let surface = ExactSurface::new(body.record().faces[patch].parameters()).unwrap();
        let trims = crate::iso::FaceTrims::new(&body, patch).unwrap();
        let [_, [v0, v1]] = trims.extent();
        let mut tightest = f64::INFINITY;
        for row in 0..150 {
            let v = v0 + (v1 - v0) * (f64::from(row) + 0.5) / 150.0;
            for (a, b) in trims.ranges(true, v).unwrap() {
                for k in 0..150 {
                    let u = a + (b - a) * (f64::from(k) + 0.5) / 150.0;
                    let [k1, k2] = solidcore_ops::eval_surface::principal_curvatures(&surface.partials(u, v).unwrap()).unwrap();
                    tightest = tightest.min(1.0 / k1.abs().max(k2.abs()));
                }
            }
        }
        assert!(tightest < 2.0, "the grid sees the bend: {tightest}");
        assert!(r <= tightest, "{r} read, {tightest} on the grid");
    }

    /// A `HeldCurve` with a descending parameter range `[TAU, 0]` that returns `None` outside
    /// `[0, TAU]` must refine cleanly near both ends without stepping outside its domain.
    #[test]
    fn nearest_on_handles_descending_held_curve_intervals() {
        #[derive(Debug)]
        struct DescendingCircle(f64);
        impl solidcraft_kernel_api::HeldCurve for DescendingCircle {
            fn interval(&self) -> [f64; 2] {
                [std::f64::consts::TAU, 0.0]
            }
            fn point(&self, t: f64) -> Option<[f64; 3]> {
                if !t.is_finite() || !(0.0..=std::f64::consts::TAU).contains(&t) {
                    return None;
                }
                Some([self.0 * cad_geom::det::cos(t), self.0 * cad_geom::det::sin(t), 0.0])
            }
            fn tangent(&self, t: f64) -> Option<[f64; 3]> {
                if !t.is_finite() || !(0.0..=std::f64::consts::TAU).contains(&t) {
                    return None;
                }
                Some([cad_geom::det::sin(t), -cad_geom::det::cos(t), 0.0])
            }
        }
        let curve = crate::EdgeCurve::from_held(Box::new(DescendingCircle(20.0)));
        for angle in [0.001_f64, std::f64::consts::TAU - 0.001, 1.234] {
            let at = Vec3::new(20.0 * cad_geom::det::cos(angle), 20.0 * cad_geom::det::sin(angle), 0.0);
            let k = (0..=PICK_SAMPLES)
                .filter_map(|k| {
                    let t = std::f64::consts::TAU * (1.0 - k as f64 / PICK_SAMPLES as f64);
                    curve.point(t).map(|q| (q.dist(at), k))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap()
                .1;
            let d = nearest_on(&curve, k, at).expect("descending interval refines inside domain");
            assert!(d < 1e-6, "angle {angle}: expected ~0, got {d}");
        }
    }

    /// A curve's farthest point along a direction counts only where the curve turns back there
    /// (#28319): half an ellipse from (30, 0) over (0, 20) to (-30, 0) turns back at
    /// (0, 20), and at both its ends along x; along -y and at a slant below it is only cut off.
    /// Along its axis every point is as far. It reads the same from a kernel that holds the edge on
    /// another parameter than its exact form's, backwards or 90 long, and from one that gives the
    /// ellipse as a spline over [0, 1]. The side a turn was picked on is told too, though the
    /// ellipse's turn along (1, -0.1) is cut away.
    #[test]
    fn a_curves_farthest_turn_is_where_it_turns_back_and_never_where_it_is_cut_off() {
        #[derive(Debug)]
        struct Half {
            held: [f64; 2],
            exact: solidcraft_kernel_api::EdgeExact,
        }
        impl solidcraft_kernel_api::HeldCurve for Half {
            fn interval(&self) -> [f64; 2] {
                self.held
            }
            fn point(&self, _: f64) -> Option<[f64; 3]> {
                None
            }
            fn tangent(&self, _: f64) -> Option<[f64; 3]> {
                None
            }
            fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
                Some(self.exact.clone())
            }
        }
        let pi = std::f64::consts::PI;
        let frame = b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
        let ellipse = solidcraft_kernel_api::EdgeExact { curve: b::Curve::Ellipse { frame, radii: [30.0, 20.0] }, form: None, interval: [0.0, pi] };
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let spline = b::Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [30.0, 0.0, 0.0, 1.0],
                [30.0 * w, 20.0 * w, 0.0, w],
                [0.0, 20.0, 0.0, 1.0],
                [-30.0 * w, 20.0 * w, 0.0, w],
                [-30.0, 0.0, 0.0, 1.0],
            ],
        };
        let own = solidcraft_kernel_api::EdgeExact { curve: spline.clone(), form: None, interval: [0.0, 1.0] };
        let form = solidcraft_kernel_api::EdgeExact { form: Some(spline), interval: [0.0, 1.0], ..ellipse.clone() };
        for (held, exact) in [([0.0, pi], &ellipse), ([pi, 0.0], &ellipse), ([0.0, 90.0], &ellipse), ([0.0, 90.0], &own), ([1.0, 0.0], &form)] {
            let curve = crate::EdgeCurve::from_held(Box::new(Half { held, exact: exact.clone() }));
            let turn = |x: f64, y: f64, z: f64| curve.farthest_turn(Vec3::new(x, y, z));
            for (way, at) in [([0.0, 3.0], [0.0, 20.0]), ([1.0, 0.0], [30.0, 0.0]), ([-1.0, 0.0], [-30.0, 0.0])] {
                let found = turn(way[0], way[1], 0.0).unwrap();
                assert!(found.dist(Vec3::new(at[0], at[1], 0.0)) < 1e-12, "{held:?} {way:?}: {found:?}");
            }
            assert_eq!([turn(0.0, -1.0, 0.0), turn(1.0, -1.0, 0.0), turn(0.0, 0.0, 1.0), turn(0.0, 0.0, 0.0)], [None; 4], "{held:?}");
        }
        let curve = crate::EdgeCurve::from_held(Box::new(Half { held: [pi, 0.0], exact: ellipse }));
        let (picked, way) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, -0.1, 0.0));
        assert_eq!((curve.turn_side(way, picked), curve.farthest_turn(way)), (Some(std::cmp::Ordering::Greater), None));
        assert_eq!(curve.turn_side(-way, picked), Some(std::cmp::Ordering::Less));
    }
}
