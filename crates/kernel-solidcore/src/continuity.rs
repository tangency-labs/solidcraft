//! Continuity diagnostics across the seams between a body's faces: do the two faces that meet
//! at an edge share a curve (G0), a tangent plane (G1), a curvature (G2), the way that curvature
//! changes across the seam (G3) and the way that change changes (G4)?
//!
//! The stations are taken on the edge itself — the curve both faces are supposed to share — so
//! the numbers describe the B-rep and not a tessellation: each station is projected onto each
//! face's own surface, and the two projections are compared. The gap is the distance between
//! them (G0); the normal angle is the angle between the faces' outward normals there (G1); the
//! curvature jump is the difference of their normal curvatures in the normal section square to
//! the edge, from the second fundamental form of each surface (G2); the curvature-change jump and
//! its rate's jump compare the first and second arc-length derivatives of those normal sections'
//! curvatures across the edge (G3, G4). All three come from each surface's exact partial
//! derivatives ([`solidcraft_kernel_services::brep::normal_section`]), never from samples, and where
//! the edge runs along a knot of a face's spline, from the side of it that face keeps. Each seam's
//! [`SeamReport::order`] is the highest order whose test, and every lower one, its worst station
//! passes. A rolling-ball fillet is
//! tangent to the faces it joins but is not curvature continuous: where it meets a plane its
//! seam reads 0° and 1 / radius, which no chord tolerance would reveal.
//!
//! [`crate::smooth_edges`] decides whether a join needs a *display* line; this module measures
//! the join, and backs the engine's `inspect.continuity`.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::eval_surface::{SectionJet, natural_normal, normal_section};
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::boundary_network::CROSS_TOLERANCE;
use crate::continuity_order::Continuity;
use crate::{KernelError, Result};

/// Bodies with more edges than this are refused rather than sampled for minutes.
pub(crate) const MAX_EDGES: usize = 4096;
/// Most faces a body may have and still be analysed.
const MAX_FACES: usize = 50_000;
/// Stations one call may take over all its edges; edges past the budget are left out and
/// counted in [`ContinuityReport::skipped`].
const MAX_STATIONS: usize = 200_000;
/// Most edges one pick list may name (the full list always fits the station budget).
const MAX_PICKS: usize = 512;

/// What a seam measurement is asked and answers, as values: the interface's.
pub use solidcraft_kernel_api::continuity::{
    ContinuityReport, ContinuityTolerances, DEFAULT_SAMPLES, EdgePick, MAX_SAMPLES, MIN_SAMPLES, SeamReport, SeamStation, SeamVerdict, SeamWorst,
};

/// One value per order a seam is tested for, G0 … G4: the gap, the normal angle, and the jumps of
/// the curvature, of its change, and of that change's rate.
type Metrics = [f64; 5];

/// A station `edge_fraction` along the edge with the five metrics `m` there.
fn seam_station(edge_fraction: f64, m: Metrics) -> SeamStation {
    let [gap_mm, normal_angle_deg, curvature_jump_per_mm, curvature_change_jump_per_mm2, curvature_change_rate_jump_per_mm3] = m;
    SeamStation { edge_fraction, gap_mm, normal_angle_deg, curvature_jump_per_mm, curvature_change_jump_per_mm2, curvature_change_rate_jump_per_mm3 }
}

/// The highest order whose metric, and every lower one, is within its tolerance.
fn highest_met(worst: Metrics, tolerances: Metrics) -> Option<Continuity> {
    let met = worst.iter().zip(tolerances).take_while(|(w, t)| **w <= *t).count();
    met.checked_sub(1).and_then(Continuity::from_order)
}

/// The edge indices `picks` mean, in display-mesh order and without repeats. A point pick uses
/// [`crate::comb_edge_near`], which skips poles and a periodic face's own seam. An empty list
/// means every two-sided seam. Both point and index picks must resolve to an edge between two faces.
pub fn pick_edges(body: &Body, picks: &[EdgePick]) -> Result<Vec<usize>> {
    body.brep_query("continuity", || crate::guard("continuity picks", || pick_seams(body, picks)))
}

