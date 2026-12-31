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
//! Two bodies that are not joined have no edge in common: [`seams_between`] finds where an open edge
//! of one runs along an open edge of the other within a search distance and measures the same five
//! there, each face from its own body's edge, so that the gap is the one between the bodies
//! ([`solidcore_ops::continuity::sheet_seams_along`]). Its seams read as [`seam_diagnostics`] reads
//! them once the bodies are stitched.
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
use crate::continuity_order::Continuity;
use crate::{KernelError, Result};

/// Bodies with more edges than this are refused rather than sampled for minutes.
pub(crate) const MAX_EDGES: usize = 4096;
/// Most faces a body may have and still be analysed.
const MAX_FACES: usize = 50_000;
/// Stations one call may take over all its edges. Of one body, edges past the budget are left out
/// and counted in [`ContinuityReport::skipped`]; between two, a call that finds seams and open
/// pieces for more is refused.
const MAX_STATIONS: usize = 200_000;
/// Most edges one pick list may name (the full list always fits the station budget).
const MAX_PICKS: usize = 512;

/// What a seam measurement is asked and answers, as values: the interface's.
pub use solidcraft_kernel_api::continuity::{
    BetweenReport, ContinuityReport, ContinuityTolerances, DEFAULT_SAMPLES, DEFAULT_SEARCH_MM, EdgePick, MAX_SAMPLES, MIN_SAMPLES, OpenPiece,
    SeamBetween, SeamReport, SeamStation, SeamVerdict, SeamWorst, UnmeasuredBetween,
};

/// One value per order a seam is tested for, G0 … G4: the gap, the normal angle, and the jumps of
/// the curvature, of its change, and of that change's rate.
type Metrics = [f64; 5];

/// A station `edge_fraction` along the edge with the five metrics `m` there.
fn seam_station(edge_fraction: f64, m: Metrics) -> SeamStation {
    let [gap_mm, normal_angle_deg, curvature_jump_per_mm, curvature_change_jump_per_mm2, curvature_change_rate_jump_per_mm3] = m;
    SeamStation { edge_fraction, gap_mm, normal_angle_deg, curvature_jump_per_mm, curvature_change_jump_per_mm2, curvature_change_rate_jump_per_mm3 }
}

/// The highest order whose metric, and every lower one, is within its tolerance
/// ([`solidcore_ops::continuity::highest_met`]).
fn highest_met(worst: Metrics, tolerances: Metrics) -> Option<Continuity> {
    solidcore_ops::continuity::highest_met(worst, tolerances).and_then(Continuity::from_order)
}

