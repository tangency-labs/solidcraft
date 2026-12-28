//! Continuity diagnostics across the seams between a body's faces: do the two faces that meet
//! at an edge share a curve (G0), a tangent plane (G1), a curvature (G2), the way that curvature
//! changes across the seam (G3) and the way that change changes (G4)?
//!
//! scx proves each order along the edge and measures the drops at its own stations
//! (`scx_bodyq::continuity`): the gap between the faces (G0), the angle between their outward
//! normals (G1), the jump of their normal-section curvatures across the edge (G2), and of that
//! curvature's first and second arc-length rates (G3, G4). Each seam's [`SeamReport::order`] is
//! the highest order scx proves all along it within the tolerances. A rolling-ball fillet is
//! tangent to the faces it joins but is not curvature continuous: where it meets a plane its
//! seam reads 0° and 1 / radius, which no chord tolerance would reveal.
//!
//! [`crate::smooth_edges`] decides whether a join needs a *display* line; this module measures
//! the join, and backs the engine's `inspect.continuity`.

use scx_brep::{Brep, EdgeId, EdgeShape};
use scx_num::units::Length;
use serde::Serialize;
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;
use solidcraft_values::wire::Arr;

use crate::body::Body;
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

/// Least and most stations along one edge (`inspect.continuity`'s `samples`): three are the two
/// ends and the middle.
pub const MIN_SAMPLES: usize = 3;
pub const MAX_SAMPLES: usize = 257;
/// Stations along one edge where a measurement does not say (`inspect.continuity`'s default).
pub const DEFAULT_SAMPLES: usize = 33;

/// How an edge is picked: a point on (or near) it, or its index in the display mesh's edge
/// order ([`Body::edges`]), which is what a viewport pick carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgePick {
    Point(Vec3),
    Index(usize),
}

/// What counts as continuous across a seam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityTolerances {
    /// Largest position gap that still counts as coincident (G0), mm.
    pub gap_mm: f64,
    /// Largest angle between the faces' normals that still counts as tangent (G1), degrees.
    pub angle_deg: f64,
    /// Largest curvature jump that still counts as curvature continuous (G2), 1/mm.
    pub curvature_per_mm: f64,
    /// Largest jump of the curvature's change across the seam that still counts as G3, 1/mm².
    pub curvature_change_per_mm2: f64,
    /// Largest jump of that change's rate that still counts as G4, 1/mm³.
    pub curvature_change_rate_per_mm3: f64,
}

impl Default for ContinuityTolerances {
    /// A micron of gap, a degree of normal angle, a curvature jump of 1/100 mm, and a change of
    /// curvature (and its rate) a tenth as large again per millimetre.
    fn default() -> Self {
        ContinuityTolerances {
            gap_mm: 1e-3,
            angle_deg: 1.0,
            curvature_per_mm: 1e-2,
            curvature_change_per_mm2: 1e-3,
            curvature_change_rate_per_mm3: 1e-4,
        }
    }
}

impl ContinuityTolerances {
    /// These tolerances as scx takes them: the angle in radians.
    pub(crate) fn to_scx(self) -> scx_bodyq::ContinuityTolerances {
        scx_bodyq::ContinuityTolerances {
            gap: Length::from_mm(self.gap_mm),
            angle: self.angle_deg.to_radians(),
            curvature: self.curvature_per_mm,
            curvature_rate: self.curvature_change_per_mm2,
            curvature_accel: self.curvature_change_rate_per_mm3,
        }
    }

    /// The tolerance of each metric, in [`Metrics`] order (G0 … G4).
    fn by_order(&self) -> Metrics {
        [self.gap_mm, self.angle_deg, self.curvature_per_mm, self.curvature_change_per_mm2, self.curvature_change_rate_per_mm3]
    }
}

/// One value per order a seam is tested for, G0 … G4: the gap, the normal angle, and the jumps of
/// the curvature, of its change, and of that change's rate.
type Metrics = [f64; 5];

/// The worst value of one metric along an edge, with where it was found.
#[serde_with::serde_as]
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeamWorst {
    pub value: f64,
    /// The station that gave the worst value, in the body's coordinates.
    #[serde_as(as = "Arr")]
    pub at: Vec3,
    /// How far along the edge it is: 0 at the edge's start, 1 at its end.
    pub edge_fraction: f64,
}