fn pick_seams(body: &Body, picks: &[EdgePick]) -> Result<Vec<usize>> {
    if picks.len() > MAX_PICKS {
        return Err(KernelError::Invalid(format!("pick at most {MAX_PICKS} edges")));
    }
    let topology = body.topology();
    if topology.face_count() > MAX_FACES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_FACES} faces")));
    }
    let edges = topology.edge_count();
    if edges > MAX_EDGES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_EDGES} edges")));
    }
    let two_sided = |index: usize| index < edges && topology.edge_faces(index).len() == 2;
    if picks.is_empty() {
        return Ok((0..edges).filter(|&i| two_sided(i)).collect());
    }
    let reach = body.size() * 0.05 + 1e-6;
    let mut out: Vec<usize> = Vec::new();
    for pick in picks {
        let index = match *pick {
            EdgePick::Index(index) => index,
            // At a cylinder's rim the nearest sample can be the vertex it shares with the
            // wall's own seam. Refine on the curves and skip where a face meets itself.
            EdgePick::Point(p) => match crate::comb_edge_near(body, p)? {
                Some((d, index)) if d <= reach => index,
                _ => return Err(KernelError::Invalid(format!("no edge of the body is within {reach:.3} mm of ({}, {}, {})", p.x, p.y, p.z))),
            },
        };
        if !two_sided(index) {
            return Err(KernelError::Invalid(format!("edge {index} of this body is not a seam between two faces")));
        }
        if !out.contains(&index) {
            out.push(index);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Sample the two-sided seams `edges` of `body` (indices in display-mesh order; empty: every
/// one of them) at `samples` stations along each edge's own parameter, the ends included, with
/// the tolerances the seams are judged against.
pub fn seam_diagnostics(body: &Body, edges: &[usize], samples: usize, tolerances: ContinuityTolerances) -> Result<ContinuityReport> {
    body.require_brep("continuity")?;
    if !(MIN_SAMPLES..=MAX_SAMPLES).contains(&samples) {
        return Err(KernelError::Invalid(format!("`samples` must be {MIN_SAMPLES}…{MAX_SAMPLES}")));
    }
    let names = ["gap", "angle", "curvature", "curvature change", "curvature change rate"];
    for (name, value) in names.into_iter().zip(tolerances.by_order()) {
        // A range test also throws out NaN (both comparisons are false).
        if !(0.0..1e9).contains(&value) {
            return Err(KernelError::Invalid(format!("the {name} tolerance must be a finite number, 0 or more")));
        }
    }
    crate::guard("continuity", || measure(body, edges, samples, tolerances))
}

/// The seams along the open edges `chain` of `from` (indices in its display-mesh order) between
/// the face beside each and `made`, a surface built on them ([`crate::boundary_surface`]): the
/// report [`seam_diagnostics`] gives of a body's own seams, though the two are bodies of their own.
/// An edge can run on past the surface's corners: only the part between them is measured, and an
/// edge that is all past them is left out. Where `made` holds that part as seams (it was joined
/// into `from`'s body), every one of them is measured there. A sheet of one face has no side of its
/// own to be out on, so its normal is taken on the neighbour's side.
pub(crate) fn seams_beside(from: &Body, chain: &[usize], made: &Body, samples: usize, tolerances: ContinuityTolerances) -> Result<ContinuityReport> {
    if !(MIN_SAMPLES..=MAX_SAMPLES).contains(&samples) {
        return Err(KernelError::Invalid(format!("`samples` must be {MIN_SAMPLES}…{MAX_SAMPLES}")));
    }
    let Topology { record, adjacent, outward } = topology(from)?;
    let built = made.record();
    let corners: Vec<Vec3> = built.vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect();
    // The parts of the edges between `made`'s corners, each with the edge of `made` along it.
    let reach = (2.0 * CROSS_TOLERANCE).max(made.tolerance());
    let mut parts = Vec::new();
    for &index in chain {
        let edge = record.edges.get(index).ok_or_else(|| KernelError::Invalid(format!("the body has no edge {index}")))?;
        let curve = ExactCurve::read(edge.parameters()).map_err(|_| KernelError::Failed(format!("continuity: edge {index} can't be evaluated")))?;
        for [t0, t1] in between_corners(&curve, edge.interval, &corners, reach) {
            let along = match curve.point(t0 + (t1 - t0) * 0.5) {
                Some(middle) => crate::comb_edge_near(made, middle)?.filter(|(d, _)| *d <= reach).map(|(_, along)| along),
                None => None,
            };
            parts.push((index, [t0, t1], along));
        }
    }
    // Joined: the parts are seams of the body the surface went into.
    let mut shared: Vec<usize> = Vec::new();
    for along in parts.iter().filter_map(|(.., along)| *along) {
        if made.topology().edge_faces(along).len() == 2 && !shared.contains(&along) {
            shared.push(along);
        }
    }
    let mut out = ContinuityReport { seams: Vec::new(), skipped: 0, unmeasured: 0 };
    if !shared.is_empty() {
        for seam in shared {
            let ContinuityReport { seams, skipped, unmeasured } = measure(made, &[seam], samples, tolerances)?;
            out.seams.extend(seams);
            out.skipped += skipped;
            out.unmeasured += unmeasured;
        }
        return Ok(out);
    }
    let [face] = built.faces.as_slice() else {
        out.skipped = chain.len();
        return Ok(out);
    };
    // A surface that is nowhere on its curve has no part to tell: all of it is measured.
    if parts.iter().any(|(.., along)| along.is_some()) {
        parts.retain(|(.., along)| along.is_some());
    }
    for (index, interval, _) in parts {
        let (Some(&[beside]), Some(edge)) = (adjacent.get(index).map(Vec::as_slice), record.edges.get(index)) else {
            out.skipped += 1;
            continue;
        };
        let curve = ExactCurve::read(edge.parameters()).map_err(|_| KernelError::Failed(format!("continuity: edge {index} can't be evaluated")))?;
        let own = |outward: bool| {
            let f = record.faces.get(beside)?;
            FaceSurface::new(f.parameters(), outward, crate::bridge::boundary_runs_along(&record, beside, index))
        };
        let side = outward.get(beside).copied().unwrap_or(true);
        // Measured with the sheet's normal either way: on the neighbour's side it is the one that
        // leaves the smaller angle.
        let measured = |outward: bool| {
            let sheet = FaceSurface::new(face.parameters(), outward, None)?;
            seam(index, &curve, interval, own(side)?, sheet, samples, tolerances)
        };
        let report = [true, false].into_iter().filter_map(measured).min_by(|a, b| a.normal_angle_deg.value.total_cmp(&b.normal_angle_deg.value));
        match report {
            Some(report) => out.seams.push(report),
            None => out.unmeasured += 1,
        }
    }
    Ok(out)
}

/// The parts of `curve` over `[t0, t1]` between the `corners` on it (within `reach`), in order; the
/// whole where none lies between its ends. A corner beside an end cuts off no part of its own.
fn between_corners(curve: &ExactCurve, [t0, t1]: [f64; 2], corners: &[Vec3], reach: f64) -> Vec<[f64; 2]> {
    let off = |p: Vec3, t: f64| curve.point(t).map_or(f64::INFINITY, |q| q.dist(p));
    let ends = [t0, t1].map(|t| curve.point(t));
    let mut cuts: Vec<f64> = corners
        .iter()
        .filter(|p| !ends.iter().flatten().any(|e| e.dist(**p) <= reach))
        .filter_map(|p| {
            let t = crate::boundary_network::nearest_parameter(|t| off(*p, t), [t0, t1]);
            (off(*p, t) <= reach && t > t0 && t < t1).then_some(t)
        })
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let starts = std::iter::once(t0).chain(cuts.iter().copied());
    starts.zip(cuts.iter().copied().chain(std::iter::once(t1))).map(|(a, z)| [a, z]).collect()
}

/// The body's record with, per edge, the faces it bounds (each once: a periodic face's own seam
/// bounds one), and per face whether its surface's natural normal points out of the material;
/// refused past the caps.
struct Topology {
    record: std::sync::Arc<b::Brep>,
    adjacent: Vec<Vec<usize>>,
    outward: Vec<bool>,
}

fn topology(body: &Body) -> Result<Topology> {
    // Measured on solidcore's own form of the body: its faces' parameters and edges' pcurves.
    let record = crate::native::shared_brep_record(body)?;
    if record.faces.len() > MAX_FACES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_FACES} faces")));
    }
    if record.edges.len() > MAX_EDGES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_EDGES} edges")));
    }
    let adjacent = record
        .edges
        .iter()
        .map(|e| {
            let mut faces: Vec<usize> = e.uses.iter().map(|u| u.face as usize).collect();
            faces.sort_unstable();
            faces.dedup();
            faces
        })
        .collect();
    // A face's side in the first shell that uses it (canonical order walks faces that way).
    let mut outward: Vec<Option<bool>> = vec![None; record.faces.len()];
    for shell in &record.shells {
        if let b::Shell::Faces { faces, .. } = shell {
            for f in faces {
                if let Some(slot) = outward.get_mut(f.face as usize) {
                    slot.get_or_insert(f.forward);
                }
            }
        }
    }
    let outward = outward.into_iter().map(|o| o.unwrap_or(true)).collect();
    Ok(Topology { record, adjacent, outward })
}