/// The edge indices `picks` mean, in display-mesh order and without repeats. A point pick uses
/// the edge nearest it by its own curve, poles and a periodic face's own seam left out. An empty list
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
    // Read for the first point pick alone: an index needs no curve, and a held body may have none to
    // give. At a cylinder's rim the wall's own seam ends on the edge picked: a face that meets itself
    // and a pole are left out.
    let near = std::cell::OnceCell::new();
    let read_near = || {
        let visible = (0..edges).filter(|&i| crate::curvature_comb::visible_edge(body, i).is_some());
        let curves: Vec<(usize, b::Edge)> = visible.filter_map(|i| Some((i, body.edge_alone(i)?))).collect();
        (curves, body.size() * 0.05 + 1e-6)
    };
    let mut out: Vec<usize> = Vec::new();
    for pick in picks {
        let index = match *pick {
            EdgePick::Index(index) => index,
            EdgePick::Point(p) => {
                let (curves, reach) = near.get_or_init(read_near);
                nearest_among(curves.iter().map(|(i, e)| (*i, e)), p, *reach)?
            }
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
    check_settings(samples, tolerances)?;
    crate::guard("continuity", || measure(body, edges, samples, tolerances))
}

/// The stations and tolerances of a measurement, refused out of range.
fn check_settings(samples: usize, tolerances: ContinuityTolerances) -> Result<()> {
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
    Ok(())
}

/// The open edges `picks` mean ([`pick_edges`], of the edges one face uses once: a surface body's
/// boundary), in display-mesh order and without repeats: a point pick takes the open edge nearest
/// it, an index must be an open edge's. An empty list means every open edge of the body.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, more picks than one call takes and a pick that is no
/// open edge; [`KernelError::TooLarge`] past the caps.
pub fn pick_open_edges(body: &Body, picks: &[EdgePick]) -> Result<Vec<usize>> {
    body.require_brep("continuity")?;
    if picks.len() > MAX_PICKS {
        return Err(KernelError::Invalid(format!("pick at most {MAX_PICKS} edges")));
    }
    crate::guard("continuity picks", || {
        let Topology { record, .. } = topology(body)?;
        let open: Vec<usize> = record.edges.iter().enumerate().filter(|(_, e)| e.uses.len() == 1).map(|(i, _)| i).collect();
        if picks.is_empty() {
            return Ok(open);
        }
        let reach = body.size() * 0.05 + 1e-6;
        let mut out: Vec<usize> = Vec::new();
        for pick in picks {
            let index = match *pick {
                EdgePick::Index(index) => index,
                EdgePick::Point(p) => nearest_among(open.iter().filter_map(|&i| Some((i, record.edges.get(i)?))), p, reach)?,
            };
            if !open.contains(&index) {
                return Err(KernelError::Invalid(format!("edge {index} of this body is not an open edge")));
            }
            if !out.contains(&index) {
                out.push(index);
            }
        }
        out.sort_unstable();
        Ok(out)
    })
}

/// The seams between two separate `bodies`: every stretch over which an open edge of the first runs
/// along an open edge of the second within `search_mm`, each measured at `samples` stations as
/// [`seam_diagnostics`] measures a seam inside one body and judged against the same `tolerances`,
/// and what those seams leave open of their edges. `edges`: the open edges of each body to look at
/// (indices in display-mesh order; empty: every one of them). Both bodies are only read.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, one body given twice, a search distance that is not
/// finite and positive, stations or tolerances out of range and an edge that is not open;
/// [`KernelError::TooLarge`] past the caps; [`KernelError::Stopped`] where the work on this thread
/// is stopped; the kernel's failure.
pub fn seams_between(
    bodies: [&Body; 2],
    edges: [&[usize]; 2],
    search_mm: f64,
    samples: usize,
    tolerances: ContinuityTolerances,
) -> Result<BetweenReport> {
    const WHAT: &str = "continuity between bodies";
    let [first, second] = bodies;
    if std::ptr::eq(first, second) {
        return Err(KernelError::Invalid(format!("{WHAT} needs two bodies")));
    }
    check_settings(samples, tolerances)?;
    if !(search_mm > 0.0 && search_mm < 1e9) {
        return Err(KernelError::Invalid("the search distance must be a finite number above 0".into()));
    }
    for (body, named) in bodies.into_iter().zip(edges) {
        // Every named edge an open one of its body.
        let picks: Vec<EdgePick> = named.iter().map(|&i| EdgePick::Index(i)).collect();
        pick_open_edges(body, &picks)?;
    }
    crate::guard("continuity", || {
        let (first, second) = (first.exact_form(WHAT)?, second.exact_form(WHAT)?);
        let ((a, order_a), (b, order_b)) = (&*first, &*second);
        // An unmoved copy shares its original's form.
        if std::ptr::eq(a, b) {
            return Err(KernelError::Invalid(format!("{WHAT}: the two bodies are one shape at one place")));
        }
        // An edge may run along many of the other body's, so the seams are counted as they are
        // found, not the edges before.
        let found = crate::watch::under_stop(|| {
            solidcore_ops::continuity::sheet_seams_along(
                &[(a, order_a), (b, order_b)],
                &edges,
                search_mm,
                samples,
                MAX_STATIONS,
                solidcore_ops::continuity::ContinuityTolerances {
                    gap_mm: tolerances.gap_mm,
                    angle_rad: tolerances.angle_deg.to_radians(),
                    curvature_per_mm: tolerances.curvature_per_mm,
                    curvature_change_per_mm2: tolerances.curvature_change_per_mm2,
                    curvature_change_rate_per_mm3: tolerances.curvature_change_rate_per_mm3,
                },
            )
        })
        .map_err(|e| between_failure(WHAT, e))?;
        let mut unmeasured_seams: Vec<UnmeasuredBetween> =
            found.unmeasured.iter().map(|seam| UnmeasuredBetween { edges: seam.meet.edges, along: seam.along }).collect();
        let mut seams = Vec::with_capacity(found.seams.len());
        for seam in found.seams {
            let measured = seam.report.stations.iter().map(|s| {
                let metrics =
                    [s.gap_mm, s.normal_angle_deg, s.curvature_jump_per_mm, s.curvature_change_jump_per_mm2, s.curvature_change_rate_jump_per_mm3];
                (s.edge_fraction, Vec3::from(s.point), metrics)
            });
            match seam_report(seam.report.edge, Some(seam.length_mm), samples, measured, tolerances) {
                Some(report) => seams.push(SeamBetween { edges: seam.edges, along: seam.along, report }),
                None => unmeasured_seams.push(UnmeasuredBetween { edges: seam.edges, along: seam.along }),
            }
        }
        let open = found
            .open
            .into_iter()
            .map(|piece| OpenPiece {
                body: piece.sheet,
                edge: piece.edge,
                along: piece.along,
                length: piece.length_mm,
                points: piece.points.into_iter().map(Vec3::from).collect(),
            })
            .collect();
        let unmeasured = found.unproved.len().saturating_add(unmeasured_seams.len());
        Ok(BetweenReport { seams, open, skipped: found.alone, unmeasured_seams, unmeasured })
    })
}

/// [`seams_between`]'s errors: more stations than it allows is [`KernelError::TooLarge`], the rest
/// as [`crate::body::ops_failure`].
fn between_failure(what: &str, e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Declined { kind: solidcore_ops::continuity::TOO_MANY_STATIONS, .. } => {
            KernelError::TooLarge(format!("{what}: more than {MAX_STATIONS} stations; name the edges or take fewer samples"))
        }
        e => crate::body::ops_failure(what, e),
    }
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

/// The index of the edge nearest `p` of some of a body's edges, each with its index, within `reach`:
/// by the distance to each edge's own curve ([`crate::surfaces::nearest_edge_of`]), not to points
/// taken along it, which on a long edge lie farther from a point on it than a short edge beside it
/// does.
fn nearest_among<'e>(edges: impl Iterator<Item = (usize, &'e b::Edge)>, p: Vec3, reach: f64) -> Result<usize> {
    crate::surfaces::nearest_edge_of(edges, p, reach)
        .map(|(_, index)| index)
        .ok_or_else(|| KernelError::Invalid(format!("no edge of the body is within {reach:.3} mm of ({}, {}, {})", p.x, p.y, p.z)))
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
    let mut unmeasured_edges = Vec::new();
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
            None => unmeasured_edges.push(index),
        }
    }
    Ok(ContinuityReport { seams, skipped, unmeasured: unmeasured_edges.len(), unmeasured_edges })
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
    let measured = (0..samples).filter_map(|k| {
        let f = k as f64 / steps as f64;
        let (at, tangent) = curve.derivs(t0 + (t1 - t0) * f)?;
        Some((f, at, station(at, tangent, &mut on_a, &mut on_b)?))
    });
    seam_report(index, None, samples, measured, tolerances)
}