/// Which test a seam fails, from the best continuity to the worst: [`SeamVerdict::Smooth`] is
/// curvature continuous (G2 or better: [`SeamReport::order`] says how much better), then a
/// tangent seam whose curvature jumps (G1), then a visible crease (G0 only), and finally faces
/// that do not meet at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeamVerdict {
    Smooth,
    CurvatureJump,
    Sharp,
    Gap,
}

impl SeamVerdict {
    /// The verdict of a seam whose highest order met is `order` (`None`: not even G0).
    pub fn of(order: Option<Continuity>) -> SeamVerdict {
        match order {
            None => SeamVerdict::Gap,
            Some(Continuity::G0) => SeamVerdict::Sharp,
            Some(Continuity::G1) => SeamVerdict::CurvatureJump,
            Some(_) => SeamVerdict::Smooth,
        }
    }
}

/// One edge's diagnostics: the worst of each metric along it, and where.
#[serde_with::serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct SeamReport {
    /// Index in the display mesh's edge order ([`Body::edges`]).
    pub edge: usize,
    /// Length of the edge, mm.
    pub length: f64,
    /// Stations the values were taken at.
    pub samples: usize,
    pub gap_mm: SeamWorst,
    pub normal_angle_deg: SeamWorst,
    pub curvature_jump_per_mm: SeamWorst,
    /// The worst jump of the curvature's arc-length derivative across the seam (G3), 1/mm².
    pub curvature_change_jump_per_mm2: SeamWorst,
    /// The worst jump of its second derivative (G4), 1/mm³.
    pub curvature_change_rate_jump_per_mm3: SeamWorst,
    /// The highest order every station meets within the tolerances (`None`: the faces do not
    /// meet).
    pub order: Option<Continuity>,
    /// What the tolerances make of the seam ([`SeamVerdict::of`] its order).
    pub verdict: SeamVerdict,
    /// The stations in order: what a viewport shades.
    #[serde_as(as = "Vec<Arr>")]
    pub points: Vec<Vec3>,
    /// What each of `points` measured, in the same order.
    pub stations: Vec<SeamStation>,
}

/// One station of a seam: how far along the edge, and the five metrics there.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeamStation {
    /// 0 at the edge's start, 1 at its end.
    pub edge_fraction: f64,
    pub gap_mm: f64,
    pub normal_angle_deg: f64,
    pub curvature_jump_per_mm: f64,
    pub curvature_change_jump_per_mm2: f64,
    pub curvature_change_rate_jump_per_mm3: f64,
}

/// The seam diagnostics of one body.
#[derive(Clone, Debug, Serialize)]
pub struct ContinuityReport {
    pub seams: Vec<SeamReport>,
    /// Edges left out: not a seam between two faces (an open boundary, or a periodic face's own
    /// seam, which is one face meeting itself), or past the station budget.
    pub skipped: usize,
    /// Edges that could not be sampled at all: no station of theirs projected onto both faces.
    pub unmeasured: usize,
}

/// The edge indices `picks` mean, in display-mesh order and without repeats. A point pick takes
/// the edge nearest it (within the distance the kernel re-finds an edge from), never a pole or a
/// periodic face's own seam; an index pick
/// must be an existing index. An empty list means every two-sided seam of the body, and a pick
/// of an edge that is not a seam between two faces is refused, not guessed at.
pub fn pick_edges(body: &Body, picks: &[EdgePick]) -> Result<Vec<usize>> {
    body.require_brep("continuity")?;
    if picks.len() > MAX_PICKS {
        return Err(KernelError::Invalid(format!("pick at most {MAX_PICKS} edges")));
    }
    let Topology { edges, adjacent, .. } = topology(body)?;
    if picks.is_empty() {
        return Ok((0..edges.len()).filter(|i| two_sided(&adjacent, *i)).collect());
    }
    let reach = body.size() * 0.05 + 1e-6;
    let mut out: Vec<usize> = Vec::new();
    for pick in picks {
        let index = match *pick {
            EdgePick::Index(index) => index,
            EdgePick::Point(p) => nearest_edge(body, p, reach)?,
        };
        if !two_sided(&adjacent, index) {
            return Err(KernelError::Invalid(format!("edge {index} of this body is not a seam between two faces")));
        }
        if !out.contains(&index) {
            out.push(index);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// Measure the two-sided seams `edges` of `body` (indices in display-mesh order; empty: every
/// one of them) against the tolerances: scx's proved order and its measured drops, with
/// `samples` points along each edge's own parameter, the ends included, to shade.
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
    measure(body, edges, samples, tolerances)
}

/// The body with its edges in index order and, per edge, the faces it bounds (each once: a
/// periodic face's own seam bounds one); refused past the caps.
struct Topology<'a> {
    brep: &'a Brep,
    edges: Vec<EdgeId>,
    adjacent: Vec<Vec<usize>>,
}

fn topology(body: &Body) -> Result<Topology<'_>> {
    let held = body.scx_held()?;
    let (brep, ids) = (held.brep(), held.ids());
    if ids.faces.len() > MAX_FACES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_FACES} faces").into()));
    }
    if ids.edges.len() > MAX_EDGES {
        return Err(KernelError::TooLarge(format!("the body has more than {MAX_EDGES} edges").into()));
    }
    let adjacent = ids
        .edges
        .iter()
        .map(|&e| {
            let mut faces: Vec<usize> = brep.edge(e).map(|e| e.fins().filter_map(|f| ids.face_index(f.face)).collect()).unwrap_or_default();
            faces.sort_unstable();
            faces.dedup();
            faces
        })
        .collect();
    Ok(Topology { brep, edges: ids.edges.clone(), adjacent })
}

