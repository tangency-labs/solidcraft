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
        Err(e) => Err(KernelError::Failed(format!("edge point: {e}"))),
    }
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
        Ok(found) => Ok(found.map(|b| EdgeBeside { direction: Vec3::from(b.direction), across: b.across, past: b.past, to_end: b.to_end })),
        Err(solidcore_ops::Error::Argument) => Ok(None),
        Err(e) => Err(KernelError::Failed(format!("edge beside a point: {e}"))),
    }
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
    let step = (t1 - t0) / PICK_SAMPLES as f64;
    let mid = t0 + step * k as f64;
    let (mut a, mut b) = ((mid - step).max(t0.min(t1)), (mid + step).min(t0.max(t1)));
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

/// Rows across a face, and stations along each, of the first look for its smallest radius.
const RADIUS_GRID: usize = 32;
/// Most steps of the search that closes in on the sharpest point found by the first look.
const RADIUS_STEPS: usize = 400;
/// Curvatures this small (1/mm) are a face with no bend: no radius.
const FLAT: f64 = 1e-6;

/// The smallest radius of curvature the search finds on face `face` of `body`, and where: the
/// largest principal curvature (either sign) it meets on the face's exact surface, from the
/// surface's own partial derivatives (never from the display mesh). A blend is read on its
/// definition, not its net; a sweep on its net, the face's geometry in the kernel (the sweep's
/// definition gives no second derivatives). A first look samples a grid of points inside the
/// face's trims ([`RADIUS_GRID`] rows each way); a compass search then climbs from the sharpest
/// of them, staying inside the face, until its step is a billionth of the face's parameter
/// extent. It is a sampled search, not a proved maximum: a bend sharper than the grid sees, away
/// from the point it climbs from, can be missed. `None` for a face that does not bend (a plane,
/// or every curvature under [`FLAT`]) or whose surface has no point inside its trims to sample.
///
/// # Errors
/// A face the body does not have, a mesh body, or a surface the kernel cannot read.
pub fn face_min_radius(body: &Body, face: usize) -> Result<Option<(f64, Vec3)>> {
    use solidcore_ops::eval_surface::principal_curvatures;
    body.require_brep("a minimum radius")?;
    crate::guard("minimum radius", || {
        let f = body.record().faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
        if matches!(f.parameters(), solidcore_record::brep::Surface::Plane { .. } | solidcore_record::brep::Surface::PlaneThrough { .. }) {
            return Ok(None);
        }
        let surface = ExactSurface::new(f.parameters()).map_err(|err| KernelError::Failed(format!("minimum radius: {err}")))?;
        // A blend's net only comes within a distance of its definition, which bounds no
        // curvature: it is read on its definition, the face's exact surface.
        let definition = match f.surface {
            solidcore_record::brep::Surface::Blend { .. } => Some(
                solidcore_ops::face_surface::FaceSurface::of(body.record(), face)
                    .map_err(|err| KernelError::Failed(format!("minimum radius: {err}")))?,
            ),
            _ => None,
        };
        // The largest principal curvature at (u, v), as a magnitude, and the point there, from the
        // first and second derivatives only: the higher partials cost more and are not read.
        let sharpness = |u: f64, v: f64| -> Option<(f64, Vec3)> {
            if let Some(exact) = &definition {
                let [k1, k2] = exact.principal_curvatures([u, v]).ok()?;
                let [x, y, z] = exact.point([u, v]).ok()?;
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
        let (du, dv) = ((u1 - u0) / RADIUS_GRID as f64, (v1 - v0) / RADIUS_GRID as f64);
        let mut best: Option<(f64, [f64; 2], Vec3)> = None;
        let keep = |k: f64, uv: [f64; 2], at: Vec3, best: &mut Option<(f64, [f64; 2], Vec3)>| {
            if best.is_none_or(|b| k > b.0) {
                *best = Some((k, uv, at));
            }
        };
        for row in 0..RADIUS_GRID {
            let v = v0 + dv * (row as f64 + 0.5);
            for (a, b) in trims.ranges(true, v)? {
                // Each stretch of the row inside the face, its ends included.
                let steps = (((b - a) / du).ceil() as usize).clamp(1, RADIUS_GRID);
                for k in 0..=steps {
                    let u = a + (b - a) * k as f64 / steps as f64;
                    if let Some((c, at)) = sharpness(u, v) {
                        keep(c, [u, v], at, &mut best);
                    }
                }
            }
        }
        let Some((mut k, mut uv, mut at)) = best else { return Ok(None) };
        // Close in: try a step each way in u and v, take the sharpest that stays in the face,
        // halve the step when none is sharper.
        let (mut su, mut sv) = (du, dv);
        let stop = 1e-9;
        for _ in 0..RADIUS_STEPS {
            if su < (u1 - u0) * stop && sv < (v1 - v0) * stop {
                break;
            }
            let mut moved = false;
            for [mu, mv] in [[su, 0.0], [-su, 0.0], [0.0, sv], [0.0, -sv]] {
                let q = [uv[0] + mu, uv[1] + mv];
                // Inside the face is asked only of a sharper point: the trims cost more than a
                // curvature.
                if let Some((c, p)) = sharpness(q[0], q[1])
                    && c > k
                    && trims.contains(q, [0.0, 0.0])
                {
                    (k, uv, at) = (c, q, p);
                    moved = true;
                }
            }
            if !moved {
                su *= 0.5;
                sv *= 0.5;
            }
        }
        Ok((k > FLAT).then(|| (1.0 / k, at)))
    })
}
