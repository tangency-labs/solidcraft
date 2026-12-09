//! Healing periodic-seam and multi-turn seam-coincidence defects on B-reps without growing
//! tolerances or loosening validity checks.
//!
//! Covers:
//! - Multi-turn (> 1 turn) wound cylinders and cones whose natural start and end boundaries
//!   coincide at an integer number of turns (`SmSurface::Test #6`, spurious `SmFace::Test #29`,
//!   `#31`, `#36`): extending the surface by one quarter past its trimmed domain breaks the
//!   accidental boundary coincidence while leaving every trimmed UV curve and 3D point intact.
//! - Periodic faces (`<= 1` turn cylinders, cones, spheres, tori, and closed B-splines) failing
//!   `SmFace::Test #29` (`Face crosses Seam`), `#31` (`Face missing SeamEdge`), `#36`
//!   (`Face Near missing Seam`), or `SmVertexuse::Test #5` (`Bad Missing Seam`): rotating the
//!   periodic frame into an uncovered gap when the face covers less than one turn, or splitting
//!   at a clean seam via [`crate::topology::face::p1::split_at_seam_notified`] when the face spans
//!   a full period.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::tolerance_defects::face_incident_edges;
use crate::error::{EntityRef, Result, SolidError};
use crate::eval::form;
use crate::eval::{Frame as EvalFrame, Surface as EvalSurface};
use crate::geom::assert_array::{AssertArray, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::heal::face_props::LoopObject;
use crate::kernel::Kernel;
use crate::math::{det, EFF_ZERO};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::surface::cone::Cone;
use crate::surface::face_surface::{face_surface, spline_record, wound_label};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::p2::SurfaceEvaluate;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::{Torus, TorusOptions};
use crate::topology::brep::p1::HealLoopHandle;
use crate::topology::brep::p2::{self as brep_p2, OldSurface};
use crate::topology::brep::p3::{brep_copy_mapped, edit_brep};
use crate::topology::brep::validation::{check_brep_local, CheckLevel};
use crate::topology::edge::NotifyEnv;
use crate::topology::face::p1 as fp1;
use crate::topology::face::p1::SeamProblem;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p3 as fp3;
use crate::topology::face::p4::{self as fp4, has_seam_problem_in_brep_mut, HasSeamProblemOptions};
use crate::topology::proto_topology::p1::CopyBrepMap;
use crate::topology::{
    edgeuse::p1 as eu1, loopuse as lu1, vertexuse, Brep, EdgeId, FaceId, NamingScheme, VertexId,
};

const OP: &str = "heal::seam_defects";
const MIN_EDGE_SAMPLES: usize = 16;

/// Why a face's seam defect could not be healed cleanly without changing its geometry or tolerances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeamDefectRefusal {
    /// Surface kind is not supported for seam healing.
    UnsupportedSurface,
    /// No clear rotation, extension, or seam split fixed the defect.
    NoCleanFix,
    /// Candidate edit grew a tolerance or failed validation.
    ValidationFailed(String),
}

/// Summary of edits made by [`heal_seam_defects`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeamDefectHealed {
    /// Multi-turn wound faces whose unused domain end was extended off coincidence.
    pub extended_wound_faces: Vec<FaceId>,
    /// Open (non-periodic) near-closed B-spline faces whose surface was extended by ruled spans
    /// past its natural boundary so a missing-seam vertex sector no longer touches it.
    pub extended_open_faces: Vec<FaceId>,
    /// Periodic faces whose seam was rotated into an uncovered gap.
    pub rotated_faces: Vec<FaceId>,
    /// Full-period or blocked faces split cleanly along a seam: `(source_face, created_faces)`.
    pub split_faces: Vec<(FaceId, Vec<FaceId>)>,
    /// Faces newly created by splits: `(new_face, source_face)`.
    pub created_faces: Vec<(FaceId, FaceId)>,
    /// Faces whose seam defects could not be cleanly resolved.
    pub refused_faces: Vec<(FaceId, SeamDefectRefusal)>,
}

impl SeamDefectHealed {
    /// Whether any face in the B-rep was edited.
    #[must_use]
    pub fn any_changed(&self) -> bool {
        !self.extended_wound_faces.is_empty()
            || !self.extended_open_faces.is_empty()
            || !self.rotated_faces.is_empty()
            || !self.split_faces.is_empty()
    }
}

/// Captured entity tolerances before editing, to prove zero tolerance growth.
struct ToleranceSnapshot {
    faces: Vec<(FaceId, f64)>,
    edges: Vec<(EdgeId, f64)>,
    vertices: Vec<(VertexId, f64)>,
    max_existing: f64,
}

impl ToleranceSnapshot {
    fn capture(b: &Brep) -> Result<Self> {
        let mut max_existing = b.tolerance();
        let mut faces = Vec::new();
        for &f in b.face_list() {
            let t = b.face(f)?.tolerance;
            max_existing = max_existing.max(t);
            faces.push((f, t));
        }
        let mut edges = Vec::new();
        for &e in b.edge_list() {
            let t = b.edge(e)?.tolerance;
            max_existing = max_existing.max(t);
            edges.push((e, t));
        }
        let mut vertices = Vec::new();
        for &v in b.vertex_list() {
            let t = b.vertex(v)?.tolerance;
            max_existing = max_existing.max(t);
            vertices.push((v, t));
        }
        Ok(Self {
            faces,
            edges,
            vertices,
            max_existing,
        })
    }