/// Is the edge at `index` shared by (exactly) two faces of the body?
fn two_sided(adjacent: &[Vec<usize>], index: usize) -> bool {
    adjacent.get(index).is_some_and(|faces| faces.len() == 2)
}

fn measure(body: &Body, edges: &[usize], samples: usize, tolerances: ContinuityTolerances) -> Result<ContinuityReport> {
    let Topology { record, adjacent, outward } = topology(body)?;
    let mut selected: Vec<usize> = Vec::new();
    let mut skipped = 0usize;
    if edges.is_empty() {
        for index in 0..record.edges.len() {
            if two_sided(&adjacent, index) {
                selected.push(index);
            } else {
                skipped += 1;
            }
        }
    } else {
        selected.extend(edges.iter().copied());
        selected.sort_unstable();
        selected.dedup();
        for &index in &selected {
            if index >= record.edges.len() {
                return Err(KernelError::Invalid(format!("the body has no edge {index}")));
            }
            if !two_sided(&adjacent, index) {
                return Err(KernelError::Invalid(format!("edge {index} of this body is not a seam between two faces")));
            }
        }
    }
    let face = |i: usize, edge: usize| -> Option<FaceSurface> {
        let f = record.faces.get(i)?;
        FaceSurface::new(f.parameters(), outward.get(i).copied().unwrap_or(true), crate::bridge::boundary_runs_along(&record, i, edge))
    };
    let mut seams = Vec::new();
    let mut unmeasured = 0usize;
    let mut budget = MAX_STATIONS;
    for index in selected {
        let Some([first, second]) = adjacent.get(index).and_then(|f| <[usize; 2]>::try_from(f.as_slice()).ok()) else { continue };
        let Some(edge) = record.edges.get(index) else { continue };
        // Every edge costs `samples` stations; a run out of budget stops cleanly.
        if budget < samples {
            skipped += 1;
            continue;
        }
        budget -= samples;
        let report = match (face(first, index), face(second, index), ExactCurve::read(edge.parameters())) {
            (Some(a), Some(b), Ok(curve)) => seam(index, &curve, edge.interval, a, b, samples, tolerances),
            _ => None,
        };
        match report {
            Some(report) => seams.push(report),
            None => unmeasured += 1,
        }
    }
    Ok(ContinuityReport { seams, skipped, unmeasured })
}

