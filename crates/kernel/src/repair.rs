//! Repair Part (#8371): a part SMLib refuses, or an open part that should be a solid, made into
//! one SMLib takes, saying what changed face by face. In order:
//!
//! 0. A part SMLib takes whose full check fails has its tolerance-scale defects healed first
//!    ([`crate::heal_tolerance_defects`]): edges shorter than their tolerance squeezed into one
//!    vertex, which moves (within the tolerances the part already states) to where its edges
//!    are re-ended exactly; sliver faces between coincident edges removed; curve pieces of no
//!    length cut out. Each edit is certified and grows no tolerance. The healed part is kept
//!    when its check fails fewer tests and no kind of test more often (not only when it
//!    passes); a heal that cannot run is skipped and the steps below go on.
//!    A closed one-shell solid whose faces all face inward (its volume proved negative) is
//!    then turned outward, its geometry unchanged (`reoriented` in the report).
//! 1. A face SMLib refuses on its own is rebuilt from its own surface, its geometry unchanged: a
//!    cylinder, cone, sphere or torus face on a NURBS form SMLib rejects goes as the analytic
//!    surface it is, which SMLib parameterises on its own form (the form's control net is the
//!    import's construction; the surface it stands for is the label's, exactly).
//! 2. Free edges that pair up within `gap` (a sliver between two faces that should meet) are sewn
//!    by SMLib's stitch, which gives each edge it glues its own tolerance from that pair's gap
//!    (`SmBrep::GlueEdgesGeneral`: at least twice the gap); the body's tolerance, and every other
//!    edge's, stays as it was.
//! 3. A loop of free edges no pair explains is a missing face: Patch on that loop is offered (and
//!    made, and sewn in, when asked), planar only where the faces around it are that plane; where
//!    they are curved the patch meets them tangent (G1). Extending the neighbours is not done.
//!
//! Past step 0, nothing is moved: a face rebuilt keeps its surface, a sewn edge keeps its curve (SMLib keeps
//! one of the pair), a patch is a new face. What was done comes back in [`RepairReport`].
//!
//! When none of that applies, SMLib's full check (the one operations run on their results)
//! decides the answer: "nothing to repair" only when it passes, else the tests it fails.

use solidcore_record::Vec3;
use solidcore_record::brep::{self as b, Brep};
use solidcraft_geom::brep::eval::CurveEval;
use solidcraft_geom::prelude::*;

use crate::body::{Body, SurfaceKind};
use crate::{Continuity, KernelError, Result};

/// Most free edges paired against each other (each against every other near it).
const MAX_FREE_EDGES: usize = 20_000;
/// Most faces sent into SMLib one by one to find the ones it refuses.
const MAX_FACE_PROBES: usize = 20_000;
/// Points along an edge where its distance to its partner is measured.
const GAP_SAMPLES: usize = 16;
/// SMLib's check tests that bound an item's tolerance by the body's (`SmBrep::AssertValid` #5,
/// #6: face; #59: edge, under 1000 times the body's; #82: vertex). An edge sewn across a gap
/// carries that gap; the body's tolerance is not raised to cover it, so these may fail on sewn
/// items, as they already fail on an import's edges that lie off their faces by more.
const TOLERANCE_BOUND_TESTS: [u32; 4] = [5, 6, 59, 82];

/// What a repair may do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepairOptions {
    /// The widest gap between two free edges that is sewn, mm (> 0).
    pub gap: f64,
    /// Patch the loops of free edges no pair explains (missing faces), and sew the patches in.
    pub patch_holes: bool,
    /// Heal the part's tolerance-scale defects first, when SMLib takes it and its check fails
    /// ([`crate::heal_tolerance_defects`]); the app passes its preference
    /// ([`crate::heals_tolerance_defects`]). Off: the repair starts from the part as it is, as
    /// before the heal.
    pub heal_first: bool,
}

/// A face rebuilt so SMLib takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct RebuiltFace {
    /// Its index in the body before the repair.
    pub face: usize,
    pub surface: SurfaceKind,
    /// Why SMLib refused it before.
    pub why: String,
}

/// A face SMLib refuses that the repair could not rebuild.
#[derive(Clone, Debug, PartialEq)]
pub struct RefusedFace {
    pub face: usize,
    pub surface: SurfaceKind,
    pub why: String,
}

/// Two free edges sewn into one.
#[derive(Clone, Debug, PartialEq)]
pub struct SewnGap {
    /// The faces on either side, by index before the repair.
    pub faces: [usize; 2],
    /// The widest distance between the two edges, mm.
    pub gap: f64,
    /// A point halfway along the first edge.
    pub at: Vec3,
}

/// A loop of free edges no pair explains: a face is missing there.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// The faces around it, by index before the repair.
    pub faces: Vec<usize>,
    /// A point halfway along each of its edges: Patch's `edges`.
    pub edges: Vec<Vec3>,
    /// How a patch meets the faces around it: G0 (the plane they lie in) or G1 (curved neighbours).
    pub continuity: Continuity,
    /// The patch was made and sewn in.
    pub patched: bool,
    /// Why it was not, when it was asked for.
    pub why: Option<String>,
}

/// Why a repair that found no gap, hole or face SMLib refuses does nothing
/// ([`KernelError::Repair`]): SMLib's full check of the part decides which.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum RepairRefusal {
    /// The check passes: the part needs no repair.
    #[error("nothing to repair: SMLib takes the part, its check passes and it has no gaps or holes")]
    NothingToRepair,
    /// The check fails the part, at the tests it names, for nothing the repair fixes.
    #[error("SMLib's check fails the part, and none of it is what the repair fixes (faces SMLib refuses, gaps, holes): {0}")]
    CheckFails(crate::validation::CheckFailure),
    /// The check fails the part and the bad-gap repair could not cover the bad gaps.
    #[error(
        "SMLib's check fails the part ({check}), and the bad-gap repair could not cover it: {}",
        .refused.join("; ")
    )]
    GapRepairRefused { check: crate::validation::CheckFailure, refused: Vec<String> },
}

/// What a repair did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairReport {
    pub rebuilt: Vec<RebuiltFace>,
    pub refused: Vec<RefusedFace>,
    pub sewn: Vec<SewnGap>,
    pub holes: Vec<Hole>,
    /// Faces before and after.
    pub faces: [usize; 2],
    /// The largest edge tolerance before and after, mm.
    pub largest_edge_tolerance: [f64; 2],
    /// The result is a closed solid.
    pub closed: bool,
    /// Whether SMLib takes the result as it is.
    pub modelling: bool,
    /// The tolerance-scale defects SMLib's check fails that were healed first
    /// ([`crate::heal_tolerance_defects`]); face indices after it are the healed part's.
    pub healed: Option<crate::ToleranceHeal>,
    /// Bad edge/surface, vertex/edge, and vertex/face gaps (`SmBrep::Test #0–#4`) certified and
    /// repaired within `gap`.
    pub gap_repaired: Option<crate::GapRepair>,
    /// Near-singular surface boundary poles tightened or narrow unbounded analytic face domains
    /// widened (`SmSurface::Test #5`) within `gap`.
    pub poles_repaired: Option<crate::PoleRepair>,
    /// The heal of those defects failed inside the kernel (a panic it caught), and this is
    /// why: the repair went on without it, from the part as it was.
    pub heal_failed: Option<String>,
    /// The part was a closed solid inside out (its volume proved negative): its faces were
    /// turned over, so that it faces outward (#21738).
    pub reoriented: bool,
}