    fn verify_mapped(
        &self,
        cand: &Brep,
        map: &CopyBrepMap<EntityRef>,
    ) -> std::result::Result<(), String> {
        let mut seen_faces = BTreeSet::new();
        for &(f, before) in &self.faces {
            if let Ok(Some(EntityRef::Face(cf))) = map.get_at(Some(EntityRef::Face(f))) {
                seen_faces.insert(cf);
                let Ok(rec) = cand.face(cf) else {
                    return Err(format!("missing mapped face {f:?}"));
                };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return Err(format!(
                        "face {f:?} tolerance grew: {before} -> {}",
                        rec.tolerance
                    ));
                }
            }
        }
        for &cf in cand.face_list() {
            if !seen_faces.contains(&cf) {
                let Ok(rec) = cand.face(cf) else {
                    return Err(format!("missing new face {cf:?}"));
                };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return Err(format!(
                        "new face {cf:?} tolerance {} > max {}",
                        rec.tolerance, self.max_existing
                    ));
                }
            }
        }

        let mut seen_edges = BTreeSet::new();
        for &(e, before) in &self.edges {
            if let Ok(Some(EntityRef::Edge(ce))) = map.get_at(Some(EntityRef::Edge(e))) {
                seen_edges.insert(ce);
                let Ok(rec) = cand.edge(ce) else {
                    return Err(format!("missing mapped edge {e:?}"));
                };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return Err(format!(
                        "edge {e:?} tolerance grew: {before} -> {}",
                        rec.tolerance
                    ));
                }
            }
        }
        for &ce in cand.edge_list() {
            if !seen_edges.contains(&ce) {
                let Ok(rec) = cand.edge(ce) else {
                    return Err(format!("missing new edge {ce:?}"));
                };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return Err(format!(
                        "new edge {ce:?} tolerance {} > max {}",
                        rec.tolerance, self.max_existing
                    ));
                }
            }
        }

        let mut seen_vertices = BTreeSet::new();
        for &(v, before) in &self.vertices {
            if let Ok(Some(EntityRef::Vertex(cv))) = map.get_at(Some(EntityRef::Vertex(v))) {
                seen_vertices.insert(cv);
                let Ok(rec) = cand.vertex(cv) else {
                    return Err(format!("missing mapped vertex {v:?}"));
                };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return Err(format!(
                        "vertex {v:?} tolerance grew: {before} -> {}",
                        rec.tolerance
                    ));
                }
            }
        }
        for &cv in cand.vertex_list() {
            if !seen_vertices.contains(&cv) {
                let Ok(rec) = cand.vertex(cv) else {
                    return Err(format!("missing new vertex {cv:?}"));
                };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return Err(format!(
                        "new vertex {cv:?} tolerance {} > max {}",
                        rec.tolerance, self.max_existing
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Returns `Some(test_name)` if any surviving affected entity introduces a new local validation
/// failure beyond `before_local`.
fn verify_local_edit_non_regression(
    k: &mut Kernel,
    b: &mut Brep,
    before_local: Option<&crate::topology::brep::validation::BrepCheck>,
    affected_faces: &[FaceId],
    before_edges: &[EdgeId],
) -> Result<Option<String>> {
    let Some(before) = before_local else {
        return Ok(None);
    };
    let live_faces: Vec<FaceId> = affected_faces
        .iter()
        .copied()
        .filter(|&f| b.face(f).is_ok())
        .collect();
    let mut edge_set: BTreeSet<EdgeId> = before_edges
        .iter()
        .copied()
        .filter(|&e| b.edge(e).is_ok())
        .collect();
    for e in face_incident_edges(b, &live_faces)? {
        edge_set.insert(e);
    }
    let live_edges: Vec<EdgeId> = edge_set.into_iter().collect();
    match check_brep_local(k, b, CheckLevel::Level2, &live_faces, &live_edges) {
        Ok(after) => Ok(after.first_new_failure_name(before).map(str::to_owned)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(e) if e.is_unported() => Ok(None),
        Err(e) => Ok(Some(e.to_string())),
    }
}

/// Repairs seam crossings, missing seam edges, missing seam vertex sectors, near-miss seams, and
/// coincident multi-turn wound surface boundaries across `b` with zero tolerance growth.
///
/// # Errors
///
/// Returns cancellation or out-of-fuel errors immediately, and kernel errors on broken topology.
pub fn heal_seam_defects(k: &mut Kernel, b: &mut Brep) -> Result<SeamDefectHealed> {
    let mut out = SeamDefectHealed::default();
    let initial_faces = b.face_list().to_vec();

    for f in initial_faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() {
            continue;
        }
        let Some(defect) = inspect_face_defect(k, b, f)? else {
            continue;
        };
        let before_edges = face_incident_edges(b, &[f])?;
        let before_local = if b.naming() == NamingScheme::Unknown {
            None
        } else {
            match check_brep_local(k, b, CheckLevel::Level2, &[f], &before_edges) {
                Ok(check) => Some(check),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(e) if e.is_unported() => None,
                Err(e) => return Err(e),
            }
        };

        if defect.multi_turn_closed {
            let backup = b.snapshot()?;
            match try_heal_multi_turn_face(k, b, f) {
                Ok(true) => {
                    match verify_local_edit_non_regression(
                        k,
                        b,
                        before_local.as_ref(),
                        &[f],
                        &before_edges,
                    ) {
                        Ok(None) => {
                            out.extended_wound_faces.push(f);
                            continue;
                        }
                        Ok(Some(_)) => b.restore(backup),
                        Err(e) => {
                            b.restore(backup);
                            return Err(e);
                        }
                    }
                }
                Err(e) if e.is_unported_or_cancelled() => {
                    b.restore(backup);
                    return Err(e);
                }
                Ok(false) | Err(_) => {
                    b.restore(backup);
                }
            }
        }

        // Why the bounded repair declined, so a cone it refuses is not then reported as an
        // unsupported surface kind by the periodic dispatch (which has no closed direction for it).
        let mut bounded_refusal: Option<String> = None;
        if defect.bounded_analytic_boundary {
            let backup = b.snapshot()?;
            match try_heal_bounded_analytic_face(k, b, f) {
                Ok(Ok(())) => {
                    match verify_local_edit_non_regression(
                        k,
                        b,
                        before_local.as_ref(),
                        &[f],
                        &before_edges,
                    ) {
                        Ok(None) => {
                            out.rotated_faces.push(f);
                            continue;
                        }
                        Ok(Some(why)) => {
                            b.restore(backup);
                            bounded_refusal = Some(format!("local check regression: {why}"));
                        }
                        Err(e) => {
                            b.restore(backup);
                            return Err(e);
                        }
                    }
                }
                Err(e) if e.is_unported_or_cancelled() => {
                    b.restore(backup);
                    return Err(e);
                }
                Ok(Err(why)) => {
                    b.restore(backup);
                    bounded_refusal = Some(why);
                }
                Err(e) => {
                    b.restore(backup);
                    bounded_refusal = Some(e.to_string());
                }
            }
        }

        let backup = b.snapshot()?;
        match try_heal_periodic_face(k, b, f, defect) {
            Ok(Ok(applied)) => {
                let affected_faces = match &applied {
                    AppliedEdit::ExtendedOpen | AppliedEdit::Rotated => vec![f],
                    AppliedEdit::Split(created) => {
                        let mut af = Vec::with_capacity(1 + created.len());
                        af.push(f);
                        af.extend_from_slice(created);
                        af
                    }
                };
                let verdict = match verify_local_edit_non_regression(
                    k,
                    b,
                    before_local.as_ref(),
                    &affected_faces,
                    &before_edges,
                ) {
                    Ok(verdict) => verdict,
                    Err(e) => {
                        b.restore(backup);
                        return Err(e);
                    }
                };
                if let Some(why) = verdict {
                    b.restore(backup);
                    out.refused_faces.push((
                        f,
                        SeamDefectRefusal::ValidationFailed(format!(
                            "local check regression: {why}"
                        )),
                    ));
                    continue;
                }
                match applied {
                    AppliedEdit::ExtendedOpen => {
                        out.extended_open_faces.push(f);
                    }
                    AppliedEdit::Rotated => {
                        out.rotated_faces.push(f);
                    }
                    AppliedEdit::Split(created) => {
                        for &nf in &created {
                            out.created_faces.push((nf, f));
                        }
                        out.split_faces.push((f, created));
                    }
                }
            }
            Ok(Err(refusal)) => {
                b.restore(backup);
                let refusal = match (refusal, bounded_refusal) {
                    (SeamDefectRefusal::UnsupportedSurface, Some(why)) => {
                        SeamDefectRefusal::ValidationFailed(format!("bounded repair: {why}"))
                    }
                    (refusal, _) => refusal,
                };
                out.refused_faces.push((f, refusal));
            }
            Err(e) => {
                b.restore(backup);
                return Err(e);
            }
        }
    }

    Ok(out)
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
struct FaceDefect {
    seam: SeamProblem,
    vertex_missing: bool,
    multi_turn_closed: bool,
    surface_coincident: bool,
    bounded_analytic_boundary: bool,
}

impl FaceDefect {
    fn any(self) -> bool {
        self.seam.crossed != SurfParamType::Neither
            || self.seam.missing != SurfParamType::Neither
            || self.seam.near_miss != SurfParamType::Neither
            || self.vertex_missing
            || self.multi_turn_closed
            || self.surface_coincident
            || self.bounded_analytic_boundary
    }
}

enum AppliedEdit {
    ExtendedOpen,
    Rotated,
    Split(Vec<FaceId>),
}

/// What seam defects face `f` has. Inspection may build missing UV trims (sector checks need
/// them) but holds their tolerance raises, so it never grows a tolerance of `b`.
fn inspect_face_defect(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<Option<FaceDefect>> {
    k.with_held_trim_raise(|k| inspect_face_defect_held(k, b, f))
}

fn inspect_face_defect_held(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<Option<FaceDefect>> {
    let check =
        has_seam_problem_in_brep_mut::<HealLoopHandle>(k, b, f, HasSeamProblemOptions::default())?;
    let vertex_missing = face_has_missing_seam_vertex(k, b, f)?;
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?
        .clone();
    let multi_turn_closed = is_multi_turn_closed_cone(k, &surface, fp2::tolerance(b, f)?)?;
    let surface_coincident = if matches!(
        surface.kind(),
        SurfaceKind::BSpline(_) | SurfaceKind::Cone(_)
    ) {
        surface_has_coincident_boundaries(k, &surface)?
    } else {
        false
    };
    let bounded_analytic_boundary = matches!(
        surface.kind(),
        SurfaceKind::Cone(cone)
            if cone.rev.is_bounded()?
                && !cone.rev.swap_uv
                && cone.rev.anal_uv_domain.u_interval().length() < 359.0
    ) && face_has_loop_outside_natural_boundary(k, b, f)?;

    let defect = FaceDefect {
        seam: check.problem,
        vertex_missing,
        multi_turn_closed,
        surface_coincident,
        bounded_analytic_boundary,
    };
    Ok(defect.any().then_some(defect))
}

fn face_has_loop_outside_natural_boundary(k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        if !lu1::is_loopuse_side_in_surface(k, b, lu, None, None)?.in_surface {
            return Ok(true);
        }
    }
    Ok(false)
}

fn face_has_missing_seam_vertex(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let loops = fp2::loops(b, f, false, None)?;
    for l in loops {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for vu in lu1::vertexuses(b, lu, None)?.into_iter().flatten() {
            if vertexuse::is_sector_missing_seam(k, b, vu, true)?.missing {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn surface_has_coincident_boundaries(k: &Kernel, surface: &Surface) -> Result<bool> {
    let mut reports = AssertArray::new();
    let _ok = surface.assert_valid(k, Some(&mut reports), 2, ObjectKey(1))?;
    Ok(reports.reports().iter().any(|rep| {
        !rep.is_warning()
            && rep
                .format_log_message()
                .contains("partially coincident boundaries")
    }))
}

fn is_multi_turn_closed_cone(k: &Kernel, surface: &Surface, face_tol: f64) -> Result<bool> {
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    let tol = face_tol.max(1e-4);
    let (closed, _) = surface.is_closed(k, &nat, SurfParamType::U, Some(tol), false)?;
    if !closed {
        return Ok(false);
    }
    match surface.kind() {
        SurfaceKind::Cone(cone) => {
            let span_deg = cone.rev.anal_uv_domain.u_interval().length();
            Ok(span_deg > 361.0 && span_deg.is_finite())
        }
        SurfaceKind::BSpline(bs) => {
            let rec = spline_record(bs)?;
            let dom = [
                [nat.u_interval().min(), nat.u_interval().max()],
                [nat.v_interval().min(), nat.v_interval().max()],
            ];
            let Some(n_spans) = bspline_unique_u_spans(&rec) else {
                return Ok(false);
            };
            if n_spans <= 4 {
                return Ok(false);
            }
            Ok(wound_label(k, &rec, dom)?.is_some())
        }
        _ => Ok(false),
    }
}

/// The distinct u knot values of a rational spline record, ascending.
fn distinct_u_knots(rec: &EvalSurface) -> Option<Vec<f64>> {
    let (EvalSurface::RationalSpline { u_knots, .. } | EvalSurface::Spline { u_knots, .. }) = rec
    else {
        return None;
    };
    let mut out: Vec<f64> = Vec::new();
    for &t in u_knots {
        if out.last() != Some(&t) {
            out.push(t);
        }
    }
    Some(out)
}

/// Whether every break of `old` is the break of `new` at the same index (`new` may run further).
fn breaks_on_grid(old: &[f64], new: &[f64]) -> bool {
    old.len() >= 2
        && old.len() <= new.len()
        && old
            .iter()
            .zip(new)
            .all(|(&a, &b)| (a - b).abs() <= 1e-12 * (1.0 + a.abs().max(b.abs())))
}

fn bspline_unique_u_spans(rec: &EvalSurface) -> Option<usize> {
    let EvalSurface::RationalSpline { u_knots, .. } = rec else {
        return None;
    };
    let mut distinct = 0usize;
    let mut prev: Option<f64> = None;
    for &t in u_knots {
        if prev != Some(t) {
            distinct += 1;
            prev = Some(t);
        }
    }
    distinct.checked_sub(1)
}

/// Extends an integer-turn wound `Cone` / `Cylinder` (or multi-turn `BSpline` proven by
/// `wound_label`) by 1 quarter (`+90°`) at its unused upper sweep end, preserving interior
/// parameterisation so all existing trims stay valid while breaking accidental boundary
/// coincidence.
fn try_heal_multi_turn_face(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let face = b.face(f)?;
    let old_uv = face.uv_domain;
    let face_tol = face.tolerance;
    let Some(old_surface) = face.surface.clone() else {
        return Ok(false);
    };
    let old_nat = old_surface.natural_uv_domain_with_nurb(k)?;

    let mut old_u_breaks: Option<Vec<f64>> = None;
    let (eval_label, domain_rad, u_shift) = match old_surface.kind() {
        SurfaceKind::Cone(cone) => {
            if cone.rev.swap_uv || cone.inside_out {
                return Ok(false);
            }
            let a_ivl = cone.rev.anal_uv_domain.u_interval();
            let h_ivl = cone.rev.anal_uv_domain.v_interval();
            if !(a_ivl.length() > 361.0 && a_ivl.length().is_finite()) {
                return Ok(false);
            }
            let (origin, x, y) = cone.rev.position.canonical();
            let eval_frame = EvalFrame {
                origin: [origin.x, origin.y, origin.z],
                x_axis: [x.x, x.y, x.z],
                y_axis: [y.x, y.y, y.z],
            };
            let eval_label = if cone.is_cylinder_class() {
                EvalSurface::Cylinder {
                    frame: eval_frame,
                    radius: cone.base_radius,
                }
            } else {
                EvalSurface::Cone {
                    frame: eval_frame,
                    radius_at_origin: cone.base_radius,
                    half_angle: cone.semi_angle_deg.to_radians(),
                }
            };
            let domain_rad = [
                [
                    a_ivl.min().to_radians(),
                    a_ivl.max().to_radians() + FRAC_PI_2,
                ],
                [h_ivl.min(), h_ivl.max()],
            ];
            (eval_label, domain_rad, 0.0)
        }
        SurfaceKind::BSpline(bs) => {
            let rec = spline_record(bs)?;
            let Some(n_spans) = bspline_unique_u_spans(&rec) else {
                return Ok(false);
            };
            if n_spans <= 4 {
                return Ok(false);
            }
            let dom = [
                [old_nat.u_interval().min(), old_nat.u_interval().max()],
                [old_nat.v_interval().min(), old_nat.v_interval().max()],
            ];
            let Some(eval_label) = wound_label(k, &rec, dom)? else {
                return Ok(false);
            };
            old_u_breaks = distinct_u_knots(&rec);
            let domain_rad = [
                [0.0, (n_spans as f64 + 1.0) * FRAC_PI_2],
                [old_nat.v_interval().min(), old_nat.v_interval().max()],
            ];
            (eval_label, domain_rad, old_nat.u_interval().min())
        }
        _ => return Ok(false),
    };
    let Some((mut wound_rec, _)) = form::wound_surface(&eval_label, domain_rad, face_tol) else {
        return Ok(false);
    };
    if u_shift != 0.0 {
        if let EvalSurface::RationalSpline { u_knots, .. } = &mut wound_rec {
            for t in u_knots {
                *t += u_shift;
            }
        }
    }
    // The rebuilt spline runs on unit-width quarters and the trims are kept as they are, so a
    // source whose u breaks are not that same grid has another parameterisation between them:
    // refuse it rather than prove identity from samples.
    if let Some(old_breaks) = old_u_breaks.as_deref() {
        let Some(new_breaks) = distinct_u_knots(&wound_rec) else {
            return Ok(false);
        };
        if !breaks_on_grid(old_breaks, &new_breaks) {
            return Ok(false);
        }
    }
    let built = face_surface(
        k,
        &wound_rec,
        None,
        [
            [old_uv.u_interval().min(), old_uv.u_interval().max()],
            [old_uv.v_interval().min(), old_uv.v_interval().max()],
        ],
        &[],
    )?;
    let mut new_surface = built.surface;
    let new_nat = new_surface.natural_uv_domain_with_nurb(k)?;

    // Check that the extended surface keeps the exact existing parameterisation over `old_uv`,
    // sampling inside every quarter (not only on quarter boundaries).
    let old_u = old_uv.u_interval();
    let old_v = old_uv.v_interval();
    let u_samples = (8.0 * (old_u.length() / FRAC_PI_2).ceil()).clamp(16.0, 512.0);
    let u_steps = if u_samples.is_finite() {
        u_samples as u32
    } else {
        16
    };
    for iu in 0..=u_steps {
        let u = old_u.min() + old_u.length() * (f64::from(iu) / f64::from(u_steps));
        for iv in 0..=2 {
            let v = old_v.min() + old_v.length() * (f64::from(iv) / 2.0);
            let uv = Point2::new(u, v);
            let Some(p_old) = old_surface.evaluate_point_written(k, uv)? else {
                return Ok(false);
            };
            let Some(p_new) = new_surface.evaluate_point_written(k, uv)? else {
                return Ok(false);
            };
            if p_old.distance(p_new) > EFF_ZERO * 1000.0 * (1.0 + p_old.max_dimension()) {
                return Ok(false);
            }
        }
    }

    // Ensure `new_uv` itself does not end on an exact integer-turn coincidence either.
    let mut new_uv = old_uv;
    let u_max_pad = (new_nat.u_interval().max() - old_u.max()).max(0.0);
    if u_max_pad > 1e-6 {
        let bump = (1e-5 * (1.0 + old_u.length())).min(0.5 * u_max_pad);
        new_uv = Extent2d::from_bounds(old_u.min(), old_v.min(), old_u.max() + bump, old_v.max());
    }

    // Verify on a mapped clone first (full rollback semantics).
    let (mut cand, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(false);
    };
    let mut cand_surface = new_surface.clone();
    if let Some(owner) = cand.face(cf)?.surface.as_ref().and_then(Surface::owner) {
        let _ = cand_surface.set_owner(Some(owner));
    }
    cand.face_mut(cf)?.surface = Some(cand_surface);
    cand.sync_face_surface_tolerance(cf)?;
    fp2::set_uv_domain(&mut cand, cf, &new_uv)?;
    if !face_is_seam_clean(k, &mut cand, cf)? {
        return Ok(false);
    }

    // Commit directly onto `b`: interior parameterisation is identical, so trims stay intact.
    if let Some(owner) = b.face(f)?.surface.as_ref().and_then(Surface::owner) {
        let _ = new_surface.set_owner(Some(owner));
    }
    b.face_mut(f)?.surface = Some(new_surface);
    b.sync_face_surface_tolerance(f)?;
    fp2::set_uv_domain(b, f, &new_uv)?;
    b.refresh_cached_topology();
    Ok(true)
}

/// Widens and rotates a bounded partial cone/cylinder whose trimmed loop sits on its natural
/// boundary so the boundary lies strictly inside the widened surface with zero tolerance growth.
fn try_heal_bounded_analytic_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<std::result::Result<(), String>> {
    let Some(old_surface) = fp2::surface(b, f)?.cloned() else {
        return Ok(Err("face without surface".into()));
    };
    let SurfaceKind::Cone(cone) = old_surface.kind() else {
        return Ok(Err("not a cone or cylinder".into()));
    };
    if !cone.rev.is_bounded()? || cone.rev.swap_uv {
        return Ok(Err("cone not bounded or its parameters swapped".into()));
    }
    let (origin, x, y) = cone.rev.position.canonical();
    let z = x.cross(y);
    let face_tol = fp2::tolerance(b, f)?;

    let mut angles = Vec::new();
    let mut h_min = f64::INFINITY;
    let mut h_max = f64::NEG_INFINITY;
    for e in fp4::edges(b, f, None, false, None)? {
        let edge_rec = b.edge(e)?;
        let Some(c) = edge_rec.curve.as_ref() else {
            return Ok(Err("boundary edge without curve".into()));
        };
        let ivl = edge_rec.interval;
        for step in 0..=4 {
            let t = ivl.min() + ivl.length() * (f64::from(step) / 4.0);
            let p = c.evaluate_point(k, t)?;
            let d = p - origin;
            let theta = det::atan2(d.dot(y), d.dot(x)).rem_euclid(TAU);
            if theta.is_finite() {
                angles.push(theta);
            }
            let h = d.dot(z);
            if h.is_finite() {
                h_min = h_min.min(h);
                h_max = h_max.max(h);
            }
        }
    }
    if angles.is_empty() || !h_min.is_finite() || !h_max.is_finite() {
        return Ok(Err("boundary angles or heights not measurable".into()));
    }
    angles.sort_by(f64::total_cmp);

    let (Some(&first_angle), Some(&last_angle)) = (angles.first(), angles.last()) else {
        return Ok(Err("boundary angles not measurable".into()));
    };
    let mut max_gap = (first_angle + TAU) - last_angle;
    let mut gap_start = last_angle;
    for w in angles.windows(2) {
        let [a0, a1] = *w else { continue };
        let g = a1 - a0;
        if g > max_gap {
            max_gap = g;
            gap_start = a0;
        }
    }
    let gap_mid = gap_start + 0.5 * max_gap;
    let occ_span = TAU - max_gap;
    let occ_mid = gap_mid + PI;
    let rot_rad = if occ_span < 70.0_f64.to_radians() {
        occ_mid - 45.0_f64.to_radians()
    } else {
        gap_mid
    };

    let (sin, cos) = det::sin_cos(rot_rad);
    let nx = x * cos + z.cross(x) * sin;
    let ny = y * cos + z.cross(y) * sin;

    let v_min = cone.rev.anal_uv_domain.v_interval().min().min(h_min);
    let v_max = cone.rev.anal_uv_domain.v_interval().max().max(h_max);
    let v_span = (v_max - v_min).max(0.0);
    let mut v_pad = (v_span * 0.01).max(face_tol * 4.0);

    let new_surface = if cone.is_cylinder_class() {
        let v0 = v_min - v_pad;
        let height = v_span + 2.0 * v_pad;
        if !(height > 0.0 && height.is_finite()) {
            return Ok(Err("widened cylinder has no height".into()));
        }
        let mut next = Cone::new_cylinder_bounded(
            origin + z * v0,
            nx,
            ny,
            cone.base_radius,
            0.0,
            360.0,
            height,
            cone.rev.swap_uv,
            cone.inside_out,
            false,
        );
        next.make_nurb(k)?;
        Surface::from(next)
    } else {
        let slope = det::tan(cone.semi_angle_deg.to_radians());
        let min_r = 0.01 * cone.base_radius.abs().max(1e-6);
        if slope > 0.0 {
            let max_pad_bot = ((cone.base_radius + v_min * slope - min_r) / slope).max(0.0);
            v_pad = v_pad.min(max_pad_bot);
        } else if slope < 0.0 {
            let max_pad_top = ((min_r - (cone.base_radius + v_max * slope)) / slope).max(0.0);
            v_pad = v_pad.min(max_pad_top);
        }
        let v0 = v_min - v_pad;
        let v1 = v_max + v_pad;
        let r_bot = cone.base_radius + v0 * slope;
        let r_top = cone.base_radius + v1 * slope;
        let height = v1 - v0;
        if !(height > 0.0 && height.is_finite() && r_bot > min_r && r_top > min_r) {
            return Ok(Err("widened cone would reach its apex".into()));
        }
        let mut next = Cone::new_bounded(
            origin + z * v0,
            nx,
            ny,
            r_bot,
            r_top,
            0.0,
            360.0,
            height,
            cone.rev.swap_uv,
            cone.inside_out,
            false,
        );
        next.make_nurb(k)?;
        Surface::from(next)
    };

    let snap = ToleranceSnapshot::capture(b)?;
    let (mut cand, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(Err("missing mapped face".into()));
    };
    let surface_for_cand = new_surface.clone();
    if let Err(e) = edit_brep(k, &mut cand, |k, cand, scope| {
        replace_surface_and_trims(k, cand, scope.env, cf, surface_for_cand)
    }) {
        if e.is_unported_or_cancelled() {
            return Err(e);
        }
        return Ok(Err(format!("replace_surface_and_trims: {e}")));
    }
    if let Err(why) = snap.verify_mapped(&cand, &map) {
        return Ok(Err(why));
    }
    if !face_is_seam_clean(k, &mut cand, cf)? {
        return Ok(Err("face not seam-clean on the widened surface".into()));
    }
    if face_has_loop_outside_natural_boundary(k, &cand, cf)? {
        return Ok(Err("a loop still leaves the widened surface".into()));
    }

    edit_brep(k, b, |k, b, scope| {
        replace_surface_and_trims(k, b, scope.env, f, new_surface)
    })?;
    b.refresh_cached_topology();
    Ok(Ok(()))
}

fn face_is_seam_clean(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let check =
        has_seam_problem_in_brep_mut::<HealLoopHandle>(k, b, f, HasSeamProblemOptions::default())?;
    if check.problem.crossed != SurfParamType::Neither
        || check.problem.missing != SurfParamType::Neither
        || check.problem.near_miss != SurfParamType::Neither
    {
        return Ok(false);
    }
    if face_has_missing_seam_vertex(k, b, f)? {
        return Ok(false);
    }
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?
        .clone();
    if surface_has_coincident_boundaries(k, &surface)? {
        return Ok(false);
    }
    Ok(true)
}

fn try_heal_periodic_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    defect: FaceDefect,
) -> Result<std::result::Result<AppliedEdit, SeamDefectRefusal>> {
    if !defect.any() {
        return Ok(Err(SeamDefectRefusal::NoCleanFix));
    }
    let snap = ToleranceSnapshot::capture(b)?;
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "face without surface"))?
        .clone();
    let dirs = periodic_dirs_for(k, &surface)?;
    if dirs.is_empty() {
        if defect.vertex_missing {
            if let Some(res) = try_heal_non_periodic_near_closed_face(k, b, f, &surface, &snap)? {
                return Ok(match res {
                    Ok(()) => Ok(AppliedEdit::ExtendedOpen),
                    Err(why) => Err(SeamDefectRefusal::ValidationFailed(why)),
                });
            }
        }
        return Ok(Err(SeamDefectRefusal::UnsupportedSurface));
    }

    let mut last_failure: Option<String> = None;

    // 1. Try rotating each problematic periodic direction into its widest boundary-clear gap.
    for &dir in &dirs {
        let angles = candidate_gap_midpoints(k, b, f, &surface, dir)?;
        if angles.is_empty() && last_failure.is_none() {
            last_failure = Some("no boundary-clear angular gap found".into());
        }
        for at in angles {
            let Some(rotated) = reframe_analytic_to(k, b, f, &surface, dir, at)? else {
                last_failure.get_or_insert_with(|| "reframe_analytic_to returned None".into());
                continue;
            };
            match try_commit_replace(k, b, f, rotated, &snap)? {
                Ok(()) => return Ok(Ok(AppliedEdit::Rotated)),
                Err(why) => {
                    last_failure = Some(why);
                }
            }
        }
    }

    // 2. If rotation did not resolve the defect (for example a full 360° band missing a seam
    // edge, crossing a seam, or carrying a near-miss seam edge), try splitting cleanly at the seam.
    if defect.seam.crossed != SurfParamType::Neither
        || defect.seam.missing != SurfParamType::Neither
        || defect.seam.near_miss != SurfParamType::Neither
        || defect.vertex_missing
    {
        match try_commit_split(k, b, f, &snap)? {
            Ok(created) => return Ok(Ok(AppliedEdit::Split(created))),
            Err(why) => {
                last_failure = Some(why);
            }
        }
        // Try rotating away from boundary vertices first, then splitting at the seam.
        for &dir in &dirs {
            let vertex_clear = candidate_vertex_clear_midpoints(k, b, f, &surface, dir)?;
            for at in vertex_clear {
                let Some(rotated) = reframe_analytic_to(k, b, f, &surface, dir, at)? else {
                    continue;
                };
                match try_commit_replace_and_split(k, b, f, rotated, &snap)? {
                    Ok(created) => return Ok(Ok(AppliedEdit::Split(created))),
                    Err(why) => {
                        last_failure = Some(why);
                    }
                }
            }
        }
    }

    Ok(Err(match last_failure {
        Some(why) => SeamDefectRefusal::ValidationFailed(why),
        None => SeamDefectRefusal::NoCleanFix,
    }))
}

fn periodic_dirs_for(k: &Kernel, surface: &Surface) -> Result<Vec<SurfParamType>> {
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    let mut dirs = Vec::new();
    for dir in [SurfParamType::U, SurfParamType::V] {
        if surface.is_closed(k, &nat, dir, None, false)?.0 {
            dirs.push(dir);
        }
    }
    Ok(dirs)
}

fn try_heal_non_periodic_near_closed_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
    snap: &ToleranceSnapshot,
) -> Result<Option<std::result::Result<(), String>>> {
    let SurfaceKind::BSpline(bs) = surface.kind() else {
        return Ok(None);
    };
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    let (mut missing_u, mut missing_v) = (false, false);
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for vu in lu1::vertexuses(b, lu, None)?.into_iter().flatten() {
            let m = vertexuse::is_sector_missing_seam(k, b, vu, true)?;
            missing_u |= m.u;
            missing_v |= m.v;
        }
    }
    let mut expand_dirs = Vec::new();
    for (dir, flagged) in [(SurfParamType::U, missing_u), (SurfParamType::V, missing_v)] {
        if flagged
            && !surface.is_closed(k, &nat, dir, None, false)?.0
            && !surface.is_periodic(k, &nat, dir)?
        {
            expand_dirs.push(dir);
        }
    }
    if expand_dirs.is_empty() {
        return Ok(None);
    }
    let old_uv = b.face(f)?.uv_domain;
    let face_tol = fp2::tolerance(b, f)?;
    let tol_3d = face_tol.max(crate::surface::surface::p1::zone_tol_3d(k, surface)?);
    let mut expanded = bs.clone();
    for dir in expand_dirs {
        let ivl = if dir == SurfParamType::U {
            nat.u_interval()
        } else {
            nat.v_interval()
        };
        let span = ivl.length();
        if !(span > 0.0 && span.is_finite()) {
            return Ok(None);
        }
        let dir_vec = if dir == SurfParamType::U {
            crate::geom::vector2d::Vec2::new(1.0, 0.0)
        } else {
            crate::geom::vector2d::Vec2::new(0.0, 1.0)
        };
        // Probe the natural limits of the direction being extended across the trimmed range
        // of the other direction.
        let other = if dir == SurfParamType::U {
            old_uv.v_interval()
        } else {
            old_uv.u_interval()
        };
        let mut max_tol_2d = 0.0_f64;
        for along in [ivl.min(), ivl.evaluate(0.5), ivl.max()] {
            for across in [other.min(), other.evaluate(0.5), other.max()] {
                let uv = if dir == SurfParamType::U {
                    Point2::new(along, across)
                } else {
                    Point2::new(across, along)
                };
                if let Ok(t2d) =
                    crate::surface::surface::p1::map_to_2d_dir(k, tol_3d, uv, dir_vec, surface)
                {
                    if t2d.is_finite() {
                        max_tol_2d = max_tol_2d.max(t2d);
                    }
                }
            }
        }
        let pad = (2.0 * max_tol_2d).max(0.5 * span).min(100.0 * span);
        if expanded
            .expand_boundary_span_ruled(ivl.min() - pad, dir)
            .is_err()
            || expanded
                .expand_boundary_span_ruled(ivl.max() + pad, dir)
                .is_err()
        {
            return Ok(None);
        }
    }
    let new_surface = Surface::from(expanded);
    for iu in 0..=4 {
        let u = old_uv.u_interval().evaluate(f64::from(iu) / 4.0);
        for iv in 0..=4 {
            let v = old_uv.v_interval().evaluate(f64::from(iv) / 4.0);
            let uv = Point2::new(u, v);
            let p_old = surface.evaluate_point(k, uv)?;
            let p_new = new_surface.evaluate_point(k, uv)?;
            if p_old.distance(p_new) > 1e-6 {
                return Ok(Some(Err(
                    "extended surface drifted on trimmed domain".into()
                )));
            }
        }
    }
    Ok(Some(try_commit_replace(k, b, f, new_surface, snap)?))
}

fn try_commit_replace(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    new_surface: Surface,
    snap: &ToleranceSnapshot,
) -> Result<std::result::Result<(), String>> {
    let (mut cand, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(Err("missing mapped face".into()));
    };
    let ok = (|| -> Result<std::result::Result<(), String>> {
        let surface_for_cand = new_surface.clone();
        if let Err(e) = edit_brep(k, &mut cand, |k, cand, scope| {
            replace_surface_and_trims(k, cand, scope.env, cf, surface_for_cand)
        }) {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
            return Ok(Err(format!("replace_surface_and_trims: {e}")));
        }
        if let Err(why) = snap.verify_mapped(&cand, &map) {
            return Ok(Err(why));
        }
        if !face_is_seam_clean(k, &mut cand, cf)? {
            return Ok(Err("face not seam-clean after rotate".into()));
        }
        Ok(Ok(()))
    })()?;
    if let Err(why) = ok {
        return Ok(Err(why));
    }
    edit_brep(k, b, |k, b, scope| {
        replace_surface_and_trims(k, b, scope.env, f, new_surface)
    })?;
    Ok(Ok(()))
}

fn try_commit_split(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    snap: &ToleranceSnapshot,
) -> Result<std::result::Result<Vec<FaceId>, String>> {
    let (mut cand, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(Err("missing mapped face".into()));
    };
    let ok = (|| -> Result<std::result::Result<(), String>> {
        let created = match edit_brep(k, &mut cand, |k, cand, scope| {
            split_face_cleanly(k, cand, scope.env, cf)
        }) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => return Ok(Err(format!("split_face_cleanly: {e}"))),
        };
        if let Err(why) = snap.verify_mapped(&cand, &map) {
            return Ok(Err(why));
        }
        if !face_is_seam_clean(k, &mut cand, cf)? {
            return Ok(Err("split original face not seam-clean".into()));
        }
        for &nf in &created {
            if cand.face(nf).is_ok() && !face_is_seam_clean(k, &mut cand, nf)? {
                return Ok(Err("split new face not seam-clean".into()));
            }
        }
        Ok(Ok(()))
    })()?;
    if let Err(why) = ok {
        return Ok(Err(why));
    }
    let created = edit_brep(k, b, |k, b, scope| split_face_cleanly(k, b, scope.env, f))?;
    Ok(Ok(created))
}

fn try_commit_replace_and_split(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    new_surface: Surface,
    snap: &ToleranceSnapshot,
) -> Result<std::result::Result<Vec<FaceId>, String>> {
    let (mut cand, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(Err("missing mapped face".into()));
    };
    let ok = (|| -> Result<std::result::Result<(), String>> {
        let surface_for_cand = new_surface.clone();
        let created = match edit_brep(k, &mut cand, |k, cand, scope| {
            replace_surface_and_trims(k, cand, scope.env, cf, surface_for_cand)?;
            split_face_cleanly(k, cand, scope.env, cf)
        }) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => return Ok(Err(format!("replace_and_split: {e}"))),
        };
        if let Err(why) = snap.verify_mapped(&cand, &map) {
            return Ok(Err(why));
        }
        if !face_is_seam_clean(k, &mut cand, cf)? {
            return Ok(Err("replace_and_split original face not seam-clean".into()));
        }
        for &nf in &created {
            if cand.face(nf).is_ok() && !face_is_seam_clean(k, &mut cand, nf)? {
                return Ok(Err("replace_and_split new face not seam-clean".into()));
            }
        }
        Ok(Ok(()))
    })()?;
    if let Err(why) = ok {
        return Ok(Err(why));
    }
    let created = edit_brep(k, b, |k, b, scope| {
        replace_surface_and_trims(k, b, scope.env, f, new_surface)?;
        split_face_cleanly(k, b, scope.env, f)
    })?;
    Ok(Ok(created))
}

fn replace_surface_and_trims(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    new_surface: Surface,
) -> Result<()> {
    let this = (env.key_of)(EntityRef::Face(f));
    k.with_held_trim_raise_ref(|k| {
        let prev_refit = k.caches.refit_raising_trims.replace(true);
        let res = (|| -> Result<()> {
            brep_p2::replace_surface(k, b, env, f, new_surface, this, OldSurface::Delete, false)?;
            fp3::create_uv_trim_curves_notified(k, b, f, false, None, Some(env))?;
            Ok(())
        })();
        k.caches.refit_raising_trims.set(prev_refit);
        res
    })
}

fn split_face_cleanly(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
) -> Result<Vec<FaceId>> {
    k.with_held_trim_raise(|k| {
        let prev_refit = k.caches.refit_raising_trims.replace(true);
        let res = (|| -> Result<Vec<FaceId>> {
            let check = has_seam_problem_in_brep_mut::<HealLoopHandle>(
                k,
                b,
                f,
                HasSeamProblemOptions::default(),
            )?;
            let problem = check.problem;
            if problem.crossed == SurfParamType::Neither
                && problem.missing == SurfParamType::Neither
            {
                return Ok(Vec::new());
            }
            let (mut class_u, mut class_v) = (check.class_u, check.class_v);
            let split = fp1::split_at_seam_notified(
                k,
                b,
                Some(env),
                f,
                &mut class_u,
                &mut class_v,
                problem,
                None,
                &|o: HealLoopHandle| o.as_topology(),
            )?;
            let mut seams = Vec::new();
            for &e in &split.edges {
                if b.edge(e).is_ok() {
                    fp1::store_imported_seam_curve(k, b, e, env)?;
                    seams.push(e);
                }
            }
            if face_missing_any_trim(b, f)? {
                fp3::create_uv_trim_curves_notified(k, b, f, false, None, Some(env))?;
            }
            for &nf in &split.faces {
                if b.face(nf).is_ok() && face_missing_any_trim(b, nf)? {
                    fp3::create_uv_trim_curves_notified(k, b, nf, false, None, Some(env))?;
                }
            }
            let mut all_faces = vec![f];
            for &nf in &split.faces {
                if b.face(nf).is_ok() && !all_faces.contains(&nf) {
                    all_faces.push(nf);
                }
            }
            fp1::normalize_split_seam_trims(k, b, &all_faces, &mut seams, false)?;
            Ok(split.faces)
        })();
        k.caches.refit_raising_trims.set(prev_refit);
        res
    })
}

fn face_missing_any_trim(b: &Brep, f: FaceId) -> Result<bool> {
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for eu in lu1::edgeuses(b, lu, None, None)? {
            if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn candidate_gap_midpoints(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
) -> Result<Vec<f64>> {
    let Some(frame) = analytic_frame(surface, dir) else {
        return bspline_gap_midpoints(k, b, f, surface, dir);
    };
    let face_tol = fp2::tolerance(b, f)?;
    let mut spans = Vec::new();
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for eu in lu1::edgeuses(b, lu, None, None)? {
            let Some(e) = eu1::edge(b, eu)? else {
                continue;
            };
            let edge = b.edge(e)?;
            let Some(curve) = edge.curve.as_ref() else {
                continue;
            };
            let pad_tol = edge.tolerance.max(face_tol);
            let ivl = edge.interval;
            let mut last: Option<f64> = None;
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for s in 0..=MIN_EDGE_SAMPLES {
                let t = ivl.min() + ivl.length() * (s as f64 / MIN_EDGE_SAMPLES as f64);
                let p = curve.evaluate_point(k, t)?;
                let Some((ang, rad)) = frame.angle_and_radius(p) else {
                    continue;
                };
                let ang_pad = if rad > 1e-9 {
                    (pad_tol / rad).min(0.25 * TAU)
                } else {
                    0.0
                };
                let unwrapped = match last {
                    Some(prev) => prev + wrap_by(ang - prev, TAU),
                    None => ang,
                };
                lo = lo.min(unwrapped - ang_pad);
                hi = hi.max(unwrapped + ang_pad);
                last = Some(unwrapped);
            }
            if lo.is_finite() && hi.is_finite() && lo <= hi {
                spans.push([lo, hi]);
            }
        }
    }
    let gaps = gaps_in_period(&spans, 0.0, TAU);
    Ok(gaps.into_iter().map(|(_, mid)| mid).collect())
}

fn param_coord(uv: Point3, dir: SurfParamType) -> f64 {
    if dir == SurfParamType::U {
        uv.x
    } else {
        uv.y
    }
}

fn param_deriv_len(k: &Kernel, surface: &Surface, uv: Point2, dir: SurfParamType) -> Result<f64> {
    let (_, du, dv) = surface.evaluate_1st_derivatives(k, uv, true, true)?;
    Ok(if dir == SurfParamType::U {
        du.length()
    } else {
        dv.length()
    })
}

fn bspline_gap_midpoints(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
) -> Result<Vec<f64>> {
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
        return Ok(Vec::new());
    }
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    if !surface.is_closed(k, &nat, dir, None, false)?.0 {
        return Ok(Vec::new());
    }
    let ivl = if dir == SurfParamType::U {
        nat.u_interval()
    } else {
        nat.v_interval()
    };
    let (a, b_dom) = (ivl.min(), ivl.max());
    let period = b_dom - a;
    if !(period > 0.0 && period.is_finite()) {
        return Ok(Vec::new());
    }
    let face_tol = fp2::tolerance(b, f)?;
    let mut spans = Vec::new();
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for eu in lu1::edgeuses(b, lu, None, None)? {
            let Some(e) = eu1::edge(b, eu)? else {
                continue;
            };
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(Vec::new());
            };
            let pad_tol = b.edge(e)?.tolerance.max(face_tol);
            let tiv = trim.natural_interval();
            let mut last: Option<f64> = None;
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for s in 0..=MIN_EDGE_SAMPLES {
                let t = tiv.min() + tiv.length() * (s as f64 / MIN_EDGE_SAMPLES as f64);
                let uv = trim.evaluate_point(k, t)?;
                let param = param_coord(uv, dir);
                let deriv = param_deriv_len(k, surface, Point2::new(uv.x, uv.y), dir)?;
                let pad = if deriv > 1e-9 {
                    (pad_tol / deriv).min(0.25 * period)
                } else {
                    0.0
                };
                let unwrapped = match last {
                    Some(prev) => prev + wrap_by(param - prev, period),
                    None => param,
                };
                lo = lo.min(unwrapped - pad);
                hi = hi.max(unwrapped + pad);
                last = Some(unwrapped);
            }
            if lo.is_finite() && hi.is_finite() && lo <= hi {
                spans.push([lo, hi]);
            }
        }
    }
    let gaps = gaps_in_period(&spans, a, b_dom);
    Ok(gaps.into_iter().map(|(_, mid)| mid).collect())
}

fn bspline_vertex_clear_midpoints(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
) -> Result<Vec<f64>> {
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
        return Ok(Vec::new());
    }
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    if !surface.is_closed(k, &nat, dir, None, false)?.0 {
        return Ok(Vec::new());
    }
    let ivl = if dir == SurfParamType::U {
        nat.u_interval()
    } else {
        nat.v_interval()
    };
    let (a, b_dom) = (ivl.min(), ivl.max());
    let period = b_dom - a;
    if !(period > 0.0 && period.is_finite()) {
        return Ok(Vec::new());
    }
    let face_tol = fp2::tolerance(b, f)?;
    let mut spans = vec![[a - 1e-3 * period, a + 1e-3 * period]];
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for eu in lu1::edgeuses(b, lu, None, None)? {
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                continue;
            };
            let v_tol = eu1::vertexuse(b, eu)?
                .and_then(|vu| b.vertexuse(vu).ok()?.vertex)
                .and_then(|vid| b.vertex(vid).ok())
                .map_or(face_tol, |v| v.tolerance.max(face_tol));
            let tiv = trim.natural_interval();
            for t in [tiv.min(), tiv.max()] {
                let uv = trim.evaluate_point(k, t)?;
                let param = param_coord(uv, dir);
                let deriv = param_deriv_len(k, surface, Point2::new(uv.x, uv.y), dir)?;
                let pad = if deriv > 1e-9 {
                    (v_tol / deriv).max(1e-3 * period).min(0.25 * period)
                } else {
                    1e-2 * period
                };
                spans.push([param - pad, param + pad]);
            }
        }
    }
    let gaps = gaps_in_period(&spans, a, b_dom);
    Ok(gaps.into_iter().map(|(_, mid)| mid).collect())
}