/// One edge's worst gap, normal angle and jumps of curvature, its change and that change's rate.
fn seam(
    index: usize,
    curve: &ExactCurve,
    [t0, t1]: [f64; 2],
    mut on_a: FaceSurface,
    mut on_b: FaceSurface,
    samples: usize,
    tolerances: ContinuityTolerances,
) -> Option<SeamReport> {
    // The station fractions: 0 at the edge's start, 1 at its end.
    let steps = samples.checked_sub(1)?;
    let mut worst: [Option<SeamWorst>; 5] = [None; 5];
    let mut points = Vec::with_capacity(samples);
    let mut stations = Vec::with_capacity(samples);
    for k in 0..samples {
        let f = k as f64 / steps as f64;
        let Some((at, tangent)) = curve.derivs(t0 + (t1 - t0) * f) else { continue };
        let Some(metrics) = station(at, tangent, &mut on_a, &mut on_b) else { continue };
        points.push(at);
        stations.push(seam_station(f, metrics));
        for (w, value) in worst.iter_mut().zip(metrics) {
            keep(w, value, at, f);
        }
    }
    let [gap, angle, jump, change, rate] = worst;
    let [gap, angle, jump, change, rate] = [gap?, angle?, jump?, change?, rate?];
    let order = highest_met([gap.value, angle.value, jump.value, change.value, rate.value], tolerances.by_order());
    let length = points.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.dist(*b))).sum();
    Some(SeamReport {
        edge: index,
        length,
        samples: points.len(),
        gap_mm: gap,
        normal_angle_deg: angle,
        curvature_jump_per_mm: jump,
        curvature_change_jump_per_mm2: change,
        curvature_change_rate_jump_per_mm3: rate,
        order,
        verdict: SeamVerdict::of(order),
        points,
        stations,
    })
}

/// The five metrics at the seam point `at` (edge tangent `tangent`): both projections and both
/// faces' normal sections square to the seam, or the station says nothing.
fn station(at: Vec3, tangent: Vec3, on_a: &mut FaceSurface, on_b: &mut FaceSurface) -> Option<Metrics> {
    if !at.is_finite() {
        return None;
    }
    let tangent = tangent.normalized()?;
    let ((qa, na, ja), (qb, nb, jb)) = (on_a.read(at, tangent)?, on_b.read(at, tangent)?);
    // The faces' outward normals agree on a smooth seam; where they are opposed (a knife edge)
    // the sections are compared in one frame: face b's normal and its across direction both turn
    // round, so its k-th derivative of curvature reads (−1)^(k+1) times as much in face a's.
    let opposed = na.dot(nb) < 0.0;
    let jump = |k: usize, a: f64, b: f64| {
        let flip = if opposed && k.is_multiple_of(2) { -1.0 } else { 1.0 };
        (a - flip * b).abs()
    };
    let [ka, ca, ra] = ja.values();
    let [kb, cb, rb] = jb.values();
    Some([qa.dist(qb), na.dot(nb).clamp(-1.0, 1.0).det_acos().to_degrees(), jump(0, ka, kb), jump(1, ca, cb), jump(2, ra, rb)])
}

/// The direction in which a face's curvature is read at a seam: across the edge, square to it,
/// inside the face's tangent plane (a zero vector where the edge runs along the normal, which
/// leaves that station unmeasured).
fn across(normal: Vec3, tangent: Vec3) -> Vec3 {
    normal.cross(tangent)
}

/// Keep the largest value seen, with where it was found.
fn keep(worst: &mut Option<SeamWorst>, value: f64, at: Vec3, edge_fraction: f64) {
    if value.is_finite() && worst.is_none_or(|w| value > w.value) {
        *worst = Some(SeamWorst { value, at, edge_fraction });
    }
}

/// A face's surface, kept over the stations of one edge so each search can start at the last
/// answer (stations run along the edge, so the parameters move smoothly).
struct FaceSurface {
    surface: ExactSurface,
    /// +1 where the natural normal points out of the material, −1 where it points in.
    side: f64,
    /// Whether the face's boundary runs along the edge or against it, `None` where the face is on
    /// both sides of it.
    forward: Option<bool>,
    hint: Option<[f64; 2]>,
}

impl FaceSurface {
    fn new(surface: &b::Surface, outward: bool, forward: Option<bool>) -> Option<Self> {
        Some(Self { surface: ExactSurface::new(surface).ok()?, side: if outward { 1.0 } else { -1.0 }, forward, hint: None })
    }

    /// The nearest point of the surface to `p`, the outward unit normal there and the
    /// parameters. `None` where the search or the normal is unusable.
    fn project(&mut self, p: Vec3) -> Option<(Vec3, Vec3, [f64; 2])> {
        let uv = self.surface.project(p, self.hint, f64::INFINITY).or_else(|| self.surface.project(p, None, f64::INFINITY))?;
        let (q, su, sv) = self.surface.derivs(uv[0], uv[1])?;
        if !q.is_finite() {
            return None;
        }
        let normal = (su.cross(sv) * self.side).normalized()?;
        self.hint = Some(uv);
        Some((q, normal, uv))
    }