/// The report of edge `index` from its stations that measured, of the `asked` taken, each its fraction
/// of the edge, its point and its metrics: the worst of each metric, the order met and its verdict. `length`: the seam's; the
/// stations' polyline where not given. `None` where a metric has no finite value at any station.
fn seam_report(
    index: usize,
    length: Option<f64>,
    asked: usize,
    measured: impl Iterator<Item = (f64, Vec3, Metrics)>,
    tolerances: ContinuityTolerances,
) -> Option<SeamReport> {
    let mut worst: [Option<SeamWorst>; 5] = [None; 5];
    let mut points = Vec::new();
    let mut stations = Vec::new();
    for (f, at, metrics) in measured {
        points.push(at);
        stations.push(seam_station(f, metrics));
        for (w, value) in worst.iter_mut().zip(metrics) {
            keep(w, value, at, f);
        }
    }
    let [gap, angle, jump, change, rate] = worst;
    let [gap, angle, jump, change, rate] = [gap?, angle?, jump?, change?, rate?];
    let worst = [gap.value, angle.value, jump.value, change.value, rate.value];
    let order = highest_met(worst, tolerances.by_order());
    let length = length.unwrap_or_else(|| points.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.dist(*b))).sum());
    Some(SeamReport {
        edge: index,
        length,
        samples: points.len(),
        unmeasured_samples: asked.saturating_sub(points.len()),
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

    /// An edge along which a face has no tangent plane is named as not measured, with no order. The
    /// box's top is held as the spline over the same square whose first two rows of points lie on
    /// x = 0, so its derivative across that edge is 0 all along it. The other eleven keep their
    /// order, and every station asked for is either read or counted as not read.
    #[test]
    fn an_edge_without_derivatives_is_not_measured_and_fails_nothing() {
        let body = box_body();
        let edge_at = |x: f64, y: f64| pick_edges(&body, &[EdgePick::Point(Vec3::new(x, y, 10.0))]).unwrap()[0];
        let (still, beside) = (edge_at(0.0, 5.0), edge_at(5.0, 0.0));
        let adjacent = topology(&body).unwrap().adjacent;
        let top = *adjacent[still].iter().find(|face| adjacent[beside].contains(face)).unwrap();
        let mut record = body.record().clone();
        let row = |x: f64| vec![[x, 0.0, 10.0], [x, 10.0, 10.0]];
        record.faces[top].surface = b::Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![row(0.0), row(0.0), row(10.0)],
        };
        record.faces[top].domain = [[0.0, 1.0], [0.0, 1.0]];
        let r = report(&Body::from_record_unheld(record).unwrap());
        assert_eq!((r.unmeasured, r.unmeasured_edges.as_slice(), r.seams.len()), (1, &[still][..], 11));
        for seam in &r.seams {
            assert_eq!(seam.samples + seam.unmeasured_samples, 33, "edge {}", seam.edge);
            assert_eq!(seam.order, Some(Continuity::G0), "edge {}", seam.edge);
        }
    }

    /// What limits a seam is the measure of the lowest order it misses, where that is worst: the
    /// round's seam misses G2 by 1 / radius, the box's edges G1 by 90 degrees, and a seam that
    /// meets every order has no limit.
    #[test]
    fn a_seams_limit_is_the_measure_of_the_order_above_the_one_it_meets() {
        let rounded = crate::fillet(&box_body(), &[Vec3::new(10.0, 10.0, 5.0)], 4.0).unwrap();
        let mut seen = [0; 2];
        for seam in report(&rounded).seams {
            let limit = seam.limit().unwrap();
            let (order, value, count) = match seam.order {
                Some(Continuity::G1) => (Continuity::G2, 0.25, 0),
                _ => (Continuity::G1, 90.0, 1),
            };
            seen[count] += 1;
            assert_eq!(limit.order, order);
            assert!((limit.worst.value - value).abs() < 1e-6, "{limit:?}");
        }
        assert_eq!(seen, [2, 13]);
        let open = ContinuityTolerances {
            gap_mm: 1.0,
            angle_deg: 180.0,
            curvature_per_mm: 1.0,
            curvature_change_per_mm2: 1.0,
            curvature_change_rate_per_mm3: 1.0,
        };
        assert!(seam_diagnostics(&rounded, &[], 33, open).unwrap().seams.iter().all(|s| s.order == Some(Continuity::G4) && s.limit().is_none()));
    }

    /// The wall over y = 0 from x = `from` to `to`, 8 high.
    fn wall(from: f64, to: f64) -> Body {
        use solidcore_record::Vec2;
        let line = Seg2::Line { a: Vec2::new(from, 0.0), b: Vec2::new(to, 0.0) };
        crate::extrude_sheet(&Plane::XY, &[vec![line]], 0.0, 8.0).unwrap()
    }

    /// Two walls that meet along the line at x = 20, 8 high: one seam. Under a stop the call ends
    /// as stopped, though both bodies' forms are made already, and answers again without it.
    #[test]
    fn a_stop_ends_the_measure_between_two_bodies() {
        let (first, second) = (wall(0.0, 20.0), wall(20.0, 32.0));
        let measured = || seams_between([&first, &second], [&[], &[]], DEFAULT_SEARCH_MM, 9, tolerances());
        let seams = |r: Result<BetweenReport>| r.unwrap().seams.iter().map(|s| s.report.length).collect::<Vec<_>>();
        let lengths = seams(measured());
        assert!(matches!(lengths[..], [l] if (l - 8.0).abs() < 1e-9), "{lengths:?}");
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let stopped = stop.within(measured);
        assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
        assert_eq!(seams(measured()).len(), 1);
    }

    /// Two walls in line whose common edge has no derivatives on one of them (the wall from x = 10 is
    /// held as the spline over the same rectangle whose first two rows of points lie on x = 10): the
    /// pair of edges is named as not measured over the whole of each, and neither edge is open.
    #[test]
    fn a_seam_between_two_bodies_without_derivatives_is_named_and_not_open() {
        let mut record = wall(10.0, 20.0).record().clone();
        let row = |x: f64| vec![[x, 0.0, 0.0], [x, 0.0, 8.0]];
        record.faces[0].surface = b::Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![row(10.0), row(10.0), row(20.0)],
        };
        record.faces[0].domain = [[0.0, 1.0], [0.0, 1.0]];
        let (first, still) = (wall(0.0, 10.0), Body::from_record_unheld(record).unwrap());
        let edge = |body: &Body| pick_open_edges(body, &[EdgePick::Point(Vec3::new(10.0, 0.0, 4.0))]).unwrap()[0];
        let r = seams_between([&first, &still], [&[], &[]], DEFAULT_SEARCH_MM, 33, tolerances()).unwrap();
        assert_eq!(r.unmeasured_seams, [UnmeasuredBetween { edges: [edge(&first), edge(&still)], along: [[0.0, 1.0]; 2] }]);
        assert_eq!((r.unmeasured, r.seams.len(), r.open.len(), r.skipped), (1, 0, 0, 6));
    }

    /// An edge named by its index needs no curve: a body whose kernel gives its topology and has
    /// neither a curve nor a record to give is picked from all the same, and only a point asks for
    /// what is missing.
    #[test]
    fn an_edge_picked_by_its_index_reads_no_curve() {
        use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldTopology};
        #[derive(Debug)]
        struct TopologyAlone(b::Brep);
        impl solidcraft_kernel_api::HeldBody for TopologyAlone {
            fn backend(&self) -> BackendId {
                BackendId("topology alone")
            }
            fn export(&self) -> std::result::Result<Exported, BackendError> {
                Err(BackendError::Exchange("no record".into()))
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<std::result::Result<HeldTopology, BackendError>> {
                Some(Ok(solidcraft_kernel_api::topology::of_record(&self.0)))
            }
        }
        let held = || Body::held(std::sync::Arc::new(TopologyAlone(box_body().record().clone())));
        assert_eq!(pick_edges(&held(), &[EdgePick::Index(3), EdgePick::Index(1)]).unwrap(), [1, 3]);
        assert!(pick_edges(&held(), &[EdgePick::Point(Vec3::new(5.0, 0.0, 0.0))]).is_err());
    }

    /// Too many stations is the size's refusal with what to do about it; ops' other declined
    /// input stays a failure.
    #[test]
    fn too_many_stations_between_two_bodies_is_too_large() {
        let declined = |kind| solidcore_ops::Error::Declined { kind, words: "why".into() };
        let large = between_failure("between", declined(solidcore_ops::continuity::TOO_MANY_STATIONS));
        assert!(matches!(&large, KernelError::TooLarge(words) if words.contains("fewer samples")), "{large:?}");
        assert!(matches!(between_failure("between", declined("other")), KernelError::Failed(_)));
    }

    /// A point pick takes the edge it lies on, however far that edge's sampled points are
    /// (solidcraft#40234). The thin parallelogram (0, 0), (100, 0), (100.1, 0.1), (0.1, 0.1) in the
    /// XY plane and the pick (1.5625, 0, 0) on its lower edge: that edge at 33 even steps comes no
    /// nearer than 1.5625, half a step, and both edges at (0.1, 0.1) as near as
    /// sqrt(1.4625² + 0.1²) = 1.4659. The pick is on the lower edge of the sheet, and of the prism
    /// over it, and off the others: 0.1 from the upper one, 1.5625 / sqrt(2) = 1.1049 from the slanted.
    #[test]
    fn a_pick_on_a_long_edge_takes_it_not_the_short_one_beside_it() {
        use solidcore_record::{Loop2, Region2, Vec2};
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.1, 0.1), Vec2::new(0.1, 0.1)];
        let sides: Vec<Seg2> = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        let region = Region2 { outer: Loop2 { segs: sides.clone() }, holes: Vec::new() };
        let pick = Vec3::new(1.5625, 0.0, 0.0);
        // the edges of `body` that hold `pick`, by their ends
        let holding = |body: &Body| -> Vec<usize> {
            let record = body.record();
            let at = |v: u32| Vec3::from(record.vertices[v as usize].point);
            let on = |e: &b::Edge| {
                let [p, q] = e.vertices.map(at);
                p.y.abs() < 1e-9 && q.y.abs() < 1e-9 && p.z.abs() < 1e-9 && q.z.abs() < 1e-9
            };
            record.edges.iter().enumerate().filter(|(_, e)| on(e)).map(|(i, _)| i).collect()
        };
        let sheet = crate::patch_region(&Plane::XY, &region).unwrap();
        let lower = holding(&sheet);
        assert_eq!(lower.len(), 1, "{lower:?}");
        assert_eq!(pick_open_edges(&sheet, &[EdgePick::Point(pick)]).unwrap(), lower);
        let prism = crate::extrude(&Plane::XY, &[region], 0.0, 1.0).unwrap().remove(0);
        let lower = holding(&prism);
        assert_eq!(lower.len(), 1, "{lower:?}");
        assert_eq!(pick_edges(&prism, &[EdgePick::Point(pick)]).unwrap(), lower);

        // Less than half a step from a corner of a box, the corner was each of its edges' nearest
        // sample: every pick there took the first of the three.
        let body = box_body();
        let by_corner = [Vec3::new(0.1, 0.0, 0.0), Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.0, 0.0, 0.1)];
        let far = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, 5.0)];
        let taken = |at: Vec3| pick_edges(&body, &[EdgePick::Point(at)]).unwrap();
        assert_eq!(by_corner.map(taken), far.map(taken));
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