fn candidate_vertex_clear_midpoints(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
) -> Result<Vec<f64>> {
    let Some(frame) = analytic_frame(surface, dir) else {
        return bspline_vertex_clear_midpoints(k, b, f, surface, dir);
    };
    let face_tol = fp2::tolerance(b, f)?;
    let mut spans = Vec::new();
    for l in fp2::loops(b, f, false, None)? {
        let Some(lu) = b.loop_(l)?.loopuse else {
            continue;
        };
        for vu in lu1::vertexuses(b, lu, None)?.into_iter().flatten() {
            let Some(vid) = b.vertexuse(vu)?.vertex else {
                continue;
            };
            let v = b.vertex(vid)?;
            let Some((ang, rad)) = frame.angle_and_radius(v.point) else {
                continue;
            };
            let pad = if rad > 1e-9 {
                let raw = v.tolerance.max(face_tol) / rad;
                raw.clamp(1e-3, 1.57)
            } else {
                1e-2
            };
            spans.push([ang - pad, ang + pad]);
        }
    }
    let gaps = gaps_in_period(&spans, 0.0, TAU);
    Ok(gaps.into_iter().map(|(_, mid)| mid).collect())
}

enum AnalyticAngleFrame {
    Axis {
        origin: Point3,
        x: Vec3,
        y: Vec3,
    },
    TorusTube {
        origin: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        major_radius: f64,
    },
}