/// Is the edge at `index` shared by (exactly) two faces of the body?
fn two_sided(adjacent: &[Vec<usize>], index: usize) -> bool {
    adjacent.get(index).is_some_and(|faces| faces.len() == 2)
}

/// The index of the edge whose curve comes nearest `p`, within `reach`, a pole and a periodic face's
/// own seam left out ([`crate::comb_edge_near`]): at a cylinder's rim the vertex it shares with the
/// wall's own seam is as near on both.
fn nearest_edge(body: &Body, p: Vec3, reach: f64) -> Result<usize> {
    match crate::comb_edge_near(body, p)? {
        Some((d, index)) if d <= reach => Ok(index),
        _ => Err(KernelError::Invalid(format!("no edge of the body is within {reach:.3} mm of ({}, {}, {})", p.x, p.y, p.z))
            .at(crate::failure::location::Site::at([p.x, p.y, p.z]))),
    }
}

/// The work one seam may do (scx's budget units).
const SEAM_WORK: u64 = 1 << 26;

fn measure(body: &Body, edges: &[usize], samples: usize, tolerances: ContinuityTolerances) -> Result<ContinuityReport> {
    let Topology { brep, edges: ids, adjacent } = topology(body)?;
    let mut selected: Vec<usize> = Vec::new();
    let mut skipped = 0usize;
    if edges.is_empty() {
        for index in 0..ids.len() {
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
            if index >= ids.len() {
                return Err(KernelError::Invalid(format!("the body has no edge {index}")));
            }
            if !two_sided(&adjacent, index) {
                return Err(KernelError::Invalid(format!("edge {index} of this body is not a seam between two faces")));
            }
        }
    }
    let tol = tolerances.to_scx();
    let stop = crate::scx::call_stop();
    let mut seams = Vec::new();
    let mut unmeasured = 0usize;
    let mut budget = MAX_STATIONS;
    for index in selected {
        let Some(&edge) = ids.get(index) else { continue };
        // Every edge costs `samples` stations; a run out of budget stops cleanly.
        if budget < samples {
            skipped += 1;
            continue;
        }
        budget -= samples;
        let mut work = scx_num::budget::Budget::new(SEAM_WORK);
        match scx_bodyq::continuity(brep, edge, &tol, &mut work, &stop) {
            Ok(c) => match seam(brep, index, edge, &c, samples, &stop) {
                Some(report) => seams.push(report),
                None => unmeasured += 1,
            },
            Err(e) if stop.is_set() => return Err(KernelError::Failed(format!("continuity: {e}"))),
            Err(_) => unmeasured += 1,
        }
    }
    Ok(ContinuityReport { seams, skipped, unmeasured })
}