impl RepairReport {
    /// Whether the repair changed anything.
    pub fn changed(&self) -> bool {
        self.reoriented
            || self.healed.is_some()
            || self.gap_repaired.is_some()
            || self.poles_repaired.is_some()
            || !self.rebuilt.is_empty()
            || !self.sewn.is_empty()
            || self.holes.iter().any(|h| h.patched)
    }
}

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// `body` repaired as the module says, with what was done. Refused (with why) when nothing
/// applies: SMLib takes it and it has no free edges, or its only free edges bound holes and
/// `patch_holes` is off (the report's holes are then in the message).
pub fn repair(body: &Body, opts: &RepairOptions) -> Result<(Body, RepairReport)> {
    let _span = solidcraft_profile::span("kernel", "repair");
    body.require_brep("repair")?;
    if !(opts.gap.is_finite() && opts.gap > 0.0 && opts.gap <= 1.0) {
        return Err(invalid("the gap to sew must be more than 0 and at most 1 mm"));
    }
    let mut report = RepairReport {
        faces: [body.record().faces.len(), 0],
        largest_edge_tolerance: [largest_tolerance(body.record()), 0.0],
        ..RepairReport::default()
    };

    // 0. A part SMLib takes whose check fails: its tolerance-scale defects healed first (on a
    // copy, kept only when SMLib takes the healed body and its check fails fewer tests and no
    // kind more often: [`crate::heal_tolerance_defects`] checks the body it gives back).
    // The heal runs the check itself and gives the part back when it passes. Not asked to
    // (`heal_first` off), the repair is the one before the heal.
    let healed = if opts.heal_first && body.smlib().is_ok() {
        match crate::tolerance_heal::heal_tolerance_defects(body) {
            Ok(healed) => healed,
            // a stopped heal stops the repair: the steps below would stop too
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            // a panic in the heal is reported, and the repair goes on from the part as it was
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the tolerance heal failed: kernel internal error: {e}");
                report.heal_failed = Some(format!("kernel internal error: {e}"));
                None
            }
            // a heal that cannot run leaves the repair to the steps below
            Err(e) => {
                log::debug!(target: "repair", "the tolerance heal could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match healed {
        Some((healed, heal)) => {
            report.healed = Some(heal);
            std::borrow::Cow::Owned(healed)
        }
        None => std::borrow::Cow::Borrowed(body),
    };
    let body_step0: &Body = &body;

    // 0b. A part SMLib takes whose check still fails: certify and repair `SmBrep::Test #0–#4 Bad Gap`
    // defects within `opts.gap`, keeping the result only when SMLib takes it and its check strictly
    // improves with zero regressed test classes.
    let mut gap_refused = Vec::new();
    let gap_repaired = if body_step0.smlib().is_ok() && report.healed.as_ref().is_none_or(|h| h.check.is_some()) {
        let own = report.healed.as_ref().and_then(|h| h.check.as_ref());
        match crate::tolerance_heal::repair_bad_gaps(body_step0, opts.gap, own) {
            Ok(crate::tolerance_heal::GapRepairOutcome::Healed(repaired, gap_report)) => Some((*repaired, gap_report)),
            Ok(crate::tolerance_heal::GapRepairOutcome::Unchanged { refused }) => {
                gap_refused = refused;
                None
            }
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the bad-gap repair failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the bad-gap repair could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match gap_repaired {
        Some((repaired, gap_report)) => {
            report.gap_repaired = Some(gap_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0),
    };
    let body_step0b: &Body = &body;

    // 0c. A part SMLib takes whose check still fails: tighten near-singular spline boundary
    // poles and widen narrow unbounded analytic face domains (`SmSurface::Test #5`) within `opts.gap`.
    let still_failing = match report.gap_repaired.as_ref() {
        Some(gap) => gap.check.is_some(),
        None => report.healed.as_ref().is_none_or(|h| h.check.is_some()),
    };
    let poles_repaired = if body_step0b.smlib().is_ok() && still_failing {
        let own = report.gap_repaired.as_ref().and_then(|g| g.check.as_ref()).or_else(|| report.healed.as_ref().and_then(|h| h.check.as_ref()));
        match crate::tolerance_heal::repair_surface_poles(body_step0b, opts.gap, own) {
            Ok(crate::tolerance_heal::PoleRepairOutcome::Healed(repaired, pole_report)) => Some((*repaired, pole_report)),
            Ok(crate::tolerance_heal::PoleRepairOutcome::Unchanged) => None,
            Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
            Err(KernelError::Internal(e)) => {
                log::warn!(target: "repair", "the surface pole repair failed: kernel internal error: {e}");
                if report.heal_failed.is_none() {
                    report.heal_failed = Some(format!("kernel internal error: {e}"));
                }
                None
            }
            Err(e) => {
                log::debug!(target: "repair", "the surface pole repair could not run: {e}");
                None
            }
        }
    } else {
        None
    };
    let body = match poles_repaired {
        Some((repaired, pole_report)) => {
            report.poles_repaired = Some(pole_report);
            std::borrow::Cow::Owned(repaired)
        }
        None => std::borrow::Cow::Borrowed(body_step0b),
    };
    let body: &Body = &body;

    // 0a. A closed solid proved inside out (a negative volume, #21738), healed as step 0 says,
    // is turned outward: SMLib takes it and its AssertValid passes, so nothing below would find it.
    let turned = turned_outward(body);
    report.reoriented = turned.is_some();
    let body: &Body = turned.as_ref().unwrap_or(body);
    let before = body.record();

    // 1. Faces SMLib refuses on their own, rebuilt from their surfaces.
    let mut record = before.clone();
    if body.smlib().is_err() {
        rebuild_refused(&mut record, &mut report)?;
    }
    let mut current = if report.rebuilt.is_empty() { body.clone() } else { Body::from_record(record)?.with_color(body.color()) };
    if !report.refused.is_empty() && current.smlib().is_err() {
        // SMLib still refuses the part: nothing can be sewn or patched (both are SMLib's). The
        // faces rebuilt are kept, and the report names the ones left.
        let list: Vec<String> = report.refused.iter().map(|r| format!("face {} ({:?}): {}", r.face + 1, r.surface, r.why)).collect();
        if report.rebuilt.is_empty() {
            return Err(KernelError::Failed(format!("SMLib refuses faces the repair cannot rebuild: {}", list.join("; "))));
        }
        let r = current.record();
        report.holes = loops_of(r, &free_edges(r)?).iter().map(|l| hole(r, l)).collect();
        report.faces[1] = r.faces.len();
        report.largest_edge_tolerance[1] = largest_tolerance(r);
        report.closed = false;
        report.modelling = false;
        return Ok((current, report));
    }

    // 2. and 3. The free edges: pairs within the gap, and loops of the rest.
    let free = free_edges(current.record())?;
    let pairs = pair_up(current.record(), &free, opts.gap);
    let paired: std::collections::HashSet<u32> = pairs.iter().flat_map(|p| [p.edges[0], p.edges[1]]).collect();
    let rest: Vec<u32> = free.iter().copied().filter(|e| !paired.contains(e)).collect();
    let loops = loops_of(current.record(), &rest);
    for l in &loops {
        report.holes.push(hole(current.record(), l));
    }
    for p in &pairs {
        report.sewn.push(SewnGap { faces: p.faces, gap: p.gap, at: p.at });
    }
    if !pairs.is_empty() {
        let widest = pairs.iter().map(|p| p.gap).fold(0.0, f64::max);
        // SMLib glues the lamina pairs within the stitch tolerance: just past the widest pair, so
        // each of them glues and nothing farther apart does.
        let tol = (widest * 1.05).max(current.tolerance() * 2.0);
        current = crate::surfaces::stitch_no_worse(&[&current], tol, &TOLERANCE_BOUND_TESTS)?;
    }
    if opts.patch_holes && !report.holes.is_empty() {
        current = patch_holes(current, &mut report.holes)?;
    }
    if !report.changed() {
        let holes = hole_descriptions(&report.holes, opts.patch_holes);
        if holes.is_empty() {
            // SMLib takes the part, and it is whole: its check says whether the operations on it
            // will take their results, so "nothing to repair" is said only when it passes.
            // A heal that failed inside the kernel might have fixed what the check fails: the
            // repair says that, not that it has nothing for the part.
            return Err(match (crate::validation::failing_check(&current)?, report.heal_failed.take()) {
                (None, _) => RepairRefusal::NothingToRepair.into(),
                (Some(_), Some(e)) => KernelError::Internal(format!("the tolerance heal failed: {e}")),
                (Some(check), None) if !gap_refused.is_empty() => RepairRefusal::GapRepairRefused { check, refused: gap_refused }.into(),
                (Some(check), None) => RepairRefusal::CheckFails(check).into(),
            });
        }
        if opts.patch_holes {
            return Err(invalid(format!("nothing sewn: the free edges bound holes, and patching them failed ({})", holes.join("; "))));
        }
        return Err(invalid(format!("nothing sewn: the free edges bound holes ({}); patch them to close the part", holes.join("; "))));
    }
    let after = current.record();
    report.faces[1] = after.faces.len();
    report.largest_edge_tolerance[1] = largest_tolerance(after);
    report.closed = !after.faces.is_empty() && after.edges.iter().all(|e| e.uses.len() >= 2);
    report.modelling = current.smlib().is_ok();
    Ok((current, report))
}

/// `body` with its one shell's faces turned over, when it is a closed solid inside out; `None` for
/// anything else (an open part, a mesh, several shells, a solid facing out, one failing another
/// test) and for any failure to turn it: that never stops the repair. A record whose closed shell
/// faces inward converts with the material on the outer side of every face, so `check_solid` stops
/// at `SolidTest::Invalid` (`SmBrep::AssertValid` #8: the region a ray from outside finds is the
/// bounded one) before its volume's sign. The turned body is the same geometry with every side
/// reversed, its volume the body's negated: it is kept only when it passes `check_solid` (valid,
/// its volume proved positive), which proves the body's volume negative. Known limit: a solid with
/// voids (several shells) is left as it is.
fn turned_outward(body: &Body) -> Option<Body> {
    let r = body.record();
    if body.is_mesh() || body.is_surface() || r.shells.len() != 1 || r.faces.is_empty() || !r.edges.iter().all(|e| e.uses.len() >= 2) {
        return None;
    }
    let failed = body.ops_body()?.0.check_solid().err()?.not_solid_test()?;
    if !matches!(failed, solidcore_ops::SolidTest::Invalid | solidcore_ops::SolidTest::VolumeNegative) {
        return None;
    }
    let mut record = r.clone();
    for shell in &mut record.shells {
        if let b::Shell::Faces { faces, .. } = shell {
            for side in faces {
                side.forward = !side.forward;
            }
        }
    }
    // The edges' uses follow the faces' sides: canonical order walks them again.
    let record = record.canonical().ok()?.brep;
    let turned = Body::from_record(record).ok()?.with_color(body.color());
    turned.ops_body()?.0.check_solid().ok()?;
    Some(turned)
}

fn largest_tolerance(r: &Brep) -> f64 {
    r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max)
}

// ---- 1. Faces SMLib refuses -------------------------------------------------------------

/// Whether SMLib takes face `f` of `r` on its own; `Err` with SMLib's reason when it does not.
fn alone(r: &Brep, f: usize) -> Result<std::result::Result<(), String>> {
    let one = crate::surfaces::Parts::of(r, &[(f, false)])?.canonical()?;
    Ok(solidcraft_smlib::Brep::from_record(&one.brep, true).map(|_| ()).map_err(|e| e.to_string()))
}

/// Every face of `record` SMLib refuses on its own, rebuilt where its surface allows (into
/// `report.rebuilt`), else listed (`report.refused`).
fn rebuild_refused(record: &mut Brep, report: &mut RepairReport) -> Result<()> {
    if record.faces.len() > MAX_FACE_PROBES {
        return Err(KernelError::TooLarge(format!("a part of {} faces (the repair looks at most {MAX_FACE_PROBES})", record.faces.len())));
    }
    for f in 0..record.faces.len() {
        let Err(why) = alone(record, f)? else { continue };
        let Some(face) = record.faces.get(f) else { continue };
        let surface = SurfaceKind::of(&face.surface);
        match rebuilt_face(record, f) {
            Ok(Some(face)) => {
                let mut trial = record.clone();
                if let Some(slot) = trial.faces.get_mut(f) {
                    *slot = face;
                }
                match alone(&trial, f)? {
                    Ok(()) => {
                        *record = trial;
                        report.rebuilt.push(RebuiltFace { face: f, surface, why });
                    }
                    Err(still) => {
                        report.refused.push(RefusedFace { face: f, surface, why: format!("{why}; rebuilt on its own surface, still: {still}") })
                    }
                }
            }
            Ok(None) => report.refused.push(RefusedFace { face: f, surface, why }),
            Err(e) => report.refused.push(RefusedFace { face: f, surface, why: format!("{why}; not rebuilt: {e}") }),
        }
    }
    Ok(())
}

/// Face `f` of `r` rebuilt on its own surface: a cylinder, cone, sphere or torus face on a
/// NURBS form of the surface laid on arcs from where the face starts
/// ([`solidcraft_geom::brep::form::surface_on_own_arcs`]) instead of its frame's quarter grid, the same surface
/// exactly, with SMLib's own trims of the face's edges on it (`SmlibTrims`, with #18166's proved
/// raise: a repair keeps it, unlike a file's translation, which samples it). The face's edges and
/// loops stay as they were. `None` for a face on another surface.
fn rebuilt_face(r: &Brep, f: usize) -> Result<Option<b::Face>> {
    use solidcore_ops::pcurve::{TrimEdge, TrimFace, TrimUse, Trims};
    let face = r.faces.get(f).ok_or_else(|| invalid(format!("no face {f}")))?;
    if !matches!(face.surface, b::Surface::Cylinder { .. } | b::Surface::Cone { .. } | b::Surface::Sphere { .. } | b::Surface::Torus { .. }) {
        return Ok(None);
    }
    // The face's edges and vertices, numbered here as the trim face takes them.
    let mut local: Vec<u32> = Vec::new();
    let mut vertices: Vec<u32> = Vec::new();
    let mut loops = Vec::with_capacity(face.loops.len());
    let mut boundary = Vec::with_capacity(face.loops.len());
    for l in &face.loops {
        let b::Loop::Edges { edges } = l else { return Ok(None) };
        let mut uses = Vec::with_capacity(edges.len());
        let mut lb = Vec::with_capacity(edges.len());
        for u in edges {
            let e = r.edges.get(u.edge as usize).ok_or_else(|| invalid(format!("no edge {}", u.edge)))?;
            let k = match local.iter().position(|&x| x == u.edge) {
                Some(k) => k,
                None => {
                    local.push(u.edge);
                    local.len() - 1
                }
            };
            uses.push(TrimUse { edge: u32::try_from(k).map_err(|_| invalid("too many edges"))?, forward: u.forward, pcurve: None });
            lb.push((&e.curve, e.interval, u.forward));
        }
        loops.push(uses);
        boundary.push(lb);
    }
    let mut edges = Vec::with_capacity(local.len());
    for &e in &local {
        let edge = r.edges.get(e as usize).ok_or_else(|| invalid(format!("no edge {e}")))?;
        let mut ends = [0u32; 2];
        for (end, v) in ends.iter_mut().zip(edge.vertices) {
            let k = match vertices.iter().position(|&x| x == v) {
                Some(k) => k,
                None => {
                    vertices.push(v);
                    vertices.len() - 1
                }
            };
            *end = u32::try_from(k).map_err(|_| invalid("too many vertices"))?;
        }
        edges.push(TrimEdge { curve: &edge.curve, nurbs: edge.nurbs.as_ref(), interval: edge.interval, vertices: ends, tolerance: edge.tolerance });
    }
    let points = vertices
        .iter()
        .map(|&v| r.vertices.get(v as usize).map(|v| v.point).ok_or_else(|| invalid(format!("no vertex {v}"))))
        .collect::<Result<Vec<_>>>()?;
    let extent = solidcraft_geom::brep::form::extent(&face.surface, &boundary).ok_or_else(|| invalid("its boundary does not lie on its surface"))?;
    let (form, domain) = solidcraft_geom::brep::form::surface_on_own_arcs(
        &face.surface,
        extent,
        local.iter().filter_map(|&e| r.edges.get(e as usize)).map(|e| e.tolerance).fold(r.tolerance, f64::max),
    )
    .ok_or_else(|| invalid("no NURBS form of its surface over its boundary"))?;
    // No vertex reach: the repaired face keeps its edges' tolerances, so SMLib may not move an
    // edge's end farther than they cover.
    let trim = TrimFace {
        surface: &face.surface,
        nurbs: Some(&form),
        domain,
        edges,
        vertices: points,
        vertex_tolerances: Vec::new(),
        loops,
        tolerance: r.tolerance,
    };
    let pcurves = solidcraft_smlib::pcurves::SmlibTrims.trims(&trim).map_err(KernelError::Failed)?;
    let mut out = face.clone();
    out.nurbs = Some(form);
    out.domain = domain;
    let mut it = pcurves.into_iter();
    for l in &mut out.loops {
        let b::Loop::Edges { edges } = l else { continue };
        let pcs = it.next().ok_or_else(|| invalid("pcurves of a loop"))?;
        for (u, pc) in edges.iter_mut().zip(pcs) {
            u.pcurve = pc;
        }
    }
    Ok(Some(out))
}

// ---- 2. Gaps ----------------------------------------------------------------------------

/// The edges of `r` only one face uses.
fn free_edges(r: &Brep) -> Result<Vec<u32>> {
    let free: Vec<u32> =
        (0..r.edges.len()).filter(|&e| r.edges.get(e).is_some_and(|e| e.uses.len() == 1)).filter_map(|e| u32::try_from(e).ok()).collect();
    if free.len() > MAX_FREE_EDGES {
        return Err(KernelError::TooLarge(format!("a part with {} free edges (the repair pairs at most {MAX_FREE_EDGES})", free.len())));
    }
    Ok(free)
}

/// Two free edges within the gap of each other.
struct Pair {
    edges: [u32; 2],
    faces: [usize; 2],
    gap: f64,
    at: Vec3,
}

/// An edge's points, evenly in its parameter (ends included).
fn points(r: &Brep, e: u32, n: usize) -> Vec<Vec3> {
    let Some(edge) = r.edges.get(e as usize) else { return Vec::new() };
    let Ok(c) = CurveEval::new(edge.parameters()) else { return Vec::new() };
    let [t0, t1] = edge.interval;
    (0..=n).filter_map(|k| c.point(t0 + (t1 - t0) * k as f64 / n as f64)).collect()
}

/// The widest distance from a point of edge `a` to edge `b` (each of `a`'s points to its nearest
/// point on `b`), `None` where `b` cannot be evaluated.
fn reach(r: &Brep, a: &[Vec3], b: u32) -> Option<f64> {
    let edge = r.edges.get(b as usize)?;
    let c = CurveEval::new(edge.parameters()).ok()?;
    let ends = [c.point(edge.interval[0])?, c.point(edge.interval[1])?];
    a.iter()
        .map(|p| {
            let inside = crate::surfaces::nearest_parameter(&c, edge.interval, *p).map_or(f64::INFINITY, |(_, d)| d);
            inside.min(ends[0].dist(*p)).min(ends[1].dist(*p))
        })
        .try_fold(0.0f64, |m, d| d.is_finite().then_some(m.max(d)))
}

/// The free edges that pair up within `gap`, both ways (each edge's every point near the other),
/// each edge in at most one pair: the closest pairs first. An edge of a face with itself is not
/// a gap.
fn pair_up(r: &Brep, free: &[u32], gap: f64) -> Vec<Pair> {
    let samples: Vec<Vec<Vec3>> = free.iter().map(|&e| points(r, e, GAP_SAMPLES)).collect();
    let boxes: Vec<Option<(Vec3, Vec3)>> = samples
        .iter()
        .map(|s| {
            let first = *s.first()?;
            Some(s.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
        })
        .collect();
    let face = |e: u32| r.edges.get(e as usize).and_then(|e| e.uses.first()).map(|u| u.face as usize);
    let mut candidates = Vec::new();
    for i in 0..free.len() {
        for j in i + 1..free.len() {
            let (Some(&a), Some(&b)) = (free.get(i), free.get(j)) else { continue };
            let (Some(Some((alo, ahi))), Some(Some((blo, bhi)))) = (boxes.get(i), boxes.get(j)) else { continue };
            let apart = (blo.x - ahi.x).max(alo.x - bhi.x).max(blo.y - ahi.y).max(alo.y - bhi.y).max(blo.z - ahi.z).max(alo.z - bhi.z);
            if apart > gap || face(a) == face(b) {
                continue;
            }
            let (Some(sa), Some(sb)) = (samples.get(i), samples.get(j)) else { continue };
            let Some(d) = reach(r, sa, b).zip(reach(r, sb, a)).map(|(x, y)| x.max(y)) else { continue };
            if d <= gap {
                candidates.push((d, a, b));
            }
        }
    }
    candidates.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut taken = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (d, a, b) in candidates {
        if taken.contains(&a) || taken.contains(&b) {
            continue;
        }
        let (Some(fa), Some(fb)) = (face(a), face(b)) else { continue };
        taken.insert(a);
        taken.insert(b);
        let at = points(r, a, 2).get(1).copied().unwrap_or(Vec3::ZERO);
        out.push(Pair { edges: [a, b], faces: [fa, fb], gap: d, at });
    }
    out
}

// ---- 3. Holes ---------------------------------------------------------------------------

/// The edges `rest` of `r` in chains joined at shared vertices: each a loop around a hole (or an
/// open run where the boundary does not close).
fn loops_of(r: &Brep, rest: &[u32]) -> Vec<Vec<u32>> {
    let mut by_vertex: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for &e in rest {
        if let Some(edge) = r.edges.get(e as usize) {
            for v in edge.vertices {
                by_vertex.entry(v).or_default().push(e);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &start in rest {
        if !seen.insert(start) {
            continue;
        }
        let mut chain = vec![start];
        let mut stack = vec![start];
        while let Some(e) = stack.pop() {
            let Some(edge) = r.edges.get(e as usize) else { continue };
            for v in edge.vertices {
                for &n in by_vertex.get(&v).into_iter().flatten() {
                    if seen.insert(n) {
                        chain.push(n);
                        stack.push(n);
                    }
                }
            }
        }
        out.push(chain);
    }
    out
}

/// The hole a loop of free edges bounds, and how a patch would meet the faces around it: flat
/// (the loop's plane) when the loop is planar and every face around it is a plane, else tangent
/// to them.
fn hole(r: &Brep, edges: &[u32]) -> Hole {
    let mut faces: Vec<usize> = edges.iter().filter_map(|&e| r.edges.get(e as usize)?.uses.first().map(|u| u.face as usize)).collect();
    faces.sort_unstable();
    faces.dedup();
    let at: Vec<Vec3> = edges.iter().filter_map(|&e| points(r, e, 2).get(1).copied()).collect();
    let along: Vec<Vec3> = edges.iter().flat_map(|&e| points(r, e, 8)).collect();
    let tol = edges.iter().filter_map(|&e| r.edges.get(e as usize)).map(|e| e.tolerance).fold(r.tolerance, f64::max);
    let planes = faces.iter().all(|&f| r.faces.get(f).is_some_and(|face| plane_of(&face.surface).is_some()));
    let flat = planes && plane_through(&along).is_some_and(|(o, n)| along.iter().all(|p| (*p - o).dot(n).abs() <= tol));
    Hole { faces, edges: at, continuity: if flat { Continuity::G0 } else { Continuity::G1 }, patched: false, why: None }
}

/// The plane of a closed polygon's points (Newell's normal, through their centroid); `None`
/// where they enclose no area.
fn plane_through(pts: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let n = pts.len();
    if n < 3 {
        return None;
    }
    let c = pts.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / n as f64);
    let normal = (0..n).filter_map(|i| Some((pts.get(i)?, pts.get((i + 1) % n)?))).fold(Vec3::ZERO, |s, (p, q)| s + (*p - c).cross(*q - c));
    Some((c, normal.normalized()?))
}

/// A plane surface's point and unit normal.
fn plane_of(s: &b::Surface) -> Option<(Vec3, Vec3)> {
    let (o, u, v) = match s {
        b::Surface::Plane { origin, u_axis, v_axis } => (v3(*origin), v3(*u_axis), v3(*v_axis)),
        b::Surface::PlaneThrough { origin, u_point, v_point } => (v3(*origin), v3(*u_point) - v3(*origin), v3(*v_point) - v3(*origin)),
        _ => return None,
    };
    Some((o, u.cross(v).normalized()?))
}

/// Each hole as the refusal names it; with `patch_asked`, the reason its patch failed too.
fn hole_descriptions(holes: &[Hole], patch_asked: bool) -> Vec<String> {
    holes
        .iter()
        .map(|h| {
            let around = format!(
                "a loop of {} edges around faces {}",
                h.edges.len(),
                h.faces.iter().map(|f| (f + 1).to_string()).collect::<Vec<_>>().join(", ")
            );
            match (&h.why, patch_asked) {
                (Some(why), true) => format!("{around}: the patch failed: {why}"),
                _ => around,
            }
        })
        .collect()
}

/// `body` with each hole patched (Patch on its loop, at its continuity) and the patches sewn in
/// along the hole's own edges; a hole whose patch fails keeps why.
fn patch_holes(body: Body, holes: &mut [Hole]) -> Result<Body> {
    let mut patches = Vec::new();
    let mut tol = body.tolerance();
    for h in holes.iter_mut() {
        let spec = crate::PatchSpec { continuity: h.continuity, ..crate::PatchSpec::default() };
        match crate::patch_edges_with(&body, &h.edges, &spec) {
            Ok(p) => {
                tol = tol.max(largest_tolerance(p.record()));
                patches.push(p);
                h.patched = true;
            }
            Err(e) => h.why = Some(e.to_string()),
        }
    }
    if patches.is_empty() {
        return Ok(body);
    }
    let mut all: Vec<&Body> = vec![&body];
    all.extend(patches.iter());
    // A patch's edges are the hole's own: they meet within those edges' tolerances.
    crate::surfaces::stitch_no_worse(&all, tol * 2.0, &TOLERANCE_BOUND_TESTS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, copy_faces, measure, stitch, transform};

    /// The six faces of a 10 × 20 × 30 box, each its own surface body: bottom, top, then the sides.
    fn box_faces() -> Vec<Body> {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        [[5.0, 10.0, 0.0], [5.0, 10.0, 30.0], [0.0, 10.0, 15.0], [10.0, 10.0, 15.0], [5.0, 0.0, 15.0], [5.0, 20.0, 15.0]]
            .iter()
            .map(|p| copy_faces(&b, &[v3(*p)]).unwrap())
            .collect()
    }

    /// The box without its top: an open part with a hole the four sides and their plane bound.
    fn open_box(faces: &[Body]) -> Body {
        stitch(&[&faces[0], &faces[2], &faces[3], &faces[4], &faces[5]], 0.0).unwrap()
    }

    #[test]
    fn a_gap_between_faces_is_sewn_each_sewn_edge_carrying_its_gap() {
        let faces = box_faces();
        let open = open_box(&faces);
        // The lid 0.05 mm above the walls: one part of six faces whose top edges pair up 0.05 apart.
        let lid = transform(&faces[1], Vec3::new(0.0, 0.0, 0.05), Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.0).unwrap();
        let part = stitch(&[&open, &lid], 1e-6).unwrap();
        assert_eq!(part.record().edges.iter().filter(|e| e.uses.len() == 1).count(), 8, "the gap's edges are free");
        let opts = RepairOptions { gap: 0.1, patch_holes: false, heal_first: true };
        let (fixed, report) = repair(&part, &opts).unwrap();
        assert_eq!(report.sewn.len(), 4, "{report:?}");
        assert!(report.sewn.iter().all(|g| (g.gap - 0.05).abs() < 1e-6), "{report:?}");
        assert!(report.holes.is_empty() && report.rebuilt.is_empty());
        assert!(report.closed && report.modelling, "{report:?}");
        assert_eq!(report.faces, [6, 6]);
        let volume = measure(&fixed).unwrap().volume;
        assert!((6000.0..=6010.0).contains(&volume), "{volume}");
        // Only the four sewn edges carry the gap; the body's tolerance and every other edge's
        // stay SMLib's own.
        let r = fixed.record();
        assert_eq!(r.tolerance, part.tolerance());
        let loose: Vec<f64> = r.edges.iter().map(|e| e.tolerance).filter(|t| *t > 0.01).collect();
        assert_eq!(loose.len(), 4, "{loose:?}");
        assert!(loose.iter().all(|t| *t >= 0.05 && *t <= 0.25), "{loose:?}");
        // A gap wider than asked for is not sewn: the free edges then bound holes.
        let err = repair(&part, &RepairOptions { gap: 0.01, patch_holes: false, heal_first: true }).unwrap_err().to_string();
        assert!(err.contains("nothing sewn"), "{err}");
    }

    #[test]
    fn a_refusal_after_patching_says_why_each_patch_failed_not_to_patch() {
        let hole = |why: Option<&str>| Hole {
            faces: vec![0, 1, 2],
            edges: vec![Vec3::ZERO; 3],
            continuity: Continuity::G1,
            patched: false,
            why: why.map(str::to_string),
        };
        let asked = hole_descriptions(&[hole(Some("not supported yet: three corners"))], true);
        assert_eq!(asked, ["a loop of 3 edges around faces 1, 2, 3: the patch failed: not supported yet: three corners"]);
        // Patching not asked: the loop is only offered.
        assert_eq!(hole_descriptions(&[hole(None)], false), ["a loop of 3 edges around faces 1, 2, 3"]);
    }

    #[test]
    fn a_hole_is_offered_then_patched_flat_in_the_plane_around_it() {
        let open = open_box(&box_faces());
        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let err = repair(&open, &opts).unwrap_err().to_string();
        assert!(err.contains("a loop of 4 edges"), "{err}");
        // Planar walls around a planar loop: the patch is the loop's plane.
        let (fixed, report) = repair(&open, &RepairOptions { patch_holes: true, ..opts }).unwrap();
        let [hole] = report.holes.as_slice() else { panic!("{report:?}") };
        assert_eq!((hole.faces.len(), hole.edges.len(), hole.continuity, hole.patched), (4, 4, Continuity::G0, true), "{hole:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert_eq!(report.faces, [5, 6]);
        assert!((measure(&fixed).unwrap().volume - 6000.0).abs() < 1e-6);
    }

    #[test]
    fn a_part_with_nothing_to_repair_is_refused_with_why() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let err = repair(&b, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err().to_string();
        assert!(err.contains("nothing to repair"), "{err}");
        // #17689: typed, as the refusal when the check fails is.
        assert_eq!(
            repair(&b, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err(),
            KernelError::Repair(RepairRefusal::NothingToRepair)
        );
        for gap in [0.0, -1.0, 2.0, f64::NAN, f64::INFINITY] {
            assert!(repair(&b, &RepairOptions { gap, patch_holes: false, heal_first: true }).is_err(), "{gap}");
        }
    }

    /// #17689: a closed part SMLib takes, but whose check fails, was "nothing to repair". The
    /// repair runs the same check as the operations, and says what fails that it does not fix.
    #[test]
    fn a_part_whose_check_fails_is_not_called_nothing_to_repair() {
        // A box with one corner moved off its three edges: SMLib takes it, its check refuses it.
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        record.vertices[0].point[2] += 0.5;
        let bad = Body::from_record(record).unwrap();
        assert!(bad.smlib_refusal().is_none(), "SMLib takes the part");
        assert!(bad.record().edges.iter().all(|e| e.uses.len() == 2), "it is closed");
        assert_eq!((bad.face_count(), bad.edge_count(), bad.vertex_count()), (6, 12, 8), "a box's topology");
        let check = bad.smlib().unwrap().check(solidcraft_smlib::CheckLevel::All).unwrap();
        let failure = crate::validation::CheckFailure::of(&check).expect("the check fails it");
        let err = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: true, heal_first: true }).unwrap_err();
        let refused = match &err {
            KernelError::Repair(RepairRefusal::GapRepairRefused { check, refused }) => {
                assert_eq!(check, &failure);
                assert!(!refused.is_empty());
                refused.clone()
            }
            other => panic!("expected GapRepairRefused, got {other:?}"),
        };
        let text = err.to_string();
        assert!(!text.contains("nothing to repair"), "{text}");
        assert_eq!(
            text,
            format!(
                "the operation failed: SMLib's check fails the part ({failure}), and the bad-gap repair could not cover it: {}",
                refused.join("; ")
            )
        );
    }
    /// #21738: a closed solid inside out (every face turned over, its volume negative) was
    /// "nothing to repair". The repair turns it outward and says so; a solid facing out is not
    /// touched.
    #[test]
    fn an_inside_out_solid_is_turned_outward_not_called_nothing_to_repair() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let r = good.record();
        let all_turned: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, true)).collect();
        let inside_out = crate::surfaces::taken(&good, r, &all_turned).unwrap();
        let form = inside_out.ops_body().unwrap();
        // Built from a record, an inward shell fails SmBrep::AssertValid #8 (the region a ray from
        // outside finds is the bounded one) before its volume's sign is reached.
        assert_eq!(form.0.check_solid().err().and_then(|e| e.not_solid_test()), Some(solidcore_ops::SolidTest::Invalid));
        let opts = RepairOptions { gap: 0.2, patch_holes: false, heal_first: true };
        let (fixed, report) = repair(&inside_out, &opts).unwrap();
        assert!(report.reoriented && report.changed(), "{report:?}");
        assert!(report.closed && report.modelling && report.sewn.is_empty() && report.holes.is_empty(), "{report:?}");
        assert_eq!(report.faces, [6, 6]);
        assert!((measure(&fixed).unwrap().volume - 6000.0).abs() < 1e-6);
        assert_eq!(fixed.classify_point(Vec3::new(5.0, 10.0, 15.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(fixed.classify_point(Vec3::new(50.0, 10.0, 15.0)).unwrap(), crate::PointClass::Outside);
        // Repaired, it faces out: there is nothing left to repair.
        assert_eq!(repair(&fixed, &opts).unwrap_err(), KernelError::Repair(RepairRefusal::NothingToRepair));
    }

    #[test]
    fn repairs_bad_edge_and_vertex_gaps_to_zero_check_failures() {
        // 1. Edge curve lifted 3e-4 mm off its faces (fails SmBrep::Test #4 and #0/#2).
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, end } = &mut record.edges[0].curve {
            start[2] += 3.0e-4;
            end[2] += 3.0e-4;
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        assert!(crate::validation::failing_check(&bad).unwrap().is_some(), "check fails before repair");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep = report.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep.grown_edges >= 1, "{gap_rep:?}");
        assert_eq!(gap_rep.failed[1], 0, "{gap_rep:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().is_none(), "check passes after repair");
        assert!((measure(&repaired).unwrap().volume - 1000.0).abs() < 1e-3);

        // 2. Displaced vertex (0.015 mm, fails check on main and after #19593, within gap = 0.2 mm)
        // is re-centered cleanly.
        let mut record2 = good.record().clone();
        record2.vertices[0].point[2] += 1.5e-2;
        let bad2 = Body::from_record(record2).unwrap();
        assert!(crate::validation::failing_check(&bad2).unwrap().is_some(), "check fails before vertex repair");
        let (repaired2, report2) = repair(&bad2, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep2 = report2.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep2.moved_vertices >= 1, "{gap_rep2:?}");
        assert!(crate::validation::failing_check(&repaired2).unwrap().is_none(), "check passes after vertex repair");
    }

    #[test]
    fn repair_reports_bad_gap_refusal_reason_when_gap_exceeds_limit() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, end } = &mut record.edges[0].curve {
            start[2] += 0.35;
            end[2] += 0.35;
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        let err = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap_err();
        assert!(matches!(err, KernelError::Repair(RepairRefusal::GapRepairRefused { .. })), "expected typed GapRepairRefused, got {err:?}");
        let msg = err.to_string();
        assert!(msg.contains("could not be certified within repair limit"), "expected gap refusal reason in error: {msg}");
    }

    #[test]
    fn repairs_off_vertex_curve_endpoints_near_other_topology_and_stale_trims() {
        // 1. Notched block with a 0.004 mm slot so vertex tolerance growth reaches the far wall,
        // forcing curve-endpoint snapping and UV trim rebuilds.
        let base = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let slot = box_solid(Vec3::new(5.0, 2.0, -1.0), Vec3::new(5.004, 11.0, 11.0)).unwrap();
        let u = crate::boolean(&base, &slot, crate::BoolOp::Cut).unwrap().unwrap();
        let expected_vol = measure(&u).unwrap().volume;

        let mut rec = u.record().clone();
        let v_idx = rec
            .vertices
            .iter()
            .position(|v| (v.point[0] - 5.0).abs() < 1e-9 && (v.point[1] - 10.0).abs() < 1e-9 && (v.point[2] - 10.0).abs() < 1e-9)
            .expect("slot corner vertex") as u32;
        let mut pulled = 0;
        for e in &mut rec.edges {
            if let solidcore_record::brep::Curve::Line { start, end } = &mut e.curve {
                let touches_v = e.vertices[0] == v_idx || e.vertices[1] == v_idx;
                if !touches_v {
                    continue;
                }
                let other_pt = if e.vertices[0] == v_idx { *end } else { *start };
                let is_vertical = (other_pt[0] - 5.0).abs() < 1e-9 && (other_pt[1] - 10.0).abs() < 1e-9;
                let is_slot_top = (other_pt[0] - 5.0).abs() < 1e-9 && (other_pt[2] - 10.0).abs() < 1e-9;
                if is_vertical {
                    if e.vertices[0] == v_idx {
                        start[2] -= 0.02;
                    } else {
                        end[2] -= 0.02;
                    }
                    pulled += 1;
                } else if is_slot_top {
                    if e.vertices[0] == v_idx {
                        start[1] -= 0.02;
                    } else {
                        end[1] -= 0.02;
                    }
                    pulled += 1;
                }
            }
        }
        assert_eq!(pulled, 2);

        let bad = Body::from_record(rec).unwrap();
        assert!(crate::validation::failing_check(&bad).unwrap().is_some(), "expected failures before repair");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep = report.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep.snapped_edges >= 2, "{gap_rep:?}");
        assert_eq!(gap_rep.failed[1], 0, "{gap_rep:?}");
        assert!(report.closed && report.modelling, "{report:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().is_none(), "expected 0 SMLib failures after repair");
        assert!((measure(&repaired).unwrap().volume - expected_vol).abs() < 1e-3);

        // 2. Cylinder with a stale UV trim endpoint failing SmTrimmingTools::Test #0/#1 while 3D edges meet.
        let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let cyl_vol = measure(&cyl).unwrap().volume;
        let mut stale_rec = cyl.record().clone();
        let wall_face =
            stale_rec.faces.iter_mut().find(|f| !matches!(f.surface, solidcore_record::brep::Surface::Plane { .. })).expect("cylindrical wall face");
        if let solidcore_record::brep::Loop::Edges { edges } = &mut wall_face.loops[0] {
            if let solidcore_record::brep::Curve2::Spline { points, .. } = &mut edges[0].pcurve {
                points[0][0] += 0.25;
            } else {
                panic!("expected spline pcurve");
            }
        } else {
            panic!("expected edge loop");
        }
        let stale = Body::from_record(stale_rec).unwrap();
        assert!(crate::validation::failing_check(&stale).unwrap().is_some(), "expected trimming failure before repair");
        let (repaired2, report2) = repair(&stale, &RepairOptions { gap: 0.2, patch_holes: false, heal_first: true }).unwrap();
        let gap_rep2 = report2.gap_repaired.as_ref().expect("gap_repaired report populated");
        assert!(gap_rep2.rebuilt_trims >= 1, "{gap_rep2:?}");
        assert!(report2.closed && report2.modelling, "{report2:?}");
        assert!(crate::validation::failing_check(&repaired2).unwrap().is_none(), "expected 0 SMLib failures after trim rebuild");
        assert!((measure(&repaired2).unwrap().volume - cyl_vol).abs() < 1e-2);
    }

    #[test]
    fn repair_populates_refused_for_unrepairable_endpoint_and_trim_gap() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut record = good.record().clone();
        if let solidcore_record::brep::Curve::Line { start, .. } = &mut record.edges[0].curve {
            start[0] += 0.35;
        } else {
            panic!("expected box line edge");
        }
        let bad = Body::from_record(record).unwrap();
        let err = repair(&bad, &RepairOptions { gap: 0.1, patch_holes: false, heal_first: true }).unwrap_err();
        match err {
            KernelError::Repair(RepairRefusal::GapRepairRefused { check, refused }) => {
                assert!(check.failures > 0);
                assert!(!refused.is_empty(), "expected non-empty refused reasons");
            }
            other => panic!("expected GapRepairRefused, got {other:?}"),
        }
    }

    #[test]
    fn repair_tightens_near_singular_spline_pole_without_growing_tolerances() {
        let p00 = [0.0, 0.0, 0.0];
        let p01 = [0.002, 0.002, 0.0];
        let p10 = [10.0, 0.0, 0.0];
        let p11 = [10.0, 10.0, 0.0];
        let mid_diag = [0.5 * (p01[0] + p10[0]), 0.5 * (p01[1] + p10[1]), 0.0];
        let tol = 0.02;
        let rec = b::Brep {
            version: b::VERSION,
            tolerance: tol,
            vertices: vec![
                b::Vertex { point: p00, tolerance: tol },
                b::Vertex { point: p10, tolerance: tol },
                b::Vertex { point: p11, tolerance: tol },
            ],
            edges: vec![
                b::Edge {
                    curve: b::Curve::Line { start: p00, end: p10 },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [0, 1],
                    tolerance: tol,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 0, upper: false }],
                },
                b::Edge {
                    curve: b::Curve::Line { start: p10, end: p11 },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [1, 2],
                    tolerance: tol,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 1, upper: false }],
                },
                b::Edge {
                    curve: b::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![p11, mid_diag, p00] },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [2, 0],
                    tolerance: tol,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 2, upper: false }],
                },
            ],
            faces: vec![b::Face {
                nurbs: None,
                surface: b::Surface::Spline {
                    u_knots: vec![0.0, 0.0, 1.0, 1.0],
                    v_knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![vec![p00, p01], vec![p10, p11]],
                },
                domain: [[0.0, 1.0], [0.0, 1.0]],
                loops: vec![b::Loop::Edges {
                    edges: vec![
                        b::OrientedEdge {
                            edge: 0,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [1.0, 0.0]] },
                        },
                        b::OrientedEdge {
                            edge: 1,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[1.0, 0.0], [1.0, 1.0]] },
                        },
                        b::OrientedEdge {
                            edge: 2,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[1.0, 1.0], [0.0, 0.0]] },
                        },
                    ],
                }],
            }],
            shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
            regions: vec![b::Region { shells: vec![0], void: false }],
        };
        let bad = Body::from_record(rec).unwrap();
        let before = crate::validation::failing_check(&bad).unwrap().expect("near-singular pole triggers Test #5");
        assert!(before.tests.iter().any(|t| t.name.contains("SmSurface::Test #5")), "{before:?}");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.05, patch_holes: false, heal_first: false }).unwrap();
        let poles = report.poles_repaired.as_ref().expect("poles_repaired populated");
        assert_eq!(poles.collapsed_poles, 1, "{poles:?}");
        assert!(poles.largest_deviation > 0.0 && poles.largest_deviation <= 0.05, "{poles:?}");
        assert_eq!(poles.failed[1], 0, "{poles:?}");
        assert!(crate::validation::failing_check(&repaired).unwrap().is_none(), "check passes after pole tightening");
        assert!(report.largest_edge_tolerance[1] <= report.largest_edge_tolerance[0] + 1e-15, "edge tolerances must not grow");
    }

    #[test]
    fn repair_widens_narrow_plane_domain_without_growing_tolerances() {
        let strip = b::Brep {
            version: b::VERSION,
            tolerance: 0.02,
            vertices: vec![
                b::Vertex { point: [0.0, 0.0, 0.0], tolerance: 0.02 },
                b::Vertex { point: [10.0, 0.0, 0.0], tolerance: 0.02 },
                b::Vertex { point: [10.5, 0.002, 0.0], tolerance: 0.02 },
                b::Vertex { point: [0.5, 0.002, 0.0], tolerance: 0.02 },
            ],
            edges: vec![
                b::Edge {
                    curve: b::Curve::Line { start: [0.0, 0.0, 0.0], end: [10.0, 0.0, 0.0] },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [0, 1],
                    tolerance: 0.02,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 0, upper: false }],
                },
                b::Edge {
                    curve: b::Curve::Line { start: [10.0, 0.0, 0.0], end: [10.5, 0.002, 0.0] },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [1, 2],
                    tolerance: 0.02,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 1, upper: false }],
                },
                b::Edge {
                    curve: b::Curve::Line { start: [10.5, 0.002, 0.0], end: [0.5, 0.002, 0.0] },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [2, 3],
                    tolerance: 0.02,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 2, upper: false }],
                },
                b::Edge {
                    curve: b::Curve::Line { start: [0.5, 0.002, 0.0], end: [0.0, 0.0, 0.0] },
                    nurbs: None,
                    interval: [0.0, 1.0],
                    vertices: [3, 0],
                    tolerance: 0.02,
                    uses: vec![b::EdgeUseRef { face: 0, r#loop: 0, position: 3, upper: false }],
                },
            ],
            faces: vec![b::Face {
                nurbs: None,
                surface: b::Surface::Plane { origin: [0.0, 0.0, 0.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] },
                domain: [[0.0, 10.5], [0.0, 0.002]],
                loops: vec![b::Loop::Edges {
                    edges: vec![
                        b::OrientedEdge {
                            edge: 0,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0, 0.0], [10.0, 0.0]] },
                        },
                        b::OrientedEdge {
                            edge: 1,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[10.0, 0.0], [10.5, 0.002]] },
                        },
                        b::OrientedEdge {
                            edge: 2,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[10.5, 0.002], [0.5, 0.002]] },
                        },
                        b::OrientedEdge {
                            edge: 3,
                            forward: true,
                            pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.5, 0.002], [0.0, 0.0]] },
                        },
                    ],
                }],
            }],
            shells: vec![b::Shell::Faces { faces: vec![b::OrientedFace { face: 0, forward: true }], wires: Vec::new() }],
            regions: vec![b::Region { shells: vec![0], void: false }],
        };
        let bad = Body::from_record(strip).unwrap();
        let before = crate::validation::failing_check(&bad).unwrap().expect("narrow plane triggers Test #5");
        assert!(before.tests.iter().any(|t| t.name.contains("SmSurface::Test #5")), "{before:?}");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.1, patch_holes: false, heal_first: false }).unwrap();
        let poles = report.poles_repaired.as_ref().expect("poles_repaired populated");
        assert_eq!(poles.widened_domains, 1, "{poles:?}");
        let after = crate::validation::failing_check(&repaired).unwrap();
        assert!(after.as_ref().is_none_or(|c| !c.tests.iter().any(|t| t.name.contains("SmSurface::Test #5"))), "Test #5 cleared: {after:?}");
        assert!(report.largest_edge_tolerance[1] <= report.largest_edge_tolerance[0] + 1e-15, "edge tolerances must not grow");
    }

    #[test]
    fn repair_collapses_uniformly_thin_two_edge_sliver_failing_pole_test() {
        let good = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut rec = good.record().clone();
        rec.tolerance = 0.01;
        for v in &mut rec.vertices {
            v.tolerance = 0.005;
        }
        for e in &mut rec.edges {
            e.tolerance = 0.005;
        }
        // Locate edge between (10,0,0) and (10,0,10) shared by front (y=0) and right (x=10) faces.
        let p_bot = [10.0, 0.0, 0.0];
        let p_top = [10.0, 0.0, 10.0];
        let near = |a: [f64; 3], b: [f64; 3]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs() < 1e-9;
        let e_front = rec
            .edges
            .iter()
            .position(|e| {
                let a = rec.vertices[e.vertices[0] as usize].point;
                let b = rec.vertices[e.vertices[1] as usize].point;
                (near(a, p_bot) && near(b, p_top)) || (near(a, p_top) && near(b, p_bot))
            })
            .expect("vertical edge");
        let face_a = rec.edges[e_front].uses[0].face as usize;
        let face_b = rec.edges[e_front].uses[1].face as usize;
        let front_face = if matches!(rec.faces[face_a].surface, b::Surface::Plane { origin, .. } if origin[1].abs() < 1e-9)
            && matches!(&rec.faces[face_a].loops[0], b::Loop::Edges { edges } if edges.len() == 4)
        {
            // Confirm `face_a` is y = 0 (normal along ±Y).
            match rec.faces[face_a].surface {
                b::Surface::Plane { u_axis, v_axis, .. } => {
                    let ny = u_axis[2] * v_axis[0] - u_axis[0] * v_axis[2];
                    if ny.abs() > 0.9 { face_a } else { face_b }
                }
                _ => face_b,
            }
        } else {
            face_b
        };
        let right_face = if front_face == face_a { face_b } else { face_a };

        let [v0, v1] = rec.edges[e_front].vertices;
        let reversed_dir = !near(rec.vertices[v0 as usize].point, p_bot);
        let (v_bot, v_top) = if reversed_dir { (v1, v0) } else { (v0, v1) };
        let w = 0.9995_f64;
        let (q0, q2) = if reversed_dir { (p_top, p_bot) } else { (p_bot, p_top) };
        rec.edges[e_front].curve = b::Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[q0[0], q0[1], q0[2], 1.0], [9.9995 * w, 0.0, 5.0 * w, w], [q2[0], q2[1], q2[2], 1.0]],
        };
        rec.edges[e_front].interval = [0.0, 1.0];
        if let b::Surface::Plane { origin, u_axis, v_axis } = rec.faces[front_face].surface {
            let uv = |p: [f64; 3]| {
                let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
                [d[0] * u_axis[0] + d[1] * u_axis[1] + d[2] * u_axis[2], d[0] * v_axis[0] + d[1] * v_axis[1] + d[2] * v_axis[2]]
            };
            let u0 = uv(q0);
            let u1 = uv([9.9995, 0.0, 5.0]);
            let u2 = uv(q2);
            if let b::Loop::Edges { edges } = &mut rec.faces[front_face].loops[0] {
                for oe in edges.iter_mut() {
                    if oe.edge == e_front as u32 {
                        oe.pcurve = b::Curve2::RationalSpline {
                            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                            homogeneous: vec![[u0[0], u0[1], 1.0], [u1[0] * w, u1[1] * w, w], [u2[0], u2[1], 1.0]],
                        };
                    }
                }
            }
        }

        let e_sliver = rec.edges.len() as u32;
        rec.edges.push(b::Edge {
            nurbs: None,
            curve: b::Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![[10.0, 0.0, 0.0], [10.0, 0.0, 10.0 / 3.0], [10.0, 0.0, 20.0 / 3.0], [10.0, 0.0, 10.0]],
            },
            interval: [0.0, 1.0],
            vertices: [v_bot, v_top],
            tolerance: 0.005,
            uses: vec![
                b::EdgeUseRef { face: right_face as u32, r#loop: 0, position: 0, upper: true },
                b::EdgeUseRef { face: 6, r#loop: 0, position: 0, upper: false },
            ],
        });
        let right_pos = match &mut rec.faces[right_face].loops[0] {
            b::Loop::Edges { edges } => {
                let mut pos = 0;
                for (i, oe) in edges.iter_mut().enumerate() {
                    if oe.edge == e_front as u32 {
                        oe.edge = e_sliver;
                        // Keep exact same geometric direction on right_face: p_top -> p_bot.
                        oe.forward = false;
                        pos = i as u32;
                    }
                }
                pos
            }
            b::Loop::Vertex { .. } => panic!("expected edge loop"),
        };
        rec.edges[e_sliver as usize].uses[0].position = right_pos;
        for u in &mut rec.edges[e_front].uses {
            if u.face == right_face as u32 {
                *u = b::EdgeUseRef { face: 6, r#loop: 0, position: 1, upper: !reversed_dir };
            }
        }
        rec.faces.push(b::Face {
            nurbs: None,
            surface: b::Surface::Spline {
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![
                    vec![[10.0, 0.0, 0.0], [9.9994, 0.0, 10.0 / 3.0], [9.9994, 0.0, 20.0 / 3.0], [9.9996, 0.0, 10.0]],
                    vec![[10.0, 0.0, 0.0], [10.0, 0.0, 10.0 / 3.0], [10.0, 0.0, 20.0 / 3.0], [10.0004, 0.0, 10.0]],
                ],
            },
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: vec![b::Loop::Edges {
                edges: vec![
                    b::OrientedEdge {
                        edge: e_sliver,
                        forward: true,
                        pcurve: b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[1.0, 0.0], [1.0, 1.0]] },
                    },
                    b::OrientedEdge {
                        edge: e_front as u32,
                        forward: reversed_dir,
                        pcurve: b::Curve2::Spline {
                            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                            points: if reversed_dir { vec![[1.0, 1.0], [0.0, 0.5], [1.0, 0.0]] } else { vec![[1.0, 0.0], [0.0, 0.5], [1.0, 1.0]] },
                        },
                    },
                ],
            }],
        });
        if let b::Shell::Faces { faces, .. } = &mut rec.shells[0] {
            faces.push(b::OrientedFace { face: 6, forward: true });
        }
        let rec = rec.canonical().unwrap().brep;

        let bad = Body::from_record(rec).unwrap();
        let before = crate::validation::failing_check(&bad).unwrap().expect("sliver triggers Test #5");
        assert!(before.tests.iter().any(|t| t.name.contains("SmSurface::Test #5")), "{before:?}");

        let (repaired, report) = repair(&bad, &RepairOptions { gap: 0.05, patch_holes: false, heal_first: false }).unwrap();
        let poles = report.poles_repaired.as_ref().expect("poles_repaired populated");
        assert_eq!(poles.collapsed_slivers, 1, "{poles:?}");
        assert!(report.closed, "solid must stay closed");
        assert_eq!(report.faces, [7, 6]);
        assert!(crate::validation::failing_check(&repaired).unwrap().is_none(), "check passes after sliver collapse");
        assert!(report.largest_edge_tolerance[1] <= report.largest_edge_tolerance[0] + 1e-15, "edge tolerances must not grow");
    }
}