impl AnalyticAngleFrame {
    fn angle_and_radius(&self, p: Point3) -> Option<(f64, f64)> {
        match *self {
            Self::Axis { origin, x, y } => {
                let d = p - origin;
                let px = d.dot(x);
                let py = d.dot(y);
                let rad = det::hypot(px, py);
                if !(rad > 1e-12 && rad.is_finite()) {
                    return None;
                }
                Some((det::atan2(py, px).rem_euclid(TAU), rad))
            }
            Self::TorusTube {
                origin,
                x,
                y,
                z,
                major_radius,
            } => {
                let d = p - origin;
                let px = d.dot(x);
                let py = d.dot(y);
                let rho = det::hypot(px, py);
                if !(rho > 1e-12 && rho.is_finite()) {
                    return None;
                }
                let pz = d.dot(z);
                let dr = rho - major_radius;
                let tube_r = det::hypot(dr, pz);
                if !(tube_r > 1e-12 && tube_r.is_finite()) {
                    return None;
                }
                Some((det::atan2(pz, dr).rem_euclid(TAU), tube_r))
            }
        }
    }
}

fn analytic_frame(surface: &Surface, dir: SurfParamType) -> Option<AnalyticAngleFrame> {
    let sup = AnalyticSupport::of(surface)?;
    match (sup, surface.kind()) {
        (
            AnalyticSupport::Cylinder { placement, .. } | AnalyticSupport::Cone { placement, .. },
            SurfaceKind::Cone(cone),
        ) => {
            let expected = if cone.rev.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir != expected {
                return None;
            }
            let (origin, x, y) = placement.canonical();
            Some(AnalyticAngleFrame::Axis { origin, x, y })
        }
        (AnalyticSupport::Sphere { placement, .. }, SurfaceKind::Sphere(sp)) => {
            let expected = if sp.base.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir != expected {
                return None;
            }
            let (origin, x, y) = placement.canonical();
            Some(AnalyticAngleFrame::Axis { origin, x, y })
        }
        (
            AnalyticSupport::Torus {
                placement,
                major_radius,
                ..
            },
            SurfaceKind::Torus(torus),
        ) => {
            let (origin, x, y) = placement.canonical();
            let z = x.cross(y);
            let sweep_dir = if torus.base.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir == sweep_dir {
                Some(AnalyticAngleFrame::Axis { origin, x, y })
            } else {
                Some(AnalyticAngleFrame::TorusTube {
                    origin,
                    x,
                    y,
                    z,
                    major_radius,
                })
            }
        }
        _ => None,
    }
}