/// One edge's report from scx's continuity `c`: its proved order and its worst drops, with
/// `samples` points along the edge and the drops measured at each (`scx_bodyq::seam_stations`,
/// spread evenly over the edge's parameter, ends included).
fn seam(brep: &Brep, index: usize, edge: EdgeId, c: &scx_bodyq::Continuity, samples: usize, stop: &scx_num::budget::Stop) -> Option<SeamReport> {
    let EdgeShape::Curve { curve, interval } = brep.edge(edge)?.shape() else { return None };
    let (t0, t1) = (interval.min(), interval.max());
    let point = |t: f64| {
        let p = curve.point(t);
        Vec3::new(p.x, p.y, p.z)
    };
    let steps = samples.checked_sub(1)?;
    let points: Vec<Vec3> = (0..samples).map(|k| point(t0 + (t1 - t0) * k as f64 / steps as f64)).filter(|p| p.is_finite()).collect();
    let worst = |k: usize, scale: f64| -> Option<SeamWorst> {
        let m = c.measured.get(k)?;
        let value = m.bracket.mid() * scale;
        let edge_fraction = if t1 > t0 { ((m.at - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 0.0 };
        Some(SeamWorst { value: if value.is_finite() { value } else { f64::INFINITY }, at: point(m.at), edge_fraction })
    };
    let order = c.proved.map(|o| match o {
        scx_bodyq::Order::G0 => Continuity::G0,
        scx_bodyq::Order::G1 => Continuity::G1,
        scx_bodyq::Order::G2 => Continuity::G2,
        scx_bodyq::Order::G3 => Continuity::G3,
        scx_bodyq::Order::G4 => Continuity::G4,
    });
    let length = points.windows(2).map(|w| w.first().zip(w.get(1)).map_or(0.0, |(a, b)| a.dist(*b))).sum();
    Some(SeamReport {
        edge: index,
        length,
        samples: points.len(),
        gap_mm: worst(0, 1.0)?,
        normal_angle_deg: worst(1, 180.0 / std::f64::consts::PI)?,
        curvature_jump_per_mm: worst(2, 1.0)?,
        curvature_change_jump_per_mm2: worst(3, 1.0)?,
        curvature_change_rate_jump_per_mm3: worst(4, 1.0)?,
        order,
        verdict: SeamVerdict::of(order),
        points,
        stations: stations(brep, edge, samples, (t0, t1), stop),
    })
}

/// The drops at `samples` stations along `edge` (scx's measure, not a proof), each as the
/// worst drops read: a bracket's middle, and infinite where scx has no measure there. Empty
/// when scx measures none (out of work, or stopped).
fn stations(brep: &Brep, edge: EdgeId, samples: usize, (t0, t1): (f64, f64), stop: &scx_num::budget::Stop) -> Vec<SeamStation> {
    let mut work = scx_num::budget::Budget::new(SEAM_WORK);
    let Ok(found) = scx_bodyq::seam_stations(brep, edge, samples, &mut work, stop) else { return Vec::new() };
    let read = |drops: &[scx_num::interval::Ivl; 5], k: usize, scale: f64| {
        let v = drops.get(k).map_or(f64::NAN, |d| d.mid() * scale);
        if v.is_finite() { v } else { f64::INFINITY }
    };
    found
        .iter()
        .map(|s| SeamStation {
            edge_fraction: if t1 > t0 { ((s.at - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 0.0 },
            gap_mm: read(&s.drops, 0, 1.0),
            normal_angle_deg: read(&s.drops, 1, 180.0 / std::f64::consts::PI),
            curvature_jump_per_mm: read(&s.drops, 2, 1.0),
            curvature_change_jump_per_mm2: read(&s.drops, 3, 1.0),
            curvature_change_rate_jump_per_mm3: read(&s.drops, 4, 1.0),
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcraft_values::{Plane, Seg2};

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
        use solidcraft_values::{Loop2, Region2, Seg2, Vec2};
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
        use solidcraft_values::{Loop2, Region2, Vec2};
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
        use solidcraft_values::Vec2;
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
        use solidcraft_values::Vec2;
        let mut p = [Vec2::new(0.0, 0.0); solidcraft_values::MAX_BEZIER_CTRL];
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
    fn a_verdict_follows_the_order() {
        for (order, verdict) in [(None, SeamVerdict::Gap), (Some(Continuity::G0), SeamVerdict::Sharp), (Some(Continuity::G3), SeamVerdict::Smooth)] {
            assert_eq!(SeamVerdict::of(order), verdict);
        }
    }

    #[test]
    fn continuity_finds_the_whole_stitched_rim_at_every_tube_seam_angle() {
        use solidcraft_math::det::DetMath;
        use solidcraft_values::{Loop2, Region2, Vec2};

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