    /// The surface's nearest point to `p` on the edge, the outward unit normal there and the face's
    /// normal section [`across`] the edge (whose unit tangent is `tangent`): its curvature
    /// `κ = n · r″` and κ's first two arc-length derivatives, from the surface's exact partials. A
    /// plane reads 0 and a cylinder of radius `R`, across its axis, −1 / R (bending towards its
    /// axis). Where the edge runs along a knot of the surface, they are those of the side the face
    /// keeps: the other side can bend differently and is no part of it (#36839). `None` at a
    /// degenerate parameter point (a cone's apex).
    fn read(&mut self, p: Vec3, tangent: Vec3) -> Option<(Vec3, Vec3, SectionJet)> {
        let (q, normal, uv) = self.project(p)?;
        let direction = across(normal, tangent);
        let run = self.forward.map(|forward| if forward { tangent } else { -tangent });
        if let Some(kept) = run.and_then(|run| self.surface.partials_kept(uv, run, direction)) {
            let normal = natural_normal(&kept)? * self.side;
            return Some((q, normal, normal_section(&kept, normal, across(normal, tangent))?));
        }
        Some((q, normal, normal_section(&self.surface.partials(uv[0], uv[1])?, normal, direction)?))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcore_record::{Plane, Seg2};

    fn tolerances() -> ContinuityTolerances {
        ContinuityTolerances::default()
    }

    fn box_body() -> Body {
        crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap()
    }

    fn report(body: &Body) -> ContinuityReport {
        seam_diagnostics(body, &[], 33, tolerances()).unwrap()
    }

    #[test]
    fn a_box_edge_is_a_gap_free_right_angle() {
        let body = box_body();
        let r = report(&body);
        assert_eq!(r.seams.len(), 12, "a box has twelve edges");
        assert_eq!(r.skipped, 0);
        for seam in &r.seams {
            assert!(seam.gap_mm.value < 1e-6, "gap {}", seam.gap_mm.value);
            assert!((seam.normal_angle_deg.value - 90.0).abs() < 1e-9, "angle {}", seam.normal_angle_deg.value);
            assert!(seam.curvature_jump_per_mm.value < 1e-9, "jump {}", seam.curvature_jump_per_mm.value);
            assert_eq!(seam.verdict, SeamVerdict::Sharp);
            assert_eq!(seam.order, Some(Continuity::G0));
            assert_eq!(seam.samples, 33);
            assert!((seam.length - 10.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_box_edges_extremes_through_solidcore_are_right_angles_with_no_curvature_jump() {
        // Two planes square to each other: 90° all along, no curvature on either side.
        let extremes = box_body().seam_extremes(33).unwrap();
        assert_eq!(extremes.seams.len(), 12, "a box has twelve edges");
        assert!(extremes.unmeasured.is_empty());
        let mut edges: Vec<usize> = extremes.seams.iter().map(|s| s.edge).collect();
        edges.dedup();
        assert_eq!(edges, (0..12).collect::<Vec<_>>(), "each record edge once, in record order");
        for seam in &extremes.seams {
            assert!((seam.normal_angle_deg - 90.0).abs() < 1e-9, "{seam:?}");
            assert!(seam.curvature_jump_per_mm < 1e-9, "{seam:?}");
            assert!(!seam.smooth_at_stations && seam.kink_proved, "{seam:?}");
        }
        assert!(box_body().seam_extremes(2).is_err(), "fewer stations than the two ends and the middle");
    }

    #[test]
    fn a_seams_gap_alone_does_not_make_it_rough_at_its_stations() {
        // Check Form CAD counts the seams past the angle or the curvature jump (#24047): a seam
        // whose faces meet tangent and curvature continuous but 0.01 mm apart, past the 0.001 mm
        // gap, fails solidcore's order at the stations through G0 and still counts as smooth.
        use solidcore_ops::continuity::{ContinuityTolerances as Tolerances, G1AllAlong, SeamReport, SeamStation};
        let defaults = tolerances();
        let tolerances = Tolerances {
            gap_mm: defaults.gap_mm,
            angle_rad: defaults.angle_deg.to_radians(),
            curvature_per_mm: defaults.curvature_per_mm,
            curvature_change_per_mm2: defaults.curvature_change_per_mm2,
            curvature_change_rate_per_mm3: defaults.curvature_change_rate_per_mm3,
        };
        let station = |gap_mm: f64, angle_deg: f64, jump: f64| SeamStation {
            edge_fraction: 0.0,
            point: [0.0; 3],
            gap_mm,
            normal_angle_rad: angle_deg.to_radians(),
            normal_angle_deg: angle_deg,
            curvature_jump_per_mm: jump,
            curvature_change_jump_per_mm2: 0.0,
            curvature_change_rate_jump_per_mm3: 0.0,
        };
        let seam = |station: SeamStation| SeamReport {
            edge: 7,
            stations: vec![station],
            worst: [0; 5],
            order_at_stations: None,
            g1_all_along: G1AllAlong::Tangent,
        };
        assert!(0.01 > defaults.gap_mm, "the station's gap is past the tolerance");
        let gap_only = crate::body::seam_extreme(&seam(station(0.01, 0.0, 0.0)), &tolerances).unwrap();
        assert!(gap_only.smooth_at_stations && !gap_only.kink_proved, "{gap_only:?}");
        assert_eq!(gap_only.edge, 7);
        // the angle and the curvature still judge, a value that is not a number fails
        for rough in [station(0.0, 2.0, 0.0), station(0.0, 0.0, 0.02), station(0.0, f64::NAN, 0.0)] {
            let extreme = crate::body::seam_extreme(&seam(rough), &tolerances).unwrap();
            assert!(!extreme.smooth_at_stations, "{extreme:?}");
        }
    }

    #[test]
    fn a_fillet_seam_is_tangent_with_the_fillets_curvature_jump() {
        let body = box_body();
        let rounded = crate::fillet(&body, &[Vec3::new(10.0, 10.0, 5.0)], 4.0).unwrap();
        let r = report(&rounded);
        // The rounded edge is replaced by the blend face: two tangent seams along it, the two
        // arcs where the blend meets the ends of the edge, and the box's other eleven edges.
        assert_eq!(r.seams.len(), 15);
        let tangent: Vec<&SeamReport> = r.seams.iter().filter(|s| s.normal_angle_deg.value < 0.01).collect();
        assert_eq!(tangent.len(), 2, "the fillet meets its two neighbours tangentially");
        for seam in &tangent {
            assert!(seam.gap_mm.value < 1e-6);
            assert!(seam.curvature_jump_per_mm.value.is_finite());
            assert!((seam.curvature_jump_per_mm.value - 0.25).abs() < 1e-6, "1 / radius, got {}", seam.curvature_jump_per_mm.value);
            assert_eq!(seam.verdict, SeamVerdict::CurvatureJump);
            // A plane tangent to a cylinder: G1, not G2. Neither section's curvature changes.
            assert_eq!(seam.order, Some(Continuity::G1));
            assert!(seam.curvature_change_jump_per_mm2.value < 1e-9 && seam.curvature_change_rate_jump_per_mm3.value < 1e-9);
        }
        assert_eq!(r.seams.iter().filter(|s| s.verdict == SeamVerdict::Sharp).count(), 13);
    }

    #[test]
    fn a_line_tangent_into_an_arc_reports_one_over_its_radius() {
        use solidcore_record::{Loop2, Region2, Seg2, Vec2};
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let outer = Loop2 {
            segs: vec![
                Seg2::Arc { center: v(10.0, 0.0), radius: 5.0, start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: v(10.0, 5.0), b: v(-10.0, 5.0) },
                Seg2::Arc { center: v(-10.0, 0.0), radius: 5.0, start: std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: v(-10.0, -5.0), b: v(10.0, -5.0) },
            ],
        };
        let body = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 3.0).unwrap().remove(0);
        let r = report(&body);
        let joins: Vec<&SeamReport> = r.seams.iter().filter(|s| s.normal_angle_deg.value < 0.01).collect();
        assert_eq!(joins.len(), 4, "a slot has four line-to-arc joins");
        for seam in joins {
            assert!(
                seam.curvature_jump_per_mm.value > 0.19 && seam.curvature_jump_per_mm.value < 0.21,
                "1 / 5, got {}",
                seam.curvature_jump_per_mm.value
            );
        }
    }

    /// A 3 mm tall prism over a profile that runs along a line from (-20, 0) to the origin, on
    /// into `transition` (starting at the origin, leaving along +x), and back straight to
    /// (-20, 20): its one tangent wall seam is the line meeting the transition.
    fn line_into(transition: Seg2) -> Body {
        use solidcore_record::{Loop2, Region2, Vec2};
        let end = match transition {
            Seg2::Cubic { p3, .. } => p3,
            Seg2::Bezier { n, p } => p[usize::from(n)],
            _ => Vec2::new(0.0, 0.0),
        };
        let outer = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-20.0, 0.0), b: Vec2::new(0.0, 0.0) },
                transition,
                Seg2::Line { a: end, b: Vec2::new(-20.0, 20.0) },
                Seg2::Line { a: Vec2::new(-20.0, 20.0), b: Vec2::new(-20.0, 0.0) },
            ],
        };
        crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 3.0).unwrap().remove(0)
    }

    /// The one seam of `body` where the faces are tangent.
    fn tangent_seam(body: &Body) -> SeamReport {
        let r = report(body);
        let mut tangent: Vec<SeamReport> = r.seams.into_iter().filter(|s| s.normal_angle_deg.value < 0.01).collect();
        assert_eq!(tangent.len(), 1, "{tangent:?}");
        tangent.remove(0)
    }

    /// A plane into a cubic whose first three control points lie on the plane's line: the cubic
    /// starts with zero curvature (G2), but its curvature changes there. For control points
    /// (0,0), (L,0), (2L,0), (3L,H): B′ = (3L, 0), B″ = 0 and B‴ = (0, 6H) at the start, so
    /// dκ/dt = (x′y‴ − y′x‴) / |B′|³ = 2H / (3L²) and, at ds/dt = 3L, dκ/ds = 2H / (9L³): with
    /// L = H = 10, 2 / 900 per mm².
    #[test]
    fn a_plane_into_a_g2_transition_is_curvature_continuous_but_not_g3() {
        use solidcore_record::Vec2;
        let v = Vec2::new;
        let body = line_into(Seg2::Cubic { p0: v(0.0, 0.0), p1: v(10.0, 0.0), p2: v(20.0, 0.0), p3: v(30.0, 10.0) });
        let seam = tangent_seam(&body);
        assert!(seam.curvature_jump_per_mm.value < 1e-9, "{}", seam.curvature_jump_per_mm.value);
        let change = seam.curvature_change_jump_per_mm2.value;
        assert!((change - 2.0 / 900.0).abs() < 1e-9, "dκ/ds 2/900, got {change}");
        assert_eq!(seam.order, Some(Continuity::G2));
        assert_eq!(seam.verdict, SeamVerdict::Smooth, "G2 is still smooth to the older verdict");
    }

    /// A plane into a quartic whose first four control points are evenly spaced on the plane's
    /// line: curvature and its change both start at zero (G3), but the change's rate does not.
    /// For (0,0), (L,0), (2L,0), (3L,0), (4L,H): B′ = (4L, 0), B″ = B‴ = 0 and B⁗ = (0, 24H),
    /// so d²κ/dt² = (x′y⁗ − y′x⁗) / |B′|³ = 3H / (2L²) and, at ds/dt = 4L, d²κ/ds² = 3H / (32L⁴):
    /// with L = 5, H = 10, 3 / 2000 per mm³.
    #[test]
    fn a_plane_into_a_g3_transition_holds_the_change_of_curvature_but_not_g4() {
        use solidcore_record::Vec2;
        let mut p = [Vec2::new(0.0, 0.0); solidcore_record::MAX_BEZIER_CTRL];
        for (k, q) in [(5.0, 0.0), (10.0, 0.0), (15.0, 0.0), (20.0, 10.0)].into_iter().enumerate() {
            p[k + 1] = Vec2::new(q.0, q.1);
        }
        let body = line_into(Seg2::Bezier { n: 4, p });
        let seam = tangent_seam(&body);
        assert!(seam.curvature_jump_per_mm.value < 1e-9 && seam.curvature_change_jump_per_mm2.value < 1e-9, "{seam:?}");
        let rate = seam.curvature_change_rate_jump_per_mm3.value;
        assert!((rate - 3.0 / 2000.0).abs() < 1e-9, "d²κ/ds² 3/2000, got {rate}");
        assert_eq!(seam.order, Some(Continuity::G3));
        // Within a looser rate tolerance the same seam reads G4.
        let loose = ContinuityTolerances { curvature_change_rate_per_mm3: 1e-2, ..tolerances() };
        let r = seam_diagnostics(&body, &[seam.edge], 33, loose).unwrap();
        assert_eq!(r.seams[0].order, Some(Continuity::G4));
    }

    #[test]
    fn the_highest_order_met_needs_every_order_below_it() {
        let tol = [1.0; 5];
        assert_eq!(highest_met([0.0; 5], tol), Some(Continuity::G4));
        assert_eq!(highest_met([0.0, 0.0, 2.0, 0.0, 0.0], tol), Some(Continuity::G1), "a G2 failure caps the order");
        assert_eq!(highest_met([2.0, 0.0, 0.0, 0.0, 0.0], tol), None, "faces that do not meet have no order");
        assert_eq!(highest_met([0.0, 0.0, 0.0, f64::NAN, 0.0], tol), Some(Continuity::G2), "NaN never passes");
        for (order, verdict) in [(None, SeamVerdict::Gap), (Some(Continuity::G0), SeamVerdict::Sharp), (Some(Continuity::G3), SeamVerdict::Smooth)] {
            assert_eq!(SeamVerdict::of(order), verdict);
        }
    }

    #[test]
    fn continuity_finds_the_whole_stitched_rim_at_every_tube_seam_angle() {
        use solidcore_record::{Loop2, Region2, Vec2};

        let circle = Loop2::circle(Vec2::ZERO, 20.);
        let clockwise = vec![Seg2::Arc { center: Vec2::ZERO, radius: 20., start: 0., sweep: -std::f64::consts::TAU }];
        let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
        let lower = crate::extrude_sheet(&Plane::XY.offset(-15.), std::slice::from_ref(&circle.segs), 0., 15.).unwrap();
        let rim = |degrees: f64| {
            let (s, c) = degrees.to_radians().det_sin_cos();
            EdgePick::Point(Vec3::new(20. * c, 20. * s, 0.))
        };
        // Probe between the curve samples as well as at the wall's own seam.
        let probes: Vec<_> = (0..36).map(|i| rim(f64::from(i * 10) + 3.5)).collect();
        for angle in (0..360).step_by(15).map(f64::from).chain([37.2, 241.6]) {
            let (s, c) = angle.to_radians().det_sin_cos();
            let plane = Plane::new(Vec3::ZERO, Vec3::new(c, s, 0.), Vec3::new(-s, c, 0.)).unwrap();
            let wall = crate::extrude_sheet(&plane, std::slice::from_ref(&circle.segs), 0., 15.).unwrap();
            let reversed = crate::extrude_sheet(&plane, std::slice::from_ref(&clockwise), 0., 15.).unwrap();
            let loft = crate::loft_sheet(&[(plane, circle.segs.clone()), (plane.offset(15.), circle.segs.clone())]).unwrap();
            for (base, top) in [(&disc, &wall), (&disc, &reversed), (&disc, &loft), (&lower, &wall)] {
                let body = crate::surfaces::stitch_at_requested_tolerance(&[base, top], 0.).unwrap();
                let edges = pick_edges(&body, &probes).unwrap();
                assert_eq!(edges, pick_edges(&body, &[]).unwrap(), "{angle}°");
                assert!(pick_edges(&body, &[rim(angle)]).is_ok(), "{angle}°");
                // Points just to either side of a split must find different arcs.
                assert_eq!(pick_edges(&body, &[rim(angle - 0.1), rim(angle + 0.1)]).unwrap(), edges, "{angle}°");
                let report = seam_diagnostics(&body, &edges, DEFAULT_SAMPLES, tolerances()).unwrap();
                assert_eq!(report.seams.len(), edges.len());
                assert!(report.seams.iter().all(|seam| seam.order.is_some()), "{angle}°");
                // The opposite end of the tube really is open.
                assert!(pick_edges(&body, &[EdgePick::Point(Vec3::new(20., 0., 15.))]).is_err());
            }
        }
    }

    /// A flat sheet in the XZ plane from `x[0]` to `x[1]` and `z[0]` to `z[1]`.
    fn flat(x: [f64; 2], z: [f64; 2]) -> Body {
        let line = Seg2::Line { a: solidcore_record::Vec2::new(x[0], 0.0), b: solidcore_record::Vec2::new(x[1], 0.0) };
        crate::extrude_sheet(&Plane::XY, &[vec![line]], z[0], z[1]).unwrap()
    }

    /// An edge 30 long beside a sheet that takes 20 of it, from 4 to 24, is measured along those 20
    /// (#40199 review), and all of it where the two are sewn: with a third sheet the 20 are a seam
    /// of 8 and one of 12, neither of them at the edge's middle alone.
    #[test]
    fn an_edge_that_runs_past_the_corners_is_measured_between_them() {
        let from = flat([0.0, 10.0], [0.0, 30.0]);
        let edge = crate::comb_edge_near(&from, Vec3::new(10.0, 0.0, 15.0)).unwrap().unwrap().1;
        let beside = |made: &Body| {
            let r = seams_beside(&from, &[edge], made, 33, tolerances()).unwrap();
            assert_eq!((r.skipped, r.unmeasured), (0, 0));
            for seam in &r.seams {
                assert!(seam.gap_mm.value < 1e-9 && seam.normal_angle_deg.value < 1e-6, "{seam:?}");
                assert!(seam.points.iter().all(|p| (4.0 - 1e-9..=24.0 + 1e-9).contains(&p.z)), "{seam:?}");
            }
            let mut lengths: Vec<f64> = r.seams.iter().map(|s| s.length).collect();
            lengths.sort_by(f64::total_cmp);
            lengths
        };
        let near = |got: &[f64], want: &[f64]| {
            assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?} against {want:?}");
        };
        let (whole, low, high) = (flat([10.0, 20.0], [4.0, 24.0]), flat([10.0, 20.0], [4.0, 12.0]), flat([10.0, 20.0], [12.0, 24.0]));
        near(&beside(&whole), &[20.0]);
        near(&beside(&crate::stitch(&[&from, &whole], 0.01).unwrap()), &[20.0]);
        near(&beside(&crate::stitch(&[&from, &low, &high], 0.01).unwrap()), &[8.0, 12.0]);
    }

    #[test]
    fn picks_refuse_what_is_not_there() {
        let body = box_body();
        let all = pick_edges(&body, &[]).unwrap();
        assert_eq!(all.len(), 12);
        // The edge up the corner at (0, 0), beside a point in the middle of a face.
        let picked = pick_edges(&body, &[EdgePick::Point(Vec3::new(0.0, 0.0, 5.0)), EdgePick::Index(all[0])]).unwrap();
        assert_eq!(picked.len(), 2);
        assert!(pick_edges(&body, &[EdgePick::Index(999)]).is_err());
        assert!(pick_edges(&body, &[EdgePick::Point(Vec3::new(0.0, 5.0, 5.0))]).is_err(), "a point on a face is not on an edge");
        assert!(pick_edges(&body, &[EdgePick::Point(Vec3::new(500.0, 0.0, 0.0))]).is_err());
        assert!(seam_diagnostics(&body, &[], 2, tolerances()).is_err());
        assert!(seam_diagnostics(&body, &[], 258, tolerances()).is_err());
        assert!(seam_diagnostics(&body, &[], 33, ContinuityTolerances { gap_mm: f64::NAN, ..tolerances() }).is_err());
        assert!(seam_diagnostics(&body, &[], 33, ContinuityTolerances { curvature_change_rate_per_mm3: -1.0, ..tolerances() }).is_err());
        assert!(seam_diagnostics(&body, &[999], 33, tolerances()).is_err());
    }
}