fn reframe_analytic_to(
    k: &Kernel,
    _b: &Brep,
    _f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
    at: f64,
) -> Result<Option<Surface>> {
    let rotate_axes = |x: Vec3, y: Vec3, z: Vec3, angle: f64| -> (Vec3, Vec3) {
        let (sin, cos) = det::sin_cos(angle);
        let nx = x * cos + z.cross(x) * sin;
        let ny = y * cos + z.cross(y) * sin;
        (nx, ny)
    };
    let rebuilt = match surface.kind() {
        SurfaceKind::Cone(cone) => {
            let angle_dir = if cone.rev.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir != angle_dir || cone.rev.anal_uv_domain.u_interval().length() > 361.0 {
                return Ok(None);
            }
            let (origin, x, y) = cone.rev.position.canonical();
            let z = x.cross(y);
            let (nx, ny) = rotate_axes(x, y, z, at);
            let mut next = if cone.rev.is_bounded()? {
                let v_ivl = cone.rev.anal_uv_domain.v_interval();
                let height = v_ivl.length();
                if !(height > 0.0 && height.is_finite()) {
                    return Ok(None);
                }
                let new_origin = origin + z * v_ivl.min();
                if cone.is_cylinder_class() {
                    Cone::new_cylinder_bounded(
                        new_origin,
                        nx,
                        ny,
                        cone.base_radius,
                        0.0,
                        360.0,
                        height,
                        cone.rev.swap_uv,
                        cone.inside_out,
                        false,
                    )
                } else {
                    let slope = det::tan(cone.semi_angle_deg.to_radians());
                    let r_bot = cone.base_radius + v_ivl.min() * slope;
                    let r_top = cone.base_radius + v_ivl.max() * slope;
                    Cone::new_bounded(
                        new_origin,
                        nx,
                        ny,
                        r_bot,
                        r_top,
                        0.0,
                        360.0,
                        height,
                        cone.rev.swap_uv,
                        cone.inside_out,
                        false,
                    )
                }
            } else {
                let mut c = Cone::new_unbounded(
                    k,
                    origin,
                    nx,
                    ny,
                    cone.base_radius,
                    cone.semi_angle_deg,
                    cone.rev.swap_uv,
                    cone.inside_out,
                )?;
                c.cylinder = cone.is_cylinder_class();
                c
            };
            next.make_nurb(k)?;
            Some(Surface::from(next))
        }
        SurfaceKind::Sphere(sphere) => {
            let angle_dir = if sphere.base.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir != angle_dir || sphere.base.swap_uv || sphere.inside_out {
                return Ok(None);
            }
            let (origin, x, y) = sphere.base.position.canonical();
            let z = x.cross(y);
            let (nx, ny) = rotate_axes(x, y, z, at);
            let v_ivl = sphere.base.anal_uv_domain.v_interval();
            let eval = EvalSurface::Sphere {
                frame: EvalFrame {
                    origin: [origin.x, origin.y, origin.z],
                    x_axis: [nx.x, nx.y, nx.z],
                    y_axis: [ny.x, ny.y, ny.z],
                },
                radius: sphere.radius,
            };
            let Some((rec, dom)) = form::surface(
                &eval,
                [
                    [0.0, TAU],
                    [v_ivl.min().to_radians(), v_ivl.max().to_radians()],
                ],
            ) else {
                return Ok(None);
            };
            let built = face_surface(k, &eval, Some(&rec), dom, &[])?;
            Some(built.surface)
        }
        SurfaceKind::Torus(torus) => {
            let sweep_dir = if torus.base.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            let (origin, x, y) = torus.base.position.canonical();
            let z = x.cross(y);
            let opts = TorusOptions {
                swap_uv: torus.base.swap_uv,
                inside_out: torus.inside_out,
                circle_nurb: None,
            };
            let next = if dir == sweep_dir {
                let (nx, ny) = rotate_axes(x, y, z, at);
                let v_ivl = torus.base.anal_uv_domain.v_interval();
                let anal = Extent2d::from_bounds(0.0, v_ivl.min(), 360.0, v_ivl.max());
                Torus::create_canonical(
                    k,
                    &Axis2Placement::new(origin, nx, ny),
                    torus.major_radius,
                    torus.minor_radius,
                    opts,
                    Some(&anal),
                )?
            } else {
                let start_deg = at.to_degrees().rem_euclid(360.0);
                let anal = Extent2d::from_bounds(0.0, start_deg, 360.0, start_deg + 360.0);
                Torus::create_canonical(
                    k,
                    &Axis2Placement::new(origin, x, y),
                    torus.major_radius,
                    torus.minor_radius,
                    opts,
                    Some(&anal),
                )?
            };
            Some(Surface::from(next))
        }
        SurfaceKind::BSpline(bs) => {
            let nat = surface.natural_uv_domain_with_nurb(k)?;
            if !surface.is_closed(k, &nat, dir, None, false)?.0 {
                return Ok(None);
            }
            let ivl = if dir == SurfParamType::U {
                nat.u_interval()
            } else {
                nat.v_interval()
            };
            let (a, b_dom) = (ivl.min(), ivl.max());
            let period = b_dom - a;
            if !(period > 0.0 && period.is_finite()) {
                return Ok(None);
            }
            let split_p = a + (at - a).rem_euclid(period);
            if (split_p - a).abs() <= 1e-6 * period || (b_dom - split_p).abs() <= 1e-6 * period {
                return Ok(None);
            }
            let (mut left, mut right) = bs.split_at(split_p, dir)?;
            let mut joined = right.join_surface(&mut left, dir, EFF_ZERO)?;
            joined.reparameterize(&nat)?;
            let candidate = Surface::from(joined);
            let u_ivl = nat.u_interval();
            let v_ivl = nat.v_interval();
            let shift = split_p - a;
            for iu in 0..=4 {
                let u = u_ivl.min() + u_ivl.length() * (f64::from(iu) / 4.0);
                for iv in 0..=2 {
                    let v = v_ivl.min() + v_ivl.length() * (f64::from(iv) / 2.0);
                    let uv_old = Point2::new(u, v);
                    let uv_new = if dir == SurfParamType::U {
                        Point2::new(a + (u - a - shift).rem_euclid(period), v)
                    } else {
                        Point2::new(u, a + (v - a - shift).rem_euclid(period))
                    };
                    let (Some(p_old), Some(p_new)) = (
                        surface.evaluate_point_written(k, uv_old)?,
                        candidate.evaluate_point_written(k, uv_new)?,
                    ) else {
                        return Ok(None);
                    };
                    if p_old.distance(p_new) > EFF_ZERO * 1000.0 * (1.0 + p_old.max_dimension()) {
                        return Ok(None);
                    }
                }
            }
            Some(candidate)
        }
        _ => None,
    };
    Ok(rebuilt)
}

fn wrap_by(x: f64, period: f64) -> f64 {
    x - (x / period).round() * period
}

fn gaps_in_period(spans: &[[f64; 2]], a: f64, b: f64) -> Vec<(f64, f64)> {
    let period = b - a;
    if !(period > 0.0 && period.is_finite()) {
        return Vec::new();
    }
    let mut on: Vec<[f64; 2]> = Vec::new();
    for &[lo, hi] in spans {
        if !(lo.is_finite() && hi.is_finite()) {
            continue;
        }
        let width = (hi - lo).max(0.0);
        if width >= period {
            return Vec::new();
        }
        let s = a + (lo.min(hi) - a).rem_euclid(period);
        let e = s + width;
        if e <= b {
            on.push([s, e]);
        } else {
            on.push([s, b]);
            on.push([a, e - period]);
        }
    }
    if on.is_empty() {
        return Vec::new();
    }
    on.sort_by(|x, y| x[0].partial_cmp(&y[0]).unwrap_or(Ordering::Equal));

    let mut merged: Vec<[f64; 2]> = Vec::new();
    for x in on {
        match merged.last_mut() {
            Some(m) if x[0] <= m[1] => m[1] = m[1].max(x[1]),
            _ => merged.push(x),
        }
    }
    let (Some(first), Some(last)) = (merged.first().copied(), merged.last().copied()) else {
        return Vec::new();
    };

    let mut gaps = Vec::new();
    let wrap_w = first[0] + period - last[1];
    if wrap_w > 1e-9 * period {
        let mid = a + (last[1] + 0.5 * wrap_w - a).rem_euclid(period);
        gaps.push((wrap_w, mid));
    }
    for w in merged.windows(2) {
        if let [x, y] = w {
            let width = y[0] - x[1];
            if width > 1e-9 * period {
                let mid = a + (x[1] + 0.5 * width - a).rem_euclid(period);
                gaps.push((width, mid));
            }
        }
    }
    gaps.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap_or(Ordering::Equal));
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{
        create_box, create_partial_cone, create_partial_cylinder, create_partial_sphere,
        create_partial_torus, create_torus,
    };
    use crate::topology::brep::p4 as brep_p4;
    use crate::topology::brep::validation::{check_brep, CheckLevel};
    use crate::topology::edge;
    use crate::topology::face::p4 as fp4;

    fn move_periodic_seam(
        k: &mut Kernel,
        b: &mut Brep,
        dir: SurfParamType,
        world_seam_angle: f64,
        tol: f64,
    ) {
        let faces: Vec<FaceId> = b.face_list().to_vec();
        edit_brep(k, b, |k, b, scope| {
            brep_p2::set_tolerance(k, b, tol, true, false)?;
            for f in faces {
                let Some(surface) = fp2::surface(b, f)?.cloned() else {
                    continue;
                };
                let rel_angle = match surface.kind() {
                    SurfaceKind::Cone(cone) if dir == SurfParamType::U && !cone.rev.swap_uv => {
                        let (_, x, _) = cone.rev.position.canonical();
                        world_seam_angle - det::atan2(x.y, x.x)
                    }
                    SurfaceKind::Sphere(sp) if dir == SurfParamType::U && !sp.base.swap_uv => {
                        let (_, x, _) = sp.base.position.canonical();
                        world_seam_angle - det::atan2(x.y, x.x)
                    }
                    SurfaceKind::Torus(tor) => {
                        let sweep = if tor.base.swap_uv {
                            SurfParamType::V
                        } else {
                            SurfParamType::U
                        };
                        if dir == sweep {
                            let (_, x, _) = tor.base.position.canonical();
                            world_seam_angle - det::atan2(x.y, x.x)
                        } else {
                            world_seam_angle
                        }
                    }
                    _ => continue,
                };
                if let Some(reframed) = reframe_analytic_to(k, b, f, &surface, dir, rel_angle)? {
                    replace_surface_and_trims(k, b, scope.env, f, reframed)?;
                }
            }
            Ok(())
        })
        .unwrap();
    }

    fn assert_heals_seam_cleanly(k: &mut Kernel, b: &mut Brep) -> SeamDefectHealed {
        let before_check = check_brep(k, b, CheckLevel::Level2).unwrap();
        assert!(
            before_check.failures().count() > 0,
            "expected pre-heal failure on test fixture"
        );
        let snap = ToleranceSnapshot::capture(b).unwrap();
        let healed = heal_seam_defects(k, b).unwrap();
        assert!(
            healed.any_changed(),
            "expected seam heal edit, refused={:?}",
            healed.refused_faces
        );
        let after_check = check_brep(k, b, CheckLevel::Level2).unwrap();
        let after_msgs: Vec<String> = after_check
            .failures()
            .map(crate::geom::assert_array::AssertReport::format_log_message)
            .collect();
        assert!(after_msgs.is_empty(), "post-heal failures: {after_msgs:?}");
        for &(f, prev) in &snap.faces {
            if let Ok(rec) = b.face(f) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(e, prev) in &snap.edges {
            if let Ok(rec) = b.edge(e) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(v, prev) in &snap.vertices {
            if let Ok(rec) = b.vertex(v) {
                assert!(rec.tolerance <= prev);
            }
        }
        healed
    }

    #[test]
    fn clean_box_needs_no_seam_healing() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let healed = heal_seam_defects(&mut k, &mut b).unwrap();
        assert!(!healed.any_changed());
        assert!(healed.refused_faces.is_empty());
        assert_eq!(
            check_brep(&mut k, &mut b, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0
        );
    }

    #[test]
    fn partial_cylinder_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 15.0, 195.0)
                .unwrap();
        move_periodic_seam(
            &mut k,
            &mut b,
            SurfParamType::U,
            15.0_f64.to_radians() - 0.0005,
            0.02,
        );
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert_eq!(healed.rotated_faces.len(), 1);
    }

    #[test]
    fn partial_cylinder_crossing_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 15.0, 135.0)
                .unwrap();
        // Put the seam directly across the interior at 75 deg (#29 crossing + #31 missing).
        move_periodic_seam(
            &mut k,
            &mut b,
            SurfParamType::U,
            75.0_f64.to_radians(),
            0.02,
        );
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert!(healed.rotated_faces.len() + healed.split_faces.len() >= 1);
    }

    #[test]
    fn partial_cone_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_cone(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            12.0,
            6.0,
            15.0,
            20.0,
            200.0,
        )
        .unwrap();
        move_periodic_seam(
            &mut k,
            &mut b,
            SurfParamType::U,
            20.0_f64.to_radians() - 0.0005,
            0.02,
        );
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert_eq!(healed.rotated_faces.len(), 1);
    }

    #[test]
    fn partial_sphere_crossing_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 25.0, 205.0).unwrap();
        move_periodic_seam(
            &mut k,
            &mut b,
            SurfParamType::U,
            75.0_f64.to_radians(),
            0.02,
        );
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert!(healed.rotated_faces.len() + healed.split_faces.len() >= 1);
    }

    #[test]
    fn partial_torus_u_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0, 30.0, 210.0)
                .unwrap();
        move_periodic_seam(
            &mut k,
            &mut b,
            SurfParamType::U,
            30.0_f64.to_radians() - 0.0004,
            0.02,
        );
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert_eq!(healed.rotated_faces.len(), 1);
    }

    #[test]
    fn partial_torus_v_near_miss_tube_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0, 30.0, 210.0)
                .unwrap();
        move_periodic_seam(&mut k, &mut b, SurfParamType::V, 0.0005, 0.02);
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert!(healed.rotated_faces.len() + healed.split_faces.len() >= 1);
    }

    #[test]
    fn full_torus_deleted_v_seam_edge_splits_cleanly() {
        let mut k = Kernel::default();
        let mut b = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
        edit_brep(&mut k, &mut b, |k, b, scope| {
            let faces: Vec<FaceId> = b.face_list().to_vec();
            let mut del_env = brep_p4::DeleteEnv::from_notify(scope.env);
            'outer: for f in faces {
                let edges = fp4::edges(b, f, None, false, None)?;
                let Some(surface) = fp2::surface(b, f)?.cloned() else {
                    continue;
                };
                let Some(v_frame) = analytic_frame(&surface, SurfParamType::V) else {
                    continue;
                };
                for e in edges {
                    if !matches!(edge::face_on_both_sides(b, e, f), Ok(true)) {
                        continue;
                    }
                    let Some(curve) = b.edge(e)?.curve.as_ref() else {
                        continue;
                    };
                    let t = b.edge(e)?.interval.mid();
                    let p = curve.evaluate_point(k, t)?;
                    if let Some((ang, _)) = v_frame.angle_and_radius(p) {
                        if ang < 1e-4 || (TAU - ang) < 1e-4 {
                            brep_p4::delete_edge(k, b, &mut del_env, e, Some(f))?;
                            break 'outer;
                        }
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        let healed = assert_heals_seam_cleanly(&mut k, &mut b);
        assert_eq!(healed.split_faces.len(), 1);
    }

    #[test]
    fn full_torus_crossing_seam_splits_cleanly() {
        let mut k = Kernel::default();
        let mut b = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
        move_periodic_seam(&mut k, &mut b, SurfParamType::U, 0.05, 0.02);
        let faces: Vec<FaceId> = b.face_list().to_vec();
        let defects: Vec<_> = faces
            .iter()
            .filter_map(|&f| inspect_face_defect(&mut k, &mut b, f).unwrap())
            .collect();
        assert!(
            defects
                .iter()
                .any(|d| d.seam.crossed != SurfParamType::Neither),
            "expected crossing seam defect on shifted full torus, got {defects:?}"
        );
        let snap = ToleranceSnapshot::capture(&b).unwrap();
        let healed = heal_seam_defects(&mut k, &mut b).unwrap();
        assert!(
            healed.refused_faces.is_empty(),
            "refused={:?}",
            healed.refused_faces
        );
        assert!(!healed.split_faces.is_empty());
        for f in b.face_list().to_vec() {
            assert!(face_is_seam_clean(&mut k, &mut b, f).unwrap());
        }
        for &(fid, prev) in &snap.faces {
            if let Ok(rec) = b.face(fid) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(eid, prev) in &snap.edges {
            if let Ok(rec) = b.edge(eid) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(vid, prev) in &snap.vertices {
            if let Ok(rec) = b.vertex(vid) {
                assert!(rec.tolerance <= prev);
            }
        }
    }

    #[test]
    fn wound_extension_refuses_a_source_off_the_quarter_grid() {
        // A two-turn wound spline whose u breaks are not unit quarters: rebuilding it on unit
        // quarters agrees with it only at the half-turn breaks 0, 2, 4, 6, 8, so the trims kept
        // as they are would map elsewhere between them.
        let rec = |breaks: &[f64]| {
            let mut u_knots = vec![breaks[0]; 3];
            for &t in &breaks[1..breaks.len() - 1] {
                u_knots.extend([t, t]);
            }
            u_knots.extend([breaks[breaks.len() - 1]; 3]);
            EvalSurface::RationalSpline {
                u_knots,
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                homogeneous: Vec::new(),
            }
        };
        let unit: Vec<f64> = (0..=9).map(f64::from).collect();
        let nonuniform = [0.0, 0.8, 2.0, 2.8, 4.0, 4.8, 6.0, 6.8, 8.0];
        let new = distinct_u_knots(&rec(&unit)).unwrap();
        let old_bad = distinct_u_knots(&rec(&nonuniform)).unwrap();
        assert_eq!(old_bad, nonuniform.to_vec());
        assert!(!breaks_on_grid(&old_bad, &new));
        let old_good = distinct_u_knots(&rec(&unit[..9])).unwrap();
        assert!(breaks_on_grid(&old_good, &new));
        // Unit quarters shifted off the grid's start are refused too.
        let shifted: Vec<f64> = (0..=8).map(|i| f64::from(i) + 0.25).collect();
        assert!(!breaks_on_grid(
            &distinct_u_knots(&rec(&shifted)).unwrap(),
            &new
        ));
    }

    #[test]
    fn non_periodic_near_closed_bspline_missing_seam_vertex_extends_cleanly() {
        use crate::curve::curve::Curve;
        use crate::curve::line::Line;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbsSrf;
        use crate::primitive::api_trim_ops::trim_surface_with_3d_curves;

        let mut k = Kernel::default();
        // Open cubic BSpline patch: pole at v=0, 0.004 mm (< 0.01 tol) U span at v=1, 0.08 mm tall.
        let mut net = Vec::with_capacity(4);
        for iu in 0..4 {
            let u = f64::from(iu) / 3.0;
            let angle = u * FRAC_PI_2;
            let mut col = Vec::with_capacity(4);
            for iv in 0..4 {
                let v = f64::from(iv) / 3.0;
                let r = 0.004 * v;
                let p = Point3::new(r * det::cos(angle), r * det::sin(angle), 0.08 * v);
                col.push(CPoint::new(p.x, p.y, p.z, 1.0));
            }
            net.push(col);
        }
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let nurb = NurbsSrf::new(net, 3, 3, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let p_mid = Point3::new(
            0.002 * det::cos(0.5 * FRAC_PI_2),
            0.002 * det::sin(0.5 * FRAC_PI_2),
            0.04,
        );
        let p_u0 = Point3::new(0.004, 0.0, 0.08);
        let p_u1 = Point3::new(0.0, 0.004, 0.08);
        let c0 = Curve::from(Line::from_points(p_u0, p_mid, 3));
        let c1 = Curve::from(Line::from_points(p_mid, p_u1, 3));
        let mut b = trim_surface_with_3d_curves(&mut k, surface, &[2], vec![c0, c1]).unwrap();
        let faces: Vec<FaceId> = b.face_list().to_vec();
        assert_eq!(faces.len(), 1);
        let f = faces[0];
        assert!(
            face_has_missing_seam_vertex(&mut k, &mut b, f).unwrap(),
            "expected missing-seam vertex sector on near-closed non-periodic BSpline"
        );
        let snap = ToleranceSnapshot::capture(&b).unwrap();
        let healed = heal_seam_defects(&mut k, &mut b).unwrap();
        assert!(
            healed.refused_faces.is_empty(),
            "refused={:?}",
            healed.refused_faces
        );
        assert_eq!(healed.extended_open_faces, vec![f]);
        assert!(healed.extended_wound_faces.is_empty());
        assert!(!face_has_missing_seam_vertex(&mut k, &mut b, f).unwrap());
        assert!(face_is_seam_clean(&mut k, &mut b, f).unwrap());
        for &(fid, prev) in &snap.faces {
            if let Ok(rec) = b.face(fid) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(eid, prev) in &snap.edges {
            if let Ok(rec) = b.edge(eid) {
                assert!(rec.tolerance <= prev);
            }
        }
        for &(vid, prev) in &snap.vertices {
            if let Ok(rec) = b.vertex(vid) {
                assert!(rec.tolerance <= prev);
            }
        }
    }
}
