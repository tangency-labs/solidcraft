//! Certified healing of periodic-surface seam defects (`SmFace::Test #36` near-miss,
//! `SmFace::Test #29` crossed, `SmFace::Test #31` missing, and `SmVertexuse::Test #5`
//! sector missing seam) without growing any vertex, edge, or face tolerance.
//!
//! For each face whose periodic surface fails a seam or vertex-sector check:
//! 1. **Partial periodic faces** (leaving a clear angular or parametric gap outside the face):
//!    rotates an analytic surface's reference frame (or tube start on a torus) or reseams a
//!    closed B-spline surface to place the seam at the middle of the widest clear gap away from
//!    all non-seam boundary edges and vertices. If no 4-quarter rotation leaves enough clearance
//!    on a partial analytic surface, rebuilds the analytic surface on an open NURBS form
//!    (`eval::form::surface_on_own_arcs`) with no seam at all.
//! 2. **Full-period faces** (wrapping a whole turn):
//!    - If an existing seam edge is slightly misaligned from the surface seam, aligns the surface
//!      frame onto the seam edge.
//!    - If a seam edge is missing or near-missed by another feature, moves the seam to the widest
//!      vertex/feature-free parameter gap (relocating an existing seam edge if needed) and splits
//!      the boundary edges and face cleanly at the new seam.
//!
//! Every candidate edit is applied to a B-rep copy first, verified against tolerance non-growth,
//! seam checks, vertex-sector checks, edge-face gaps, trim jumps, and loop nesting/disjointness,
//! and only then committed to the target B-rep.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use crate::curve::curve::{Curve, CurveKind};
use crate::error::EntityRef;
use crate::error::{ignored, Result};
use crate::eval::form;
use crate::eval::geometry::{Frame, Surface as RecordSurface};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::heal::face_props::LoopObject;
use crate::kernel::Kernel;
use crate::math::{det, EFF_ZERO};
use crate::nurbs::b_spline_curve::p3::assert_no_periodic_jump_of;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{gamma, NOW};
use crate::query::face::p2::CurveOnClassifyCache;
use crate::surface::cone::Cone;
use crate::surface::face_surface::face_surface;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::procedural_blend::BlendRef;
use crate::surface::procedural_sweep::DefinitionRef;
use crate::surface::sphere::{Sphere, SphereOptions};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::{Torus, TorusOptions};
use crate::topology::brep::p1::HealLoopHandle;
use crate::topology::brep::p2::{self as brep_p2, OldSurface};
use crate::topology::brep::p3::{brep_copy_mapped, edit_brep};
use crate::topology::brep::p4 as brep_p4;
use crate::topology::brep::validation::{check_brep_local, CheckLevel};
use crate::topology::edge::{self, edge_form, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::assert_tests as face_assert;
use crate::topology::face::p1 as fp1;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p3 as fp3;
use crate::topology::face::p4::{
    self as fp4, has_seam_problem_in_brep_cached, has_seam_problem_in_brep_mut,
    HasSeamProblemOptions,
};
use crate::topology::proto_topology::p1::CopyBrepMap;
use crate::topology::{
    vertexuse as tvu, Brep, EdgeId, EdgeuseId, FaceId, NamingScheme, VertexId, VertexuseId,
};

const OP: &str = "heal::periodic_seams";

/// Maximum number of candidate gap midpoints tried per direction on a face.
const MAX_GAP_CANDIDATES: usize = 4;

/// Minimum curve samples per non-seam edge when bounding its periodic parameter footprint.
const MIN_EDGE_SAMPLES: usize = 64;

/// How a periodic-seam defect on a face was repaired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeamHealKind {
    /// Rotated/reseamed the periodic surface away from non-seam boundary edges/vertices.
    MovedSeam,
    /// Rebuilt a partial analytic face on an open NURBS form with no periodic seam.
    OpenedAnalytic,
    /// Relocated the seam and/or split boundary edges and face to insert a clean seam edge.
    SplitAtSeam,
}

/// A face repaired by [`heal_periodic_seams`].
#[derive(Debug, Clone, PartialEq)]
pub struct HealedSeamFace {
    /// Face that was repaired (its original id on the input B-rep).
    pub face: FaceId,
    /// Periodic direction(s) repaired (`U`, `V`, or `Both`).
    pub direction: SurfParamType,
    /// Strategy used.
    pub kind: SeamHealKind,
}

/// Why a failing periodic face could not be repaired safely.
#[derive(Debug, Clone, PartialEq)]
pub enum SeamRefusal {
    /// Surface kind or procedural definition cannot be safely re-seamed.
    UnsupportedSurface,
    /// No candidate seam placement cleared all boundary edges, vertices, and checks.
    NoClearPlacement,
    /// Candidate repair failed validation or grew a local tolerance.
    ValidationFailed(String),
}

/// Summary of [`heal_periodic_seams`] edits and refusals.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PeriodicSeamHealed {
    /// Faces whose periodic seam defects were repaired.
    pub healed_faces: Vec<HealedSeamFace>,
    /// Faces newly created when splitting a full-period face at a seam: `(new_face, source_face)`.
    pub created_faces: Vec<(FaceId, FaceId)>,
    /// Faces with seam defects that could not be repaired without breaking invariants.
    pub refused_faces: Vec<(FaceId, SeamRefusal)>,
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

    /// Checks on `cand` (mapped via `map` from the B-rep `self` was captured on) that no
    /// surviving tolerance grew and no newly added entity exceeds `max_existing`.
    fn verify_mapped(
        &self,
        cand: &Brep,
        map: &CopyBrepMap<EntityRef>,
        deleted_edge: Option<EdgeId>,
    ) -> bool {
        let mut checked_faces = BTreeSet::new();
        for &(f, before) in &self.faces {
            if let Ok(Some(EntityRef::Face(cf))) = map.get_at(Some(EntityRef::Face(f))) {
                checked_faces.insert(cf);
                let Ok(rec) = cand.face(cf) else { return false };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }
        for &cf in cand.face_list() {
            if !checked_faces.contains(&cf) {
                let Ok(rec) = cand.face(cf) else { return false };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }

        let mut checked_edges = BTreeSet::new();
        for &(e, before) in &self.edges {
            if let Ok(Some(EntityRef::Edge(ce))) = map.get_at(Some(EntityRef::Edge(e))) {
                if deleted_edge == Some(ce) && cand.edge(ce).is_err() {
                    continue;
                }
                checked_edges.insert(ce);
                let Ok(rec) = cand.edge(ce) else { return false };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }
        for &ce in cand.edge_list() {
            if !checked_edges.contains(&ce) {
                let Ok(rec) = cand.edge(ce) else { return false };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }

        let mut checked_vertices = BTreeSet::new();
        for &(v, before) in &self.vertices {
            if let Ok(Some(EntityRef::Vertex(cv))) = map.get_at(Some(EntityRef::Vertex(v))) {
                checked_vertices.insert(cv);
                let Ok(rec) = cand.vertex(cv) else {
                    return false;
                };
                if rec.tolerance > before || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }
        for &cv in cand.vertex_list() {
            if !checked_vertices.contains(&cv) {
                let Ok(rec) = cand.vertex(cv) else {
                    return false;
                };
                if rec.tolerance > self.max_existing || rec.tolerance.is_nan() {
                    return false;
                }
            }
        }

        true
    }
}

/// Repairs periodic-surface seam defects on `b` (`SmFace::Test #36`, `#29`, `#31`, and
/// `SmVertexuse::Test #5`) without growing any vertex, edge, or face tolerance.
///
/// # Errors
/// Propagates cancellation and hard topology/kernel errors. Soft candidate failures are rolled
/// back and recorded in [`PeriodicSeamHealed::refused_faces`].
pub fn heal_periodic_seams(k: &mut Kernel, b: &mut Brep) -> Result<PeriodicSeamHealed> {
    let faces = b.face_list().to_vec();
    heal_seams_of(k, b, &faces, Plans::All)
}

/// Moves the seam of each of `faces` that fails a seam or vertex-sector check (as
/// [`heal_periodic_seams`] finds them) into the widest gap its boundary leaves round the turn,
/// and nothing else: the face keeps its id, its edges and its vertices, and only its surface's
/// parameterisation and its trims change ([`SeamHealKind::MovedSeam`]). A face with no such gap,
/// or whose moved seam would not pass the checks or would grow a tolerance, is left as it was
/// and listed in [`PeriodicSeamHealed::refused_faces`]. For an operation whose result names its
/// faces and edges (a boolean, #4280): a seam is the surface's parameterisation, not a feature of
/// the body, so moving it changes no point of the body.
///
/// # Errors
/// As [`heal_periodic_seams`].
pub fn move_seams_of(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<PeriodicSeamHealed> {
    heal_seams_of(k, b, faces, Plans::MoveOnly)
}

/// Moves the seam edge `seam_edge` of a plain full-period cylinder or cone face `f` to the
/// first verified rotation angle in `candidates` (radians about the surface axis) in periodic
/// direction `dir`, keeping the body's point set, entity ids and tolerances unchanged
/// (#13802, #16349).
///
/// Requires `seam_edge` to be a straight generator between two distinct degree-2 vertices
/// whose other incident edges are distinct closed coaxial circles (e.g. a cylinder or cone
/// primitive, a revolved cylinder/cone, or a cylindrical boss/hole). Rotates the surface
/// frame, both coaxial circle frames, the seam line and both end vertices in place, then
/// rebuilds UV trims on the affected faces on a candidate copy before committing atomically.
/// Returns `Ok(true)` if a candidate passed all checks and was committed, or `Ok(false)` with
/// `b` unchanged if none did.
///
/// # Errors
/// Cancellation or unported dependencies, and initial topology reads.
pub(crate) fn relocate_full_period_seam(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    seam_edge: EdgeId,
    dir: SurfParamType,
    candidates: &[f64],
) -> Result<bool> {
    use crate::curve::ellipse::Ellipse;
    use crate::curve::line::Line;
    use crate::topology::vertex;

    if candidates.is_empty() {
        return Ok(false);
    }
    let Some(surface) = b.face(f)?.surface.clone() else {
        return Ok(false);
    };
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(false);
    };
    let (_, sx, sy) = cone.rev.position.canonical();
    let sz = sx.cross(sy);

    let (Some(va), Some(vb)) = edge::start_end_vertices(b, seam_edge)? else {
        return Ok(false);
    };
    if va == vb {
        return Ok(false);
    }
    let peer_circle = |v: VertexId| -> Result<Option<(EdgeId, Ellipse)>> {
        let es = vertex::edges(b, v, None)?;
        let [e0, e1] = es.as_slice() else {
            return Ok(None);
        };
        let other = if *e0 == seam_edge {
            *e1
        } else if *e1 == seam_edge {
            *e0
        } else {
            return Ok(None);
        };
        if edge::start_end_vertices(b, other)? != (Some(v), Some(v)) {
            return Ok(None);
        }
        let Some(curve) = b.edge(other)?.curve.as_ref() else {
            return Ok(None);
        };
        let CurveKind::Ellipse(el) = curve.kind() else {
            return Ok(None);
        };
        if !el.is_circle() || (el.anal_domain.length() - 360.0).abs() > 1e-6 {
            return Ok(None);
        }
        let (_, cx, cy) = el.position.canonical();
        let cz = cx.cross(cy);
        if cz.dot(sz).abs() < 1.0 - 1e-7 {
            return Ok(None);
        }
        Ok(Some((other, el.clone())))
    };
    let (Some((ea, el_a)), Some((eb, el_b))) = (peer_circle(va)?, peer_circle(vb)?) else {
        return Ok(false);
    };
    if ea == eb {
        return Ok(false);
    }

    // Collect every face whose UV trims touch the relocated seam or either circle.
    let mut touched_orig = vec![f];
    for e in [ea, eb] {
        for adj in edge::faces(b, e, None)? {
            if !touched_orig.contains(&adj) {
                touched_orig.push(adj);
            }
        }
    }

    let tol_snap = ToleranceSnapshot::capture(b)?;
    let orig_local = capture_local_baseline(k, b, f)?;
    let orig_touched_local = {
        let (mut snap, map) = brep_copy_mapped(k, b)?;
        let mut s_faces = Vec::new();
        for &tf in &touched_orig {
            if let Some(EntityRef::Face(sf)) = map.get_at(Some(EntityRef::Face(tf)))? {
                s_faces.push(sf);
            }
        }
        let mut s_edges = Vec::new();
        for e in [seam_edge, ea, eb] {
            if let Some(EntityRef::Edge(se)) = map.get_at(Some(EntityRef::Edge(e)))? {
                s_edges.push(se);
            }
        }
        local_failure_counts(k, &mut snap, &s_faces, &s_edges)?
    };

    let rotate_circle = |k: &Kernel, el: &Ellipse, at: f64| -> Result<(Curve, Point3)> {
        let (co, cx, cy) = el.position.canonical();
        let cz = cx.cross(cy);
        let signed = if cz.dot(sz) >= 0.0 { at } else { -at };
        let (ncx, ncy) = rotate_axes(cx, cy, cz, signed);
        let new_el = Ellipse::create_canonical_circle(
            k,
            &Axis2Placement::new(co, ncx, ncy),
            el.radius_x,
            Some(&el.anal_domain),
            Some(el.inside_out),
        )?;
        let curve = Curve::from(new_el);
        let ivl = curve.natural_interval();
        let pt = curve.evaluate_point(k, ivl.min())?;
        Ok((curve, pt))
    };

    let apply_in_place = |k: &mut Kernel,
                          brep: &mut Brep,
                          face: FaceId,
                          seam: EdgeId,
                          (v_a, e_a, p_a, c_a): (VertexId, EdgeId, Point3, Curve),
                          (v_b, e_b, p_b, c_b): (VertexId, EdgeId, Point3, Curve),
                          c_seam: Curve,
                          new_surf: Surface,
                          faces_to_trim: &[FaceId]|
     -> Result<()> {
        edit_brep(k, brep, |k, brep, scope| {
            for (vid, pt) in [(v_a, p_a), (v_b, p_b)] {
                let vref = (scope.env.key_of)(EntityRef::Vertex(vid));
                let uref = |vu: VertexuseId| (scope.env.key_of)(EntityRef::Vertexuse(vu));
                vertex::set_point(
                    brep,
                    vid,
                    pt,
                    &mut *scope.env.records,
                    &mut *scope.env.attributes,
                    scope.env.context.as_deref_mut(),
                    vref,
                    &uref,
                )?;
            }
            for (eid, curve) in [(e_a, c_a), (e_b, c_b), (seam, c_seam)] {
                edge::replace_3d_curve(brep, eid, Some(curve), scope.env)?;
            }
            let this = (scope.env.key_of)(EntityRef::Face(face));
            k.with_held_trim_raise_ref(|k| {
                let prev_refit = k.caches.refit_raising_trims.replace(true);
                let res = (|| -> Result<()> {
                    brep_p2::replace_surface(
                        k,
                        brep,
                        scope.env,
                        face,
                        new_surf,
                        this,
                        OldSurface::Delete,
                        false,
                    )?;
                    for &tf in faces_to_trim {
                        // Drop stale trims on this face so they are rebuilt cleanly on the
                        // rotated surface and rotated circle curves.
                        if let Some(fu) = fp2::upward_faceuse(brep, tf)? {
                            for lu in brep.faceuse(fu)?.loopuses.clone() {
                                if matches!(
                                    brep.loopuse(lu)?.start,
                                    crate::topology::LoopuseStart::Vertexuse(_)
                                ) {
                                    continue;
                                }
                                for eu in eu1::loopuse_edgeuses(brep, lu)? {
                                    eu1::delete_uv_trim_curve(brep, eu)?;
                                }
                            }
                        }
                        fp3::create_uv_trim_curves_notified(
                            k,
                            brep,
                            tf,
                            false,
                            None,
                            Some(scope.env),
                        )?;
                    }
                    Ok(())
                })();
                k.caches.refit_raising_trims.set(prev_refit);
                res
            })
        })
    };

    for &at in candidates {
        k.check_cancelled(OP)?;
        let Some(new_surface) = reframe_surface_to(k, b, f, &surface, dir, at)? else {
            continue;
        };
        let Ok((c_a, p_a)) = rotate_circle(k, &el_a, at) else {
            continue;
        };
        let Ok((c_b, p_b)) = rotate_circle(k, &el_b, at) else {
            continue;
        };
        let Ok(seam_line) = Line::create_line_segment(3, p_a, p_b, None) else {
            continue;
        };
        let c_seam = Curve::from(seam_line);

        let (mut cand, map) = brep_copy_mapped(k, b)?;
        let (
            Some(EntityRef::Face(cf)),
            Some(EntityRef::Edge(c_seam_e)),
            Some(EntityRef::Vertex(c_va)),
            Some(EntityRef::Vertex(c_vb)),
            Some(EntityRef::Edge(c_ea)),
            Some(EntityRef::Edge(c_eb)),
        ) = (
            map.get_at(Some(EntityRef::Face(f)))?,
            map.get_at(Some(EntityRef::Edge(seam_edge)))?,
            map.get_at(Some(EntityRef::Vertex(va)))?,
            map.get_at(Some(EntityRef::Vertex(vb)))?,
            map.get_at(Some(EntityRef::Edge(ea)))?,
            map.get_at(Some(EntityRef::Edge(eb)))?,
        )
        else {
            continue;
        };
        let mut c_touched = Vec::new();
        for &tf in &touched_orig {
            if let Some(EntityRef::Face(ctf)) = map.get_at(Some(EntityRef::Face(tf)))? {
                c_touched.push(ctf);
            }
        }
        let apply_res = apply_in_place(
            k,
            &mut cand,
            cf,
            c_seam_e,
            (c_va, c_ea, p_a, c_a.clone()),
            (c_vb, c_eb, p_b, c_b.clone()),
            c_seam.clone(),
            new_surface.clone(),
            &c_touched,
        );
        match apply_res {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
        }
        if !tol_snap.verify_mapped(&cand, &map, None) {
            continue;
        }
        match verify_healed_faces(k, &mut cand, &[cf], dir, &orig_local) {
            Ok(Ok(())) => {
                // Also verify adjacent cap faces whose circular boundary edges were rotated.
                let after_touched =
                    local_failure_counts(k, &mut cand, &c_touched, &[c_seam_e, c_ea, c_eb])?;
                let touched_regressed = after_touched.iter().any(|(key, &after_n)| {
                    let before_n = orig_touched_local.get(key).copied().unwrap_or(0);
                    after_n > before_n || (key.0 == 12225 && after_n > 0)
                });
                if touched_regressed {
                    continue;
                }
                let committed = b.with_rollback(
                    |b| {
                        apply_in_place(
                            k,
                            b,
                            f,
                            seam_edge,
                            (va, ea, p_a, c_a),
                            (vb, eb, p_b, c_b),
                            c_seam,
                            new_surface,
                            &touched_orig,
                        )
                    },
                    Result::is_ok,
                );
                match committed {
                    Ok(()) => {
                        b.refresh_cached_topology();
                        return Ok(true);
                    }
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => {}
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(Err(_)) | Err(_) => {}
        }
    }
    Ok(false)
}

/// Whether edge `e` runs along a seam of face `f`'s surface: in a periodic direction of the
/// surface, every point sampled along the edge's trim on `f` lies within a hundredth of the
/// period of the seam. Only such an edge can leave the face a seam problem that
/// [`move_seams_of`] repairs (#4280); an edge that crosses the seam, as a hole's circle crosses a
/// cylinder's, leaves none of its own. This reads the trims and asks nothing of the checks, so a
/// boolean runs them only on the faces where they can find something.
///
/// # Errors
/// A face or edge that is gone; the surface's domain.
pub fn runs_along_seam(k: &Kernel, b: &Brep, e: EdgeId, f: FaceId) -> Result<bool> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for dir in [SurfParamType::U, SurfParamType::V] {
        if !surface.is_periodic(k, &domain, dir)? {
            continue;
        }
        let (p_min, p_max) = dir_bounds(&domain, dir);
        let period = (p_max - p_min).abs();
        if !(period.is_finite() && period > 0.0) {
            continue;
        }
        let near = 0.01 * period;
        for &eu in &b.edge(e)?.edgeuses {
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                continue;
            };
            let ivl = trim.natural_interval();
            let along = (0..=4).all(|s| {
                let t = ivl.min() + (ivl.max() - ivl.min()) * (f64::from(s) / 4.0);
                trim.evaluate_point(k, t).is_ok_and(|pt| {
                    let c = if dir == SurfParamType::U { pt.x } else { pt.y };
                    let d = (c - p_min).rem_euclid(period);
                    d <= near || period - d <= near
                })
            });
            if along {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Which repairs [`heal_seams_of`] may make.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plans {
    /// Every repair [`build_candidate_plans`] offers.
    All,
    /// Only a seam moved off the boundary ([`SeamHealKind::MovedSeam`]): no topology change.
    MoveOnly,
}

fn heal_seams_of(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    plans: Plans,
) -> Result<PeriodicSeamHealed> {
    let mut out = PeriodicSeamHealed::default();
    let initial_faces = faces.to_vec();
    let mut classify_cache = CurveOnClassifyCache::default();
    let mut detect_snap: Option<Brep> = None;

    for f in initial_faces {
        k.check_cancelled(OP)?;
        if b.face(f).is_err() || b.face(f)?.surface.is_none() {
            continue;
        }
        let Some(problem_dirs) =
            face_seam_problem_dirs(k, b, f, &mut classify_cache, &mut detect_snap)?
        else {
            continue;
        };
        if !can_edit_surface(b.face(f)?.surface.as_ref()) {
            out.refused_faces.push((f, SeamRefusal::UnsupportedSurface));
            continue;
        }

        detect_snap = None;
        classify_cache = CurveOnClassifyCache::default();
        match heal_face_seams(
            k,
            b,
            f,
            problem_dirs,
            plans,
            &mut classify_cache,
            &mut detect_snap,
        )? {
            Ok((kind, created)) => {
                detect_snap = None;
                classify_cache = CurveOnClassifyCache::default();
                out.healed_faces.push(HealedSeamFace {
                    face: f,
                    direction: problem_dirs,
                    kind,
                });
                for nf in created {
                    out.created_faces.push((nf, f));
                }
            }
            Err(refusal) => {
                out.refused_faces.push((f, refusal));
            }
        }
    }

    Ok(out)
}

/// Returns which periodic direction(s) of `f` have seam or vertex-sector problems, or `None` if clean.
fn face_seam_problem_dirs(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    cache: &mut CurveOnClassifyCache,
    detect_snap: &mut Option<Brep>,
) -> Result<Option<SurfParamType>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(None);
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    if !surface.is_periodic(k, &domain, SurfParamType::U)?
        && !surface.is_periodic(k, &domain, SurfParamType::V)?
    {
        return Ok(None);
    }

    let Some(check) = ignored(has_seam_problem_in_brep_cached::<HealLoopHandle>(
        k,
        b,
        f,
        HasSeamProblemOptions::default(),
        cache,
    ))?
    else {
        return Ok(None);
    };
    let mut prob_u = has_dir(check.problem.crossed, SurfParamType::U)
        || has_dir(check.problem.missing, SurfParamType::U)
        || has_dir(check.problem.near_miss, SurfParamType::U);
    let mut prob_v = has_dir(check.problem.crossed, SurfParamType::V)
        || has_dir(check.problem.missing, SurfParamType::V)
        || has_dir(check.problem.near_miss, SurfParamType::V);

    if !(prob_u && prob_v) {
        let (vu_u, vu_v) = face_vertexuses_missing_seam(k, b, f, detect_snap)?;
        prob_u |= vu_u;
        prob_v |= vu_v;
    }

    Ok(sp_opt(prob_u, prob_v))
}

fn face_vertexuses_missing_seam(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    detect_snap: &mut Option<Brep>,
) -> Result<(bool, bool)> {
    let vus = face_vertexuses(b, f)?;
    if vus.is_empty() {
        return Ok((false, false));
    }
    let snap = detect_snap.get_or_insert_with(|| b.clone_sharing_surface_caches());
    let mut points = tvu::UvPoints::default();
    let mut u = false;
    let mut v = false;
    for vu in vus {
        if let Some(m) = ignored(tvu::is_sector_missing_seam_with(
            k,
            snap,
            vu,
            true,
            &mut points,
        ))? {
            u |= m.u;
            v |= m.v;
            if u && v {
                break;
            }
        }
    }
    Ok((u, v))
}

fn face_vertexuses(b: &Brep, f: FaceId) -> Result<Vec<VertexuseId>> {
    let mut vus = Vec::new();
    let Some(fu) = fp2::upward_faceuse(b, f)? else {
        return Ok(vus);
    };
    for lu in b.faceuse(fu)?.loopuses.clone() {
        let loopuse = b.loopuse(lu)?;
        if let crate::topology::LoopuseStart::Vertexuse(Some(vu)) = loopuse.start {
            vus.push(vu);
            continue;
        }
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            if let Some(vu) = eu1::vertexuse(b, eu)? {
                vus.push(vu);
            }
        }
    }
    Ok(vus)
}

fn has_dir(sp: SurfParamType, dir: SurfParamType) -> bool {
    sp == dir || sp == SurfParamType::Both
}

const fn sp_opt(u: bool, v: bool) -> Option<SurfParamType> {
    match (u, v) {
        (true, true) => Some(SurfParamType::Both),
        (true, false) => Some(SurfParamType::U),
        (false, true) => Some(SurfParamType::V),
        (false, false) => None,
    }
}

fn can_edit_surface(surface: Option<&Surface>) -> bool {
    let Some(s) = surface else { return false };
    if let Some(def) = s.procedural_definition() {
        // Only exact analytic rounds (set-based definitions) can be safely re-framed.
        if !matches!(def, DefinitionRef::Blend(BlendRef::Exact { .. })) {
            return false;
        }
    }
    matches!(
        s.kind(),
        SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::BSpline(_)
            | SurfaceKind::SurfOfRevolution(_)
    )
}

/// Candidate action verified on a copy before applying to the target `Brep`.
#[derive(Clone)]
enum PlanStep {
    /// Replace surface with a rotated analytic or reseamed `BSpline` surface, then rebuild trims.
    ReplaceSurface(Surface),
    /// Split edges & face cleanly at the existing surface seam without rotating the surface.
    SplitAtSeam,
    /// Replace surface with a rotated/reseamed surface, rebuild trims, then split edges & face at seam.
    ReplaceAndSplit(Surface),
    /// Delete an existing misaligned/interfering seam edge, replace surface, rebuild trims, then split at seam.
    DeleteSeamReplaceAndSplit(EdgeId, Surface),
}

fn heal_face_seams(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    problem_dirs: SurfParamType,
    plans: Plans,
    cache: &mut CurveOnClassifyCache,
    detect_snap: &mut Option<Brep>,
) -> Result<std::result::Result<(SeamHealKind, Vec<FaceId>), SeamRefusal>> {
    let res = b.with_rollback(
        |b| heal_face_seams_inner(k, b, f, problem_dirs, plans, cache, detect_snap),
        |res| matches!(res, Ok(Ok(_))),
    );
    if matches!(res, Ok(Err(_))) {
        *detect_snap = None;
        *cache = CurveOnClassifyCache::default();
    }
    res
}

fn heal_face_seams_inner(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    problem_dirs: SurfParamType,
    plans: Plans,
    cache: &mut CurveOnClassifyCache,
    detect_snap: &mut Option<Brep>,
) -> Result<std::result::Result<(SeamHealKind, Vec<FaceId>), SeamRefusal>> {
    let mut dirs = Vec::new();
    if has_dir(problem_dirs, SurfParamType::U) {
        dirs.push(SurfParamType::U);
    }
    if has_dir(problem_dirs, SurfParamType::V) {
        dirs.push(SurfParamType::V);
    }

    let mut last_kind = SeamHealKind::MovedSeam;
    let mut created_faces = Vec::new();
    let mut active_faces = vec![f];

    for dir in dirs {
        let mut next_active = Vec::new();
        for &af in &active_faces {
            k.check_cancelled(OP)?;
            if b.face(af).is_err() {
                continue;
            }
            let Some(still) = face_seam_problem_dirs(k, b, af, cache, detect_snap)? else {
                next_active.push(af);
                continue;
            };
            if !has_dir(still, dir) {
                next_active.push(af);
                continue;
            }
            *detect_snap = None;
            *cache = CurveOnClassifyCache::default();
            match heal_face_direction(k, b, af, dir, plans)? {
                Ok((kind, new_faces)) => {
                    *detect_snap = None;
                    *cache = CurveOnClassifyCache::default();
                    last_kind = kind;
                    next_active.push(af);
                    for nf in new_faces {
                        created_faces.push(nf);
                        next_active.push(nf);
                    }
                }
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        active_faces = next_active;
    }

    Ok(Ok((last_kind, created_faces)))
}

fn heal_face_direction(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    dir: SurfParamType,
    allowed: Plans,
) -> Result<std::result::Result<(SeamHealKind, Vec<FaceId>), SeamRefusal>> {
    let mut plans = build_candidate_plans(k, b, f, dir)?;
    if allowed == Plans::MoveOnly {
        plans.retain(|(kind, step)| {
            *kind == SeamHealKind::MovedSeam && matches!(step, PlanStep::ReplaceSurface(_))
        });
    }
    if plans.is_empty() {
        return Ok(Err(SeamRefusal::NoClearPlacement));
    }

    let tol_snap = ToleranceSnapshot::capture(b)?;
    let orig_local = capture_local_baseline(k, b, f)?;
    let mut last_refusal = SeamRefusal::NoClearPlacement;

    for (kind, step) in plans {
        k.check_cancelled(OP)?;
        let (mut cand, map) = brep_copy_mapped(k, b)?;
        let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
            continue;
        };
        let Some(mapped_step) = map_plan_step(&step, &map)? else {
            continue;
        };
        let deleted_edge = match &mapped_step {
            PlanStep::DeleteSeamReplaceAndSplit(ce, _) => Some(*ce),
            _ => None,
        };

        let apply_res = edit_brep(k, &mut cand, |k, cand, scope| {
            apply_plan_step(k, cand, scope.env, cf, mapped_step)
        });

        let created_cand = match apply_res {
            Ok(created) => created,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                last_refusal = SeamRefusal::ValidationFailed(e.to_string());
                continue;
            }
        };

        if !tol_snap.verify_mapped(&cand, &map, deleted_edge) {
            last_refusal = SeamRefusal::ValidationFailed("tolerance would grow".into());
            continue;
        }

        let mut check_faces = vec![cf];
        check_faces.extend(created_cand);
        match verify_healed_faces(k, &mut cand, &check_faces, dir, &orig_local) {
            Ok(Ok(())) => {
                // Candidate passed all checks: apply the exact winning step to `b` atomically.
                let created = b.with_rollback(
                    |b| {
                        edit_brep(k, b, |k, b, scope| {
                            apply_plan_step(k, b, scope.env, f, step)
                        })
                    },
                    Result::is_ok,
                )?;
                b.refresh_cached_topology();
                return Ok(Ok((kind, created)));
            }
            Ok(Err(why)) => {
                last_refusal = SeamRefusal::ValidationFailed(why);
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                last_refusal = SeamRefusal::ValidationFailed(e.to_string());
            }
        }
    }

    Ok(Err(last_refusal))
}

fn map_plan_step(step: &PlanStep, map: &CopyBrepMap<EntityRef>) -> Result<Option<PlanStep>> {
    Ok(match step {
        PlanStep::ReplaceSurface(s) => Some(PlanStep::ReplaceSurface(s.clone())),
        PlanStep::SplitAtSeam => Some(PlanStep::SplitAtSeam),
        PlanStep::ReplaceAndSplit(s) => Some(PlanStep::ReplaceAndSplit(s.clone())),
        PlanStep::DeleteSeamReplaceAndSplit(e, s) => {
            let Some(EntityRef::Edge(ce)) = map.get_at(Some(EntityRef::Edge(*e)))? else {
                return Ok(None);
            };
            Some(PlanStep::DeleteSeamReplaceAndSplit(ce, s.clone()))
        }
    })
}

fn apply_plan_step(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    step: PlanStep,
) -> Result<Vec<FaceId>> {
    match step {
        PlanStep::ReplaceSurface(new_surface) => {
            replace_surface_and_trims(k, b, env, f, new_surface)?;
            Ok(Vec::new())
        }
        PlanStep::SplitAtSeam => split_face_cleanly(k, b, env, f),
        PlanStep::ReplaceAndSplit(new_surface) => {
            replace_surface_and_trims(k, b, env, f, new_surface)?;
            split_face_cleanly(k, b, env, f)
        }
        PlanStep::DeleteSeamReplaceAndSplit(seam_edge, new_surface) => {
            let mut del_env = brep_p4::DeleteEnv::from_notify(env);
            brep_p4::delete_edge(k, b, &mut del_env, seam_edge, Some(f))?;
            replace_surface_and_trims(k, b, env, f, new_surface)?;
            split_face_cleanly(k, b, env, f)
        }
    }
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
            for &e in &split.edges {
                fp1::store_imported_seam_curve(k, b, e, &mut *env)?;
            }
            if face_missing_any_trim(b, f)? {
                fp3::create_uv_trim_curves_notified(k, b, f, false, None, Some(&mut *env))?;
            }
            for &nf in &split.faces {
                if b.face(nf).is_ok() && face_missing_any_trim(b, nf)? {
                    fp3::create_uv_trim_curves_notified(k, b, nf, false, None, Some(&mut *env))?;
                }
            }
            Ok(split.faces)
        })();
        k.caches.refit_raising_trims.set(prev_refit);
        res
    })
}

fn face_missing_any_trim(b: &Brep, f: FaceId) -> Result<bool> {
    let Some(fu) = fp2::upward_faceuse(b, f)? else {
        return Ok(false);
    };
    for lu in &b.faceuse(fu)?.loopuses {
        if matches!(
            b.loopuse(*lu)?.start,
            crate::topology::LoopuseStart::Vertexuse(_)
        ) {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(b, *lu)? {
            if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

type FailureKey = (i64, u64, u64);

fn local_failure_counts(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    edges: &[EdgeId],
) -> Result<BTreeMap<FailureKey, usize>> {
    if b.naming() == NamingScheme::Unknown {
        return Ok(BTreeMap::new());
    }
    let check = check_brep_local(k, b, CheckLevel::Level2, faces, edges)?;
    let mut counts = BTreeMap::new();
    for r in check.failures() {
        *counts
            .entry((r.reporting_type, r.list_index, r.test_index))
            .or_insert(0) += 1;
    }
    Ok(counts)
}

fn capture_local_baseline(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
) -> Result<BTreeMap<FailureKey, usize>> {
    let (mut snap, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(sf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(BTreeMap::new());
    };
    let edges = fp4::edges(&snap, sf, None, false, None)?;
    local_failure_counts(k, &mut snap, &[sf], &edges)
}

fn verify_healed_faces(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    repaired_dir: SurfParamType,
    orig_local: &BTreeMap<FailureKey, usize>,
) -> Result<std::result::Result<(), String>> {
    let mut checked_edges = BTreeSet::new();
    let mut local_edges = Vec::new();
    for &f in faces {
        if b.face(f).is_err() {
            return Ok(Err("healed face disappeared".into()));
        }
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(Err("healed face has no surface".into()));
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let closed_u = surface
            .is_closed(k, &domain, SurfParamType::U, None, false)?
            .0;
        let closed_v = surface
            .is_closed(k, &domain, SurfParamType::V, None, false)?
            .0;

        let check = has_seam_problem_in_brep_mut::<HealLoopHandle>(
            k,
            b,
            f,
            HasSeamProblemOptions::default(),
        )?;
        if has_dir(check.problem.crossed, repaired_dir)
            || has_dir(check.problem.missing, repaired_dir)
            || has_dir(check.problem.near_miss, repaired_dir)
        {
            return Ok(Err(format!(
                "seam problem remains in {repaired_dir:?}: {:?}",
                check.problem
            )));
        }

        let mut points = tvu::UvPoints::default();
        for vu in face_vertexuses(b, f)? {
            let m = tvu::is_sector_missing_seam_with(k, b, vu, true, &mut points)?;
            if (repaired_dir == SurfParamType::U && m.u)
                || (repaired_dir == SurfParamType::V && m.v)
            {
                return Ok(Err("vertexuse sector still missing seam".into()));
            }
        }

        if let Some(fu) = fp2::upward_faceuse(b, f)? {
            for lu in b.faceuse(fu)?.loopuses.clone() {
                if matches!(
                    b.loopuse(lu)?.start,
                    crate::topology::LoopuseStart::Vertexuse(_)
                ) {
                    continue;
                }
                for eu in eu1::loopuse_edgeuses(b, lu)? {
                    let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                        return Ok(Err("edgeuse missing UV trim curve".into()));
                    };
                    if !assert_no_periodic_jump_of(trim, closed_u, closed_v, &domain)? {
                        return Ok(Err("UV trim curve jumps across periodic boundary".into()));
                    }
                    if !trim_hull_within_domain(trim, &domain, closed_u, closed_v)? {
                        return Ok(Err("UV trim curve leaves surface domain".into()));
                    }
                    if let Some(e) = eu1::edge(b, eu)? {
                        if checked_edges.insert(e) {
                            local_edges.push(e);
                            let (ok, gap) = edge_form::assert_test_edge13(k, b, e)?;
                            if !ok {
                                return Ok(Err(format!("edge {e:?} off surface by {gap:e} mm")));
                            }
                        }
                    }
                }
            }
        }

        if !fp4::assert_test_face37(k, b, f)? {
            return Ok(Err("face inner loops fail nesting check".into()));
        }
        if !face_assert::assert_test_face38(k, b, f)? {
            return Ok(Err("face loops intersect in UV".into()));
        }
        if !face_assert::assert_test_face32(b, f)? {
            return Ok(Err("face has coincident vertices".into()));
        }
        if !face_assert::assert_test_face33(k, b, f)? {
            return Ok(Err("face has coincident edges".into()));
        }
    }

    let after_local = local_failure_counts(k, b, faces, &local_edges)?;
    for (key, after_n) in after_local {
        let before_n = orig_local.get(&key).copied().unwrap_or(0);
        // Never allow any new failure class or loop UV-gap regression (`reporting_type == 12225`).
        if after_n > before_n || (key.0 == 12225 && after_n > 0) {
            return Ok(Err(format!(
                "local check regression on {key:?}: before={before_n}, after={after_n}"
            )));
        }
    }

    Ok(Ok(()))
}

fn trim_hull_within_domain(
    trim: &Curve,
    domain: &Extent2d,
    closed_u: bool,
    closed_v: bool,
) -> Result<bool> {
    if closed_u && closed_v {
        return Ok(true);
    }
    let base = match trim.kind() {
        CurveKind::BSpline(c) => std::borrow::Cow::Borrowed(c),
        CurveKind::Line(c) => c.base_with_nurb()?,
        CurveKind::Ellipse(c) => std::borrow::Cow::Borrowed(c.base()),
        CurveKind::Parabola(c) => std::borrow::Cow::Borrowed(c.base()),
        CurveKind::Hyperbola(c) => std::borrow::Cow::Borrowed(c.base()),
        _ => return Ok(false),
    };
    if base.dim() != 2 {
        return Ok(false);
    }
    let cpts = base.nurb_ref()?.cpts();
    if cpts.is_empty() {
        return Ok(false);
    }
    let u_ivl = domain.u_interval();
    let v_ivl = domain.v_interval();
    let (u_min, u_max) = (u_ivl.min(), u_ivl.max());
    let (v_min, v_max) = (v_ivl.min(), v_ivl.max());
    let round = gamma(4);
    for p in cpts {
        if !p.x.is_finite() || !p.y.is_finite() {
            return Ok(false);
        }
        let (ux_lo, ux_hi, vy_lo, vy_hi) = if p.w == NOW {
            (p.x, p.x, p.y, p.y)
        } else {
            if !(p.w > 0.0 && p.w.is_finite()) {
                return Ok(false);
            }
            let u = p.x / p.w;
            let v = p.y / p.w;
            let eu = round * u.abs();
            let ev = round * v.abs();
            (u - eu, u + eu, v - ev, v + ev)
        };
        if !closed_u && (ux_lo < u_min || ux_hi > u_max) {
            return Ok(false);
        }
        if !closed_v && (vy_lo < v_min || vy_hi > v_max) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Builds prioritized candidate repair steps for `(f, dir)`.
fn build_candidate_plans(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    dir: SurfParamType,
) -> Result<Vec<(SeamHealKind, PlanStep)>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(Vec::new());
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    if !surface.is_periodic(k, &domain, dir)? {
        return Ok(Vec::new());
    }

    let edges = fp4::edges(b, f, None, false, None)?;
    let mut seam_edges = Vec::new();
    let mut non_seam_edges = Vec::new();
    for &e in &edges {
        if edge::face_on_both_sides(b, e, f)? {
            seam_edges.push(e);
        } else {
            non_seam_edges.push(e);
        }
    }
    let seam_in_dir = find_seam_edge_in_dir(k, b, f, surface, &seam_edges, dir, &domain)?;
    let can_reframe = can_reframe_in_dir(surface, dir)?;

    let mut out = Vec::new();

    // Case 1: An existing seam edge lies on `dir`.
    if let Some(seam_e) = seam_in_dir {
        if !can_reframe {
            return Ok(out);
        }
        // 1a. Try aligning the surface's seam parameter onto `seam_e` itself (fixes slightly
        // misaligned seam edges without changing topology).
        if let Some(p_seam) = seam_edge_param(k, b, surface, seam_e, dir, &domain)? {
            if let Some(rotated) = reframe_surface_to(k, b, f, surface, dir, p_seam)? {
                out.push((SeamHealKind::MovedSeam, PlanStep::ReplaceSurface(rotated)));
            }
        }
        // 1b. If another boundary edge/vertex near-misses `seam_e`, try deleting `seam_e`,
        // moving the seam to the widest clear gap, and splitting cleanly there.
        let (_, vertex_gaps) = boundary_gaps_both(k, b, f, surface, &non_seam_edges, dir, &domain)?;
        for (_, mid) in vertex_gaps.into_iter().take(MAX_GAP_CANDIDATES) {
            if let Some(rotated) = reframe_surface_to(k, b, f, surface, dir, mid)? {
                out.push((
                    SeamHealKind::SplitAtSeam,
                    PlanStep::DeleteSeamReplaceAndSplit(seam_e, rotated),
                ));
            }
        }
        return Ok(out);
    }

    if !can_reframe {
        // Without a reframable surface in `dir`, only splitting at the existing seam can apply.
        out.push((SeamHealKind::SplitAtSeam, PlanStep::SplitAtSeam));
        return Ok(out);
    }

    // Compute full-edge gaps (for Cases 2 & 3) and vertex/narrow-feature gaps (for Case 4)
    // in a single pass over the boundary edges and vertices.
    let (edge_gaps, split_gaps) =
        boundary_gaps_both(k, b, f, surface, &non_seam_edges, dir, &domain)?;

    // Case 2: No seam edge in `dir` — try moving the seam outside the face into the widest
    // clear gap of all non-seam edges and vertices.
    for &(_, mid) in edge_gaps.iter().take(MAX_GAP_CANDIDATES) {
        if let Some(rotated) = reframe_surface_to(k, b, f, surface, dir, mid)? {
            out.push((SeamHealKind::MovedSeam, PlanStep::ReplaceSurface(rotated)));
        }
    }

    // Case 3: For a partial analytic face where any 4-quarter periodic form still leaves a boundary
    // near the seam (e.g., > 350° sweep at coarse tolerance), rebuild on an open NURBS form with
    // `eval::form::surface_on_own_arcs` so the surface is no longer periodic in `dir`.
    if let Some((best_width, best_mid)) = edge_gaps.first().copied() {
        if let Some(open) = open_analytic_surface(k, b, f, surface, dir, best_mid, best_width)? {
            out.push((SeamHealKind::OpenedAnalytic, PlanStep::ReplaceSurface(open)));
        }
    }

    // Case 4: Full-period face missing a seam edge — try splitting at the existing seam first,
    // then rotating to the widest vertex/feature-free gap and splitting cleanly there.
    out.push((SeamHealKind::SplitAtSeam, PlanStep::SplitAtSeam));
    for (_, mid) in split_gaps.into_iter().take(MAX_GAP_CANDIDATES) {
        if let Some(rotated) = reframe_surface_to(k, b, f, surface, dir, mid)? {
            out.push((
                SeamHealKind::SplitAtSeam,
                PlanStep::ReplaceAndSplit(rotated),
            ));
        }
    }

    Ok(out)
}

fn find_seam_edge_in_dir(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    seam_edges: &[EdgeId],
    dir: SurfParamType,
    domain: &Extent2d,
) -> Result<Option<EdgeId>> {
    if seam_edges.is_empty() {
        return Ok(None);
    }
    let (p_min, p_max) = dir_bounds(domain, dir);
    for &e in seam_edges {
        let mut on_min = false;
        let mut on_max = false;
        for &eu in &b.edge(e)?.edgeuses {
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 {
                let ivl = trim.natural_interval();
                if let Ok(mid) = trim.evaluate_point(k, 0.5 * (ivl.min() + ivl.max())) {
                    let c = if dir == SurfParamType::U {
                        mid.x
                    } else {
                        mid.y
                    };
                    if (c - p_min).abs() < 1e-3 * (p_max - p_min).abs().max(1.0) {
                        on_min = true;
                    }
                    if (c - p_max).abs() < 1e-3 * (p_max - p_min).abs().max(1.0) {
                        on_max = true;
                    }
                }
            }
        }
        if on_min && on_max {
            return Ok(Some(e));
        }
    }

    // A seam edge misaligned from `[p_min, p_max]` still has both uses on `f` running along
    // the non-`dir` coordinate with nearly constant `dir` parameter.
    let other_dir = if dir == SurfParamType::U {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    if !surface.is_periodic(k, domain, other_dir)? {
        return Ok(seam_edges.first().copied());
    }

    let (o_min, o_max) = dir_bounds(domain, other_dir);
    let dir_len = (p_max - p_min).abs().max(1.0);
    let other_len = (o_max - o_min).abs().max(1.0);
    for &e in seam_edges {
        let mut dir_lo = f64::INFINITY;
        let mut dir_hi = f64::NEG_INFINITY;
        let mut other_lo = f64::INFINITY;
        let mut other_hi = f64::NEG_INFINITY;
        for &eu in &b.edge(e)?.edgeuses {
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 {
                let ivl = trim.natural_interval();
                for s in 0..=4 {
                    let t = ivl.min() + (ivl.max() - ivl.min()) * (f64::from(s) / 4.0);
                    if let Ok(pt) = trim.evaluate_point(k, t) {
                        let (c_dir, c_other) = if dir == SurfParamType::U {
                            (pt.x, pt.y)
                        } else {
                            (pt.y, pt.x)
                        };
                        dir_lo = dir_lo.min(c_dir);
                        dir_hi = dir_hi.max(c_dir);
                        other_lo = other_lo.min(c_other);
                        other_hi = other_hi.max(c_other);
                    }
                }
            }
        }
        let norm_dir_span = (dir_hi - dir_lo) / dir_len;
        let norm_other_span = (other_hi - other_lo) / other_len;
        if norm_other_span > 2.0 * norm_dir_span + 0.05 {
            return Ok(Some(e));
        }
    }

    Ok(None)
}

fn dir_bounds(domain: &Extent2d, dir: SurfParamType) -> (f64, f64) {
    if dir == SurfParamType::U {
        (domain.u_min(), domain.u_max())
    } else {
        (domain.v_min(), domain.v_max())
    }
}

/// Parameter representation for computing boundary gaps in `dir`:
/// either an analytic angle in radians `(0..TAU)` or a surface parameter in `[p_min, p_max)`.
enum ParamSpace {
    Azimuth {
        origin: Point3,
        x: Vec3,
        y: Vec3,
    },
    TorusTube {
        origin: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        major: f64,
        minor: f64,
    },
    SurfaceParam {
        p_min: f64,
        period: f64,
    },
}

impl ParamSpace {
    fn of(surface: &Surface, dir: SurfParamType, domain: &Extent2d) -> Option<Self> {
        match surface.kind() {
            SurfaceKind::Cone(c) => {
                let angle_dir = if c.rev.swap_uv {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                };
                if dir != angle_dir {
                    return None;
                }
                let (origin, x, y) = c.rev.position.canonical();
                Some(Self::Azimuth { origin, x, y })
            }
            SurfaceKind::Sphere(s) => {
                let angle_dir = if s.base.swap_uv {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                };
                if dir != angle_dir {
                    return None;
                }
                let (origin, x, y) = s.base.position.canonical();
                Some(Self::Azimuth { origin, x, y })
            }
            SurfaceKind::Torus(t) => {
                let sweep_dir = if t.base.swap_uv {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                };
                let (origin, x, y) = t.base.position.canonical();
                if dir == sweep_dir {
                    Some(Self::Azimuth { origin, x, y })
                } else {
                    Some(Self::TorusTube {
                        origin,
                        x,
                        y,
                        z: x.cross(y),
                        major: t.major_radius,
                        minor: t.minor_radius,
                    })
                }
            }
            _ => {
                let (p_min, p_max) = dir_bounds(domain, dir);
                let period = p_max - p_min;
                (period > 0.0 && period.is_finite()).then_some(Self::SurfaceParam { p_min, period })
            }
        }
    }

    fn period(&self) -> f64 {
        match self {
            Self::Azimuth { .. } | Self::TorusTube { .. } => TAU,
            Self::SurfaceParam { period, .. } => *period,
        }
    }

    fn start(&self) -> f64 {
        match self {
            Self::Azimuth { .. } | Self::TorusTube { .. } => 0.0,
            Self::SurfaceParam { p_min, .. } => *p_min,
        }
    }

    /// Projects `point` into `(param, local_pad_in_param, resolved_uv)`, or `None` at a pole/axis.
    /// For `SurfaceParam`, accepts an optional UV trim hint (verified against `point` within
    /// `reach_tol`) and falls back to `drop_point` seeded with `guess_uv` so consecutive samples
    /// along an edge converge locally instead of restarting the global solver on every point.
    #[allow(clippy::too_many_arguments)]
    fn project_point(
        &self,
        k: &Kernel,
        surface: &Surface,
        domain: &Extent2d,
        dir: SurfParamType,
        point: Point3,
        reach_tol: f64,
        trim_uv: Option<Point2>,
        guess_uv: Option<Point2>,
    ) -> Result<Option<(f64, f64, Option<Point2>)>> {
        match *self {
            Self::Azimuth { origin, x, y, .. } => {
                let d = point - origin;
                let dx = d.dot(x);
                let dy = d.dot(y);
                let r = det::hypot(dx, dy);
                if !(r > 1e-9 && r.is_finite()) {
                    return Ok(None);
                }
                let a = det::atan2(dy, dx).rem_euclid(TAU);
                let pad = (reach_tol / r).min(PI);
                Ok(Some((a, pad, None)))
            }
            Self::TorusTube {
                origin,
                x,
                y,
                z,
                major,
                minor,
            } => {
                let d = point - origin;
                let r_xy = det::hypot(d.dot(x), d.dot(y));
                let dz = d.dot(z);
                let a = det::atan2(dz, r_xy - major).rem_euclid(TAU);
                let pad = if minor > 1e-9 {
                    (reach_tol / minor).min(PI)
                } else {
                    PI
                };
                Ok(Some((a, pad, None)))
            }
            Self::SurfaceParam { .. } => {
                let uv = if let Some(hint) = trim_uv {
                    let check_tol = reach_tol.max(1e-6);
                    match surface.evaluate_point(k, hint) {
                        Ok(s_pt) if (s_pt - point).length_squared() <= check_tol * check_tol => {
                            hint
                        }
                        _ => {
                            let opts = crate::surface::surface::p5::DropPointOptions {
                                guess_uv: guess_uv.or(Some(hint)),
                                ..Default::default()
                            };
                            surface
                                .drop_point::<crate::surface::surface::p4::NoObject>(
                                    k, point, domain, &opts,
                                )?
                                .result_uv
                        }
                    }
                } else {
                    let opts = crate::surface::surface::p5::DropPointOptions {
                        guess_uv,
                        ..Default::default()
                    };
                    surface
                        .drop_point::<crate::surface::surface::p4::NoObject>(
                            k, point, domain, &opts,
                        )?
                        .result_uv
                };
                let (_, du, dv) = surface.evaluate_1st_derivatives(k, uv, true, true)?;
                let speed = if dir == SurfParamType::U {
                    du.length()
                } else {
                    dv.length()
                };
                let p = if dir == SurfParamType::U { uv.x } else { uv.y };
                let pad = if speed > 1e-9 && speed.is_finite() {
                    (reach_tol / speed).min(0.5 * self.period())
                } else {
                    0.0
                };
                Ok(Some((p, pad, Some(uv))))
            }
        }
    }
}

/// Whether `reframe_surface_to` (or `open_analytic_surface`) can ever produce a candidate for
/// `(surface, dir)`. Checking this before `boundary_gaps_both` avoids hundreds of surface point
/// drops on closed splines whose seam rows do not close bit-for-bit.
fn can_reframe_in_dir(surface: &Surface, dir: SurfParamType) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Cone(cone) => {
            let angle_dir = if cone.rev.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            Ok(dir == angle_dir)
        }
        SurfaceKind::Sphere(sphere) => {
            let angle_dir = if sphere.base.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            Ok(dir == angle_dir)
        }
        SurfaceKind::Torus(_) => Ok(true),
        SurfaceKind::BSpline(bs) => bs.closes_within(dir, 0.0),
        SurfaceKind::SurfOfRevolution(rev) => rev.base().closes_within(dir, 0.0),
        _ => Ok(false),
    }
}

/// Returns the single UV trim curve of non-seam edge `e` on face `f`, if available.
fn edge_uv_trim_on_face(b: &Brep, e: EdgeId, f: FaceId) -> Result<Option<&Curve>> {
    let mut found: Option<(&Curve, EdgeuseId)> = None;
    for &eu in &b.edge(e)?.edgeuses {
        if eu1::face(b, eu)? != Some(f) {
            continue;
        }
        if let (Some(trim), Some(holder)) = eu1::uv_trim_curve(b, eu)? {
            match found {
                Some((_, first)) if first != holder => return Ok(None),
                Some(_) => {}
                None => found = Some((trim, holder)),
            }
        }
    }
    Ok(found.map(|(trim, _)| trim))
}

fn seam_edge_param(
    k: &Kernel,
    b: &Brep,
    surface: &Surface,
    seam_e: EdgeId,
    dir: SurfParamType,
    domain: &Extent2d,
) -> Result<Option<f64>> {
    let Some(space) = ParamSpace::of(surface, dir, domain) else {
        return Ok(None);
    };
    let edge = b.edge(seam_e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(None);
    };
    let mid_t = 0.5 * (edge.interval.min() + edge.interval.max());
    let pt = curve.evaluate_point(k, mid_t)?;
    Ok(space
        .project_point(k, surface, domain, dir, pt, 0.0, None, None)?
        .map(|(p, _, _)| p))
}

/// Computes both `(all_edge_gaps, narrow_and_vertex_gaps)` in `space` sorted widest-first in a
/// single pass over `edges` and vertices of `f`.
/// - `all_edge_gaps`: excludes every edge and vertex (for moving a seam clear of a partial face).
/// - `narrow_and_vertex_gaps`: excludes vertices and narrow edges (`span < 0.25 * period`) so a
///   seam-splitting candidate can still cross full-wrap boundary edges away from vertices.
#[allow(clippy::type_complexity)]
fn boundary_gaps_both(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    edges: &[EdgeId],
    dir: SurfParamType,
    domain: &Extent2d,
) -> Result<(Vec<(f64, f64)>, Vec<(f64, f64)>)> {
    let Some(space) = ParamSpace::of(surface, dir, domain) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let period = space.period();
    let start = space.start();
    let face_tol = b.face(f)?.tolerance;
    let mut all_spans: Vec<[f64; 2]> = Vec::new();
    let mut narrow_spans: Vec<[f64; 2]> = Vec::new();
    let is_surface_param = matches!(space, ParamSpace::SurfaceParam { .. });
    let mut vertex_uvs: BTreeMap<VertexId, Point2> = BTreeMap::new();

    for &e in edges {
        let edge = b.edge(e)?;
        let Some(curve) = edge.curve.as_ref() else {
            continue;
        };
        let (v0, v1) = edge::start_end_vertices(b, e)?;
        let v_tol = [v0, v1]
            .into_iter()
            .flatten()
            .filter_map(|v| b.vertex(v).ok().map(|r| r.tolerance))
            .fold(0.0_f64, f64::max);
        let reach_tol = (face_tol + edge.tolerance.max(v_tol)).max(1e-6) * 1.1;

        let samples = curve_sample_count(curve);
        let (t0, t1) = (edge.interval.min(), edge.interval.max());
        let trim_info = if is_surface_param {
            edge_uv_trim_on_face(b, e, f)?.and_then(|trim| {
                let ivl = trim.natural_interval();
                let (u0, u1) = (ivl.min(), ivl.max());
                if !(u0.is_finite() && u1.is_finite()) {
                    return None;
                }
                let p0 = curve.evaluate_point(k, t0).ok()?;
                let uv0 = trim.evaluate_point(k, u0).ok()?;
                let uv1 = trim.evaluate_point(k, u1).ok()?;
                let s0 = surface.evaluate_point(k, Point2::new(uv0.x, uv0.y)).ok()?;
                let s1 = surface.evaluate_point(k, Point2::new(uv1.x, uv1.y)).ok()?;
                let reversed = (s1 - p0).length_squared() < (s0 - p0).length_squared();
                Some((trim, u0, u1, reversed))
            })
        } else {
            None
        };

        let mut prev: Option<f64> = None;
        let mut prev_uv: Option<Point2> = None;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut max_pad = 0.0_f64;

        for idx in 0..=samples {
            let frac = idx as f64 / samples as f64;
            let t = t0 + (t1 - t0) * frac;
            let Ok(pt) = curve.evaluate_point(k, t) else {
                continue;
            };
            let trim_uv = trim_info.as_ref().and_then(|&(trim, u0, u1, reversed)| {
                let tf = if reversed { 1.0 - frac } else { frac };
                let ut = u0 + (u1 - u0) * tf;
                let q = trim.evaluate_point(k, ut).ok()?;
                let uv = Point2::new(q.x, q.y);
                (uv.x.is_finite() && uv.y.is_finite()).then_some(uv)
            });
            let Some((p, pad, uv_out)) =
                space.project_point(k, surface, domain, dir, pt, reach_tol, trim_uv, prev_uv)?
            else {
                continue;
            };
            if let Some(uv) = uv_out {
                prev_uv = Some(uv);
                if idx == 0 {
                    if let Some(v) = v0 {
                        vertex_uvs.entry(v).or_insert(uv);
                    }
                } else if idx == samples {
                    if let Some(v) = v1 {
                        vertex_uvs.entry(v).or_insert(uv);
                    }
                }
            }
            let unwrapped = match prev {
                Some(last) => last + wrap_by(p - last, period),
                None => p,
            };
            lo = lo.min(unwrapped);
            hi = hi.max(unwrapped);
            max_pad = max_pad.max(pad);
            prev = Some(unwrapped);
        }

        if lo.is_finite() && hi.is_finite() {
            let span = hi - lo;
            let padded = [lo - max_pad, hi + max_pad];
            all_spans.push(padded);
            if span < 0.25 * period {
                narrow_spans.push(padded);
            }
        }
    }

    // Always exclude every vertex of `f` (including isolated vertex loops).
    for v in fp4::vertices(b, f, None, false, None)? {
        let v_rec = b.vertex(v)?;
        let reach_tol = (face_tol + v_rec.tolerance).max(1e-6) * 1.1;
        let guess = vertex_uvs.get(&v).copied();
        if let Some((p, pad, _)) = space.project_point(
            k,
            surface,
            domain,
            dir,
            v_rec.point,
            reach_tol,
            guess,
            guess,
        )? {
            let padded = [p - pad, p + pad];
            all_spans.push(padded);
            narrow_spans.push(padded);
        }
    }

    Ok((
        gaps_in_period(&all_spans, start, start + period),
        gaps_in_period(&narrow_spans, start, start + period),
    ))
}

fn curve_sample_count(curve: &Curve) -> usize {
    let knots = curve
        .b_spline_base()
        .and_then(|bs| bs.gw_nurb())
        .map_or(0, |n| n.knots().len());
    MIN_EDGE_SAMPLES.max(knots.saturating_mul(8))
}

fn wrap_by(x: f64, period: f64) -> f64 {
    x - (x / period).round() * period
}

/// Returns all uncovered gaps `(width, midpoint)` inside `[a, b)`, sorted widest first.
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
        if !width.is_finite() || width >= period {
            return Vec::new();
        }
        let s = a + (lo.min(hi) - a).rem_euclid(period);
        let e = s + width;
        if !(s.is_finite() && e.is_finite()) {
            return Vec::new();
        }
        if e <= b {
            on.push([s, e]);
        } else {
            on.push([s, b]);
            let wrapped_e = e - period;
            if !wrapped_e.is_finite() {
                return Vec::new();
            }
            on.push([a, wrapped_e]);
        }
    }
    if on.is_empty() {
        return Vec::new();
    }
    on.sort_by(|x, y| x[0].total_cmp(&y[0]));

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
    if !wrap_w.is_finite() {
        return Vec::new();
    }
    if wrap_w > 1e-9 * period {
        let mid = a + (last[1] + 0.5 * wrap_w - a).rem_euclid(period);
        if !mid.is_finite() {
            return Vec::new();
        }
        gaps.push((wrap_w, mid));
    }
    for w in merged.windows(2) {
        if let [x, y] = w {
            let width = y[0] - x[1];
            if !width.is_finite() {
                return Vec::new();
            }
            if width > 1e-9 * period {
                let mid = a + (x[1] + 0.5 * width - a).rem_euclid(period);
                if !mid.is_finite() {
                    return Vec::new();
                }
                gaps.push((width, mid));
            }
        }
    }
    gaps.sort_by(|x, y| y.0.total_cmp(&x.0));
    gaps
}

/// Rebuilds `surface` with its periodic seam in `dir` placed at `at` (angle in radians for
/// analytic surfaces, or parameter inside `(p_min, p_max)` for splines).
fn reframe_surface_to(
    k: &Kernel,
    _b: &Brep,
    _f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
    at: f64,
) -> Result<Option<Surface>> {
    let rebuilt = match surface.kind() {
        SurfaceKind::Cone(cone) => {
            let angle_dir = if cone.rev.swap_uv {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if dir != angle_dir {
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
            if dir != angle_dir {
                return Ok(None);
            }
            let (origin, x, y) = sphere.base.position.canonical();
            let z = x.cross(y);
            let (nx, ny) = rotate_axes(x, y, z, at);
            let v_ivl = sphere.base.anal_uv_domain.v_interval();
            let anal = Extent2d::from_bounds(0.0, v_ivl.min(), 360.0, v_ivl.max());
            let mut next = Sphere::new(
                k,
                origin,
                nx,
                ny,
                anal,
                sphere.radius,
                SphereOptions {
                    swap_uv: sphere.base.swap_uv,
                    inside_out: sphere.inside_out,
                    circle_nurb: None,
                },
            )?;
            next.make_nurb(k)?;
            Some(Surface::from(next))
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
        SurfaceKind::BSpline(bs) => reseam_bspline(k, bs, dir, at)?,
        SurfaceKind::SurfOfRevolution(rev) => {
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let (p_min, p_max) = dir_bounds(&domain, dir);
            if !(p_min < at && at < p_max) {
                return Ok(None);
            }
            let bs = rev.base();
            if !bs.closes_within(dir, 0.0)? {
                return Ok(None);
            }
            let (left, right) = surface.split_at(k, at, dir)?;
            let (SurfaceKind::BSpline(mut left), SurfaceKind::BSpline(mut right)) =
                (left.into_kind(), right.into_kind())
            else {
                return Ok(None);
            };
            let joined = right.join_surface(&mut left, dir, 0.0)?;
            Some(Surface::from(joined))
        }
        _ => None,
    };

    rebuilt
        .map(|s| surface.carry_reframed_definition(k, s))
        .transpose()
}

fn rotate_axes(x: Vec3, _y: Vec3, z: Vec3, angle: f64) -> (Vec3, Vec3) {
    let (sin, cos) = det::sin_cos(angle);
    let nx = (x * cos + z.cross(x) * sin).unitize_or_x();
    let ny = z.cross(nx).unitize_or_y();
    (nx, ny)
}

/// Reseams a closed B-spline surface at interior parameter `at` in `dir` when the seam rows
/// are bit-for-bit identical (`closes_within(dir, 0.0)`), refusing nonzero seam gaps.
fn reseam_bspline(
    k: &Kernel,
    bs: &BSplineSurface,
    dir: SurfParamType,
    at: f64,
) -> Result<Option<Surface>> {
    let dom = bs.natural_uv_domain();
    let (p_min, p_max) = dir_bounds(&dom, dir);
    let period = p_max - p_min;
    if !(period > 0.0 && period.is_finite()) {
        return Ok(None);
    }
    let at = p_min + (at - p_min).rem_euclid(period);
    if !(at > p_min + 1e-9 * period && at < p_max - 1e-9 * period) {
        return Ok(None);
    }
    if !bs.closes_within(dir, 0.0)? {
        return Ok(None);
    }
    let (mut left, mut right) = bs.split_at(at, dir)?;
    let joined = right.join_surface(&mut left, dir, 0.0)?;
    let out = Surface::from(joined);
    let _ = k;
    Ok(Some(out))
}

/// Rebuilds a partial analytic surface (`Cone`, `Sphere`, `Torus`) on an open NURBS form
/// (`eval::form::surface_on_own_arcs`) covering the unwrapped face span outside the widest gap.
fn open_analytic_surface(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    dir: SurfParamType,
    gap_mid: f64,
    gap_width: f64,
) -> Result<Option<Surface>> {
    let span = TAU - gap_width;
    if !(span > 0.0 && span < TAU * (1.0 - 1e-7)) {
        return Ok(None);
    }
    // Start right after the gap, end right before it: `[a0, a1]` spans `TAU - gap_width < TAU`.
    let a0 = (gap_mid + 0.5 * gap_width).rem_euclid(TAU);
    let a1 = a0 + span;

    let Some(support) = AnalyticSupport::of(surface) else {
        return Ok(None);
    };
    let frame_of = |p: &Axis2Placement| {
        let (o, x, y) = p.canonical();
        Frame {
            origin: [o.x, o.y, o.z],
            x_axis: [x.x, x.y, x.z],
            y_axis: [y.x, y.y, y.z],
        }
    };
    let (record_label, domain) = match (surface.kind(), support) {
        (SurfaceKind::Cone(c), AnalyticSupport::Cylinder { placement, radius }) => {
            if c.rev.swap_uv || c.inside_out || dir != SurfParamType::U {
                return Ok(None);
            }
            let v_ivl = c.rev.anal_uv_domain.v_interval();
            (
                RecordSurface::Cylinder {
                    frame: frame_of(&placement),
                    radius,
                },
                [[a0, a1], [v_ivl.min(), v_ivl.max()]],
            )
        }
        (
            SurfaceKind::Cone(c),
            AnalyticSupport::Cone {
                placement,
                base_radius,
                semi_angle_deg,
            },
        ) => {
            if c.rev.swap_uv || c.inside_out || dir != SurfParamType::U {
                return Ok(None);
            }
            let v_ivl = c.rev.anal_uv_domain.v_interval();
            (
                RecordSurface::Cone {
                    frame: frame_of(&placement),
                    radius_at_origin: base_radius,
                    half_angle: semi_angle_deg.to_radians(),
                },
                [[a0, a1], [v_ivl.min(), v_ivl.max()]],
            )
        }
        (SurfaceKind::Sphere(s), AnalyticSupport::Sphere { placement, radius }) => {
            if s.base.swap_uv || s.inside_out || dir != SurfParamType::U {
                return Ok(None);
            }
            let v_ivl = s.base.anal_uv_domain.v_interval();
            (
                RecordSurface::Sphere {
                    frame: frame_of(&placement),
                    radius,
                },
                [
                    [a0, a1],
                    [v_ivl.min().to_radians(), v_ivl.max().to_radians()],
                ],
            )
        }
        (
            SurfaceKind::Torus(t),
            AnalyticSupport::Torus {
                placement,
                major_radius,
                minor_radius,
            },
        ) => {
            if t.base.swap_uv || t.inside_out {
                return Ok(None);
            }
            let (u_dom, v_dom) = if dir == SurfParamType::U {
                let v_ivl = t.base.anal_uv_domain.v_interval();
                (
                    [a0, a1],
                    [v_ivl.min().to_radians(), v_ivl.max().to_radians()],
                )
            } else {
                let u_ivl = t.base.anal_uv_domain.u_interval();
                (
                    [u_ivl.min().to_radians(), u_ivl.max().to_radians()],
                    [a0, a1],
                )
            };
            (
                RecordSurface::Torus {
                    frame: frame_of(&placement),
                    major_radius,
                    minor_radius,
                    tube_start: 0.0,
                },
                [u_dom, v_dom],
            )
        }
        _ => return Ok(None),
    };

    let face_tol = b.face(f)?.tolerance;
    let max_edge_tol = fp4::edges(b, f, None, false, None)?
        .into_iter()
        .filter_map(|e| b.edge(e).ok().map(|r| r.tolerance))
        .fold(face_tol, f64::max);
    let Some((form_rec, form_dom)) = form::surface_on_own_arcs(&record_label, domain, max_edge_tol)
    else {
        return Ok(None);
    };
    let built = face_surface(k, &record_label, Some(&form_rec), form_dom, &[])?;
    Ok(Some(surface.carry_reframed_definition(k, built.surface)?))
}

trait UnitizeFallback {
    fn unitize_or_x(self) -> Vec3;
    fn unitize_or_y(self) -> Vec3;
}

impl UnitizeFallback for Vec3 {
    fn unitize_or_x(self) -> Vec3 {
        let l = self.length();
        if l > EFF_ZERO && l.is_finite() {
            self * (1.0 / l)
        } else {
            Vec3::X
        }
    }

    fn unitize_or_y(self) -> Vec3 {
        let l = self.length();
        if l > EFF_ZERO && l.is_finite() {
            self * (1.0 / l)
        } else {
            Vec3::Y
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mass::integrator::properties::face_area;
    use crate::primitive::api_primitives::{
        create_box, create_cylinder, create_partial_cone, create_partial_cylinder,
        create_partial_sphere, create_partial_torus, create_torus, create_torus_surface,
    };
    use crate::primitive::api_trim_ops::trim_surface_with_3d_curves;
    use crate::topology::brep::p3::edit_brep;
    use crate::topology::brep::validation::{check_brep, CheckLevel};

    fn tolerance_snapshot(b: &Brep) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
        let f_tols = b
            .face_list()
            .iter()
            .filter_map(|&f| b.face(f).ok().map(|r| r.tolerance))
            .collect();
        let e_tols = b
            .edge_list()
            .iter()
            .filter_map(|&e| b.edge(e).ok().map(|r| r.tolerance))
            .collect();
        let v_tols = b
            .vertex_list()
            .iter()
            .filter_map(|&v| b.vertex(v).ok().map(|r| r.tolerance))
            .collect();
        (f_tols, e_tols, v_tols)
    }

    fn max_tol(tols: &(Vec<f64>, Vec<f64>, Vec<f64>)) -> f64 {
        tols.0
            .iter()
            .chain(tols.1.iter())
            .chain(tols.2.iter())
            .copied()
            .fold(0.0, f64::max)
    }

    fn assert_heals_cleanly(k: &mut Kernel, b: &mut Brep) -> PeriodicSeamHealed {
        let before = check_brep(k, b, CheckLevel::Level2).unwrap();
        let before_count = before.failures().count();
        assert!(
            before_count > 0,
            "expected failing seam check before healing"
        );
        let max_before = max_tol(&tolerance_snapshot(b));

        let healed = heal_periodic_seams(k, b).unwrap();
        assert!(
            healed.refused_faces.is_empty(),
            "unexpected refused faces: {:?}",
            healed.refused_faces
        );
        assert!(
            !healed.healed_faces.is_empty(),
            "expected at least one healed face"
        );

        let max_after = max_tol(&tolerance_snapshot(b));
        assert!(
            max_after <= max_before + EFF_ZERO,
            "tolerance grew: before={max_before}, after={max_after}"
        );

        let after = check_brep(k, b, CheckLevel::Level2).unwrap();
        let msgs: Vec<String> = after.failures().map(|r| format!("{r:?}")).collect();
        assert!(
            msgs.is_empty(),
            "expected 0 failures after heal, got: {msgs:?}"
        );
        healed
    }

    fn introduce_near_miss_seam(
        k: &mut Kernel,
        b: &mut Brep,
        dir: SurfParamType,
        angle: f64,
        tol: f64,
    ) {
        let faces: Vec<FaceId> = b.face_list().to_vec();
        edit_brep(k, b, |k, b, scope| {
            brep_p2::set_tolerance(k, b, tol, true, false)?;
            for f in faces {
                let Some(surface) = b.face(f)?.surface.clone() else {
                    continue;
                };
                if matches!(
                    surface.kind(),
                    SurfaceKind::Cone(_)
                        | SurfaceKind::Sphere(_)
                        | SurfaceKind::Torus(_)
                        | SurfaceKind::BSpline(_)
                ) {
                    if let Some(rotated) = reframe_surface_to(k, b, f, &surface, dir, angle)? {
                        replace_surface_and_trims(k, b, scope.env, f, rotated)?;
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn clean_box_needs_no_seam_healing() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let healed = heal_periodic_seams(&mut k, &mut b).unwrap();
        assert!(healed.healed_faces.is_empty());
        assert!(healed.refused_faces.is_empty());
        let report = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert_eq!(report.failures().count(), 0);
    }

    #[test]
    fn partial_cylinder_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_cylinder(&mut k, Point3::ZERO, 10.0, 20.0, 15.0, 195.0).unwrap();
        // Place seam 0.0005 rad (~0.005 mm on R=10) outside the 15 deg edge, inside tol=0.02.
        let seam_angle = 15.0_f64.to_radians() - 0.0005;
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::U, seam_angle, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn partial_cone_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b =
            create_partial_cone(&mut k, Point3::ZERO, 12.0, 6.0, 15.0, 20.0, 200.0).unwrap();
        let seam_angle = 20.0_f64.to_radians() - 0.0005;
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::U, seam_angle, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn partial_sphere_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_sphere(&mut k, Point3::ZERO, 10.0, 25.0, 205.0).unwrap();
        let seam_angle = 25.0_f64.to_radians() - 0.0005;
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::U, seam_angle, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn partial_torus_near_miss_u_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_torus(&mut k, Point3::ZERO, 20.0, 5.0, 30.0, 210.0).unwrap();
        let seam_angle = 30.0_f64.to_radians() - 0.0004;
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::U, seam_angle, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn partial_torus_v_near_miss_tube_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_torus(&mut k, Point3::ZERO, 20.0, 5.0, 30.0, 210.0).unwrap();
        // Shift V tube seam by 0.0005 rad (~0.0025 mm on r=5) off the circular end-cap vertices.
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::V, 0.0005, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert!(!healed.healed_faces.is_empty());
    }

    #[test]
    fn full_torus_deleted_v_seam_edge_heals() {
        let mut k = Kernel::default();
        let mut b = create_torus(&mut k, Point3::ZERO, 20.0, 5.0).unwrap();
        edit_brep(&mut k, &mut b, |k, b, scope| {
            let faces: Vec<FaceId> = b.face_list().to_vec();
            let mut del_env = brep_p4::DeleteEnv::from_notify(scope.env);
            'outer: for f in faces {
                let edges = fp4::edges(b, f, None, false, None)?;
                let seam_edges: Vec<EdgeId> = edges
                    .into_iter()
                    .filter(|&e| matches!(edge::face_on_both_sides(b, e, f), Ok(true)))
                    .collect();
                if let Some(surface) = b.face(f)?.surface.as_ref() {
                    let domain = surface.natural_uv_domain_with_nurb(k)?;
                    if let Some(e_v) = find_seam_edge_in_dir(
                        k,
                        b,
                        f,
                        surface,
                        &seam_edges,
                        SurfParamType::V,
                        &domain,
                    )? {
                        brep_p4::delete_edge(k, b, &mut del_env, e_v, Some(f))?;
                        break 'outer;
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn partial_bspline_cylinder_near_miss_seam_heals() {
        let mut k = Kernel::default();
        let mut b = create_partial_cylinder(&mut k, Point3::ZERO, 10.0, 20.0, 15.0, 195.0).unwrap();
        let faces: Vec<FaceId> = b.face_list().to_vec();
        edit_brep(&mut k, &mut b, |k, b, scope| {
            brep_p2::set_tolerance(k, b, 0.02, true, false)?;
            for f in faces {
                let Some(surface) = b.face(f)?.surface.clone() else {
                    continue;
                };
                if let SurfaceKind::Cone(cone) = surface.kind() {
                    let (origin, x, y) = cone.rev.position.canonical();
                    let z = x.cross(y);
                    // Put the closed B-spline seam 0.0005 rad (~0.005 mm) inside the 15 deg edge.
                    let seam_angle = 15.0_f64.to_radians() + 0.0005;
                    let (nx, ny) = rotate_axes(x, y, z, seam_angle);
                    let mut full = Cone::new_cylinder_bounded(
                        origin, nx, ny, 10.0, 0.0, 360.0, 20.0, false, false, false,
                    );
                    full.make_nurb(k)?;
                    let bs_surf = Surface::from(full.rev.base().clone());
                    replace_surface_and_trims(k, b, scope.env, f, bs_surf)?;
                }
            }
            Ok(())
        })
        .unwrap();
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn full_cylinder_misaligned_seam_edge_heals() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        // Shift seam 0.0005 rad away from its seam edge and raise face tol to 0.02.
        introduce_near_miss_seam(&mut k, &mut b, SurfParamType::U, 0.0005, 0.02);
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
    }

    #[test]
    fn full_cylinder_deleted_seam_edge_heals() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        edit_brep(&mut k, &mut b, |k, b, scope| {
            let faces: Vec<FaceId> = b.face_list().to_vec();
            let mut del_env = brep_p4::DeleteEnv::from_notify(scope.env);
            'outer: for f in faces {
                let edges = fp4::edges(b, f, None, false, None)?;
                for e in edges {
                    if edge::face_on_both_sides(b, e, f)? {
                        brep_p4::delete_edge(k, b, &mut del_env, e, Some(f))?;
                        break 'outer;
                    }
                }
            }
            Ok(())
        })
        .unwrap();
        let healed = assert_heals_cleanly(&mut k, &mut b);
        assert_eq!(healed.healed_faces.len(), 1);
        assert_eq!(healed.healed_faces[0].kind, SeamHealKind::SplitAtSeam);
    }

    #[test]
    fn relocate_full_period_cylinder_seam_by_pi() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 8.0, 71.0).unwrap();
        let mut target = None;
        for &f in b.face_list() {
            for e in fp4::edges(&b, f, None, false, None).unwrap() {
                if edge::face_on_both_sides(&b, e, f).unwrap() {
                    target = Some((f, e));
                    break;
                }
            }
        }
        let (f, e) = target.unwrap();
        let ok = relocate_full_period_seam(&mut k, &mut b, f, e, SurfParamType::U, &[PI]).unwrap();
        assert!(ok, "relocate_full_period_seam returned false");
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{:?}", check.reports);
        assert_eq!(b.face_list().len(), 3);
        assert_eq!(b.edge_list().len(), 3);
        assert_eq!(b.vertex_list().len(), 2);
        // Verify seam vertex moved from (+8, 0, _) to (-8, 0, _)
        for &v in b.vertex_list() {
            let p = b.vertex(v).unwrap().point;
            assert!(
                (p.x + 8.0).abs() < 1e-12 && p.y.abs() < 1e-12,
                "vertex {p:?}"
            );
        }
    }

    #[test]
    fn relocate_full_period_frustum_seam_preserves_ids_and_attributes() {
        use crate::geom::attribute::{ids, Attribute, Behavior};
        use crate::primitive::api_primitives::create_cone;

        let mut k = Kernel::default();
        let mut b = create_cone(&mut k, Point3::ZERO, 6.0, 3.0, 12.0).unwrap();
        let mut target = None;
        for &f in b.face_list() {
            for e in fp4::edges(&b, f, None, false, None).unwrap() {
                if edge::face_on_both_sides(&b, e, f).unwrap() {
                    target = Some((f, e));
                    break;
                }
            }
        }
        let (f, e) = target.unwrap();
        let (Some(va), Some(vb)) = edge::start_end_vertices(&b, e).unwrap() else {
            panic!("frustum seam has no end vertices");
        };
        let face_attr = Attribute::long(ids::USER_1, 101, Behavior::Copy);
        let edge_attr = Attribute::long(ids::USER_1 + 1, 202, Behavior::Copy);
        b.add_attribute(EntityRef::Face(f), face_attr).unwrap();
        b.add_attribute(EntityRef::Edge(e), edge_attr).unwrap();

        let ok = relocate_full_period_seam(&mut k, &mut b, f, e, SurfParamType::U, &[PI]).unwrap();
        assert!(ok, "relocate_full_period_seam returned false on frustum");
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{:?}", check.reports);
        assert_eq!(b.face_list().len(), 3);
        assert_eq!(b.edge_list().len(), 3);
        assert_eq!(b.vertex_list().len(), 2);
        assert_eq!(
            edge::start_end_vertices(&b, e).unwrap(),
            (Some(va), Some(vb))
        );
        assert_eq!(b.entity_attributes(EntityRef::Face(f)).len(), 1);
        assert_eq!(b.entity_attributes(EntityRef::Edge(e)).len(), 1);
        let pa = b.vertex(va).unwrap().point;
        let pb = b.vertex(vb).unwrap().point;
        assert!(pa.x < 0.0 && pa.y.abs() < 1e-12, "va {pa:?}");
        assert!(pb.x < 0.0 && pb.y.abs() < 1e-12, "vb {pb:?}");
    }

    #[test]
    fn gaps_in_period_handles_wrap_around_and_multiple_intervals() {
        let gaps = gaps_in_period(&[[6.0, 6.4], [1.0, 2.0]], 0.0, TAU);
        assert!(!gaps.is_empty());
        // Widest gap is [2.0, 6.0], width 4.0, mid 4.0.
        assert!((gaps[0].0 - 4.0).abs() < 1e-12);
        assert!((gaps[0].1 - 4.0).abs() < 1e-12);
        // Second gap is [0.4..1.0] (since 6.4 mod TAU ~= 0.1168), width ~ 0.8832.
        assert_eq!(gaps.len(), 2);
    }

    #[test]
    fn reseam_bspline_preserves_cylinder_geometry() {
        let k = Kernel::default();
        let cyl = Cone::new_cylinder_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        );
        let mut cyl = cyl;
        cyl.make_nurb(&k).unwrap();
        let bs = cyl.rev.base().clone();
        let reseamed = reseam_bspline(&k, &bs, SurfParamType::U, 2.0)
            .unwrap()
            .unwrap();
        let dom = reseamed.natural_uv_domain_with_nurb(&k).unwrap();
        assert!(
            reseamed
                .is_closed(&k, &dom, SurfParamType::U, None, false)
                .unwrap()
                .0
        );
        let pt = reseamed
            .evaluate_point(&k, dom.evaluate(0.25, 0.5))
            .unwrap();
        assert!((det::hypot(pt.x, pt.y) - 5.0).abs() < 1e-10);
        assert!((pt.z - 5.0).abs() < 1e-10);
    }

    #[test]
    fn rotate_axes_keeps_orthonormal_right_handed_frame() {
        let (nx, ny) = rotate_axes(Vec3::X, Vec3::Y, Vec3::Z, 1.234);
        assert!((nx.length() - 1.0).abs() < 1e-14);
        assert!((ny.length() - 1.0).abs() < 1e-14);
        assert!(nx.dot(ny).abs() < 1e-14);
        assert!((nx.cross(ny) - Vec3::Z).length() < 1e-14);
    }

    #[test]
    fn trim_hull_within_domain_rejects_spline_dipping_outside_domain() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOZ};
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;

        let mut cur = allocate_nurb_curve(2, 2, 5).unwrap();
        let cpts = cur.cpts_mut();
        cpts[0] = CPoint::new(0.5, 0.5, NOZ, NOW);
        cpts[1] = CPoint::new(0.05, 0.5, NOZ, NOW);
        cpts[2] = CPoint::new(2.0, 0.5, NOZ, NOW);
        cur.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let trim = Curve::from(BSplineCurve::from_nurb(cur, 2, false));
        let dom = Extent2d::from_bounds(0.2, 0.0, 3.0, 1.0);
        assert!(!trim_hull_within_domain(&trim, &dom, false, false).unwrap());
        assert!(trim_hull_within_domain(&trim, &dom, true, false).unwrap());
    }

    #[test]
    fn reseam_bspline_refuses_non_identical_seam_rows() {
        let k = Kernel::default();
        let mut cyl = Cone::new_cylinder_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        );
        cyl.make_nurb(&k).unwrap();
        let mut bs = cyl.rev.base().clone();
        bs.make_nurb().unwrap();
        if let Ok(nurb) = bs.get_or_create_gw_nurb() {
            let n = nurb.n();
            if let Ok(pt) = nurb.cpt_mut(n, 0) {
                pt.x += 1e-6;
            }
        }
        assert!(reseam_bspline(&k, &bs, SurfParamType::U, 2.0)
            .unwrap()
            .is_none());
    }

    #[test]
    fn carry_reframed_definition_drops_uncertified_round_after_reseam() {
        use crate::blend::fillet_exact::class::ClassInputs;
        use crate::geom::vector2d::Point2;
        use crate::math::Vec2;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
        use crate::surface::procedural_blend::exact::ExactRound;

        let k = Kernel::default();
        let p_dom = Extent2d::from_points(Point2::new(-2.0, -2.0), Point2::new(2.0, 2.0));
        let make_plane = |origin, along| {
            let mut plane = Plane::new(origin, along, Vec3::Z, Vec2::new(1.0, 1.0), &p_dom);
            plane.make_nurb().unwrap();
            Surface::from(plane)
        };
        let ray = Vec3::new(0.6, 0.8, 0.0);
        let s0 = make_plane(Vec3::ZERO, Vec3::X);
        let s1 = make_plane(Vec3::ZERO, ray);
        let wedge = det::acos(0.6);
        let d0 = 1.0;
        let d1 = 0.25;
        let centre = Point3::new(d0, (d1 - d0 * ray.x) / ray.y, 0.0);
        let foot1 = ray * d1;
        let size = ChamferDefinition::new(ChamferSize::Distances([d0, d1]), wedge).unwrap();
        let inputs = ClassInputs {
            uv: [Point2::new(d0, 0.0), Point2::new(d1, 0.0)],
            offsets: [-centre.y, (centre - foot1).dot(ray.cross(Vec3::Z))],
            centre,
            tol: 1e-8,
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        let def = ExactRound::chord(&k, [&s0, &s1], size, None, inputs).unwrap();

        let mut cyl = Cone::new_cylinder_bounded(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            5.0,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        );
        cyl.make_nurb(&k).unwrap();
        let bs = cyl.rev.base().clone();
        let reseamed = reseam_bspline(&k, &bs, SurfParamType::U, 2.0)
            .unwrap()
            .unwrap();
        let mut orig = Surface::from(bs);
        orig.set_exact_round(Some(def));
        let carried = orig.carry_reframed_definition(&k, reseamed).unwrap();
        assert!(carried.procedural_definition().is_none());
    }

    /// Half a torus (R 20, r 5) whose U and V seam edges both lie just off its surface's seams,
    /// on a B-spline whose tube ends `gap` mm past its start; its torus face.
    fn torus_with_a_tube_gap(k: &mut Kernel, gap: f64) -> (Brep, FaceId) {
        let mut torus = create_partial_torus(k, Point3::ZERO, 20.0, 5.0, 30.0, 210.0).unwrap();
        // Shift U seam to 30 deg - 0.0004 rad so U needs healing, and shift V tube seam by
        // 0.0005 rad too so both U and V need seam repair.
        introduce_near_miss_seam(
            k,
            &mut torus,
            SurfParamType::U,
            30.0_f64.to_radians() - 0.0004,
            0.02,
        );
        introduce_near_miss_seam(k, &mut torus, SurfParamType::V, 0.0005, 0.02);
        // Replace the torus surface with a BSpline whose V seam rows differ by `gap` (V still
        // flags as periodic, but an exact V reseam refuses it), keeping U exact.
        let tf = torus
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    torus.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Torus(_))
                )
            })
            .unwrap();
        let surf = torus.face(tf).unwrap().surface.clone().unwrap();
        let SurfaceKind::Torus(mut tor) = surf.into_kind() else {
            panic!("expected torus");
        };
        tor.make_nurb(k).unwrap();
        let mut bs = tor.base.base().clone();
        bs.make_nurb().unwrap();
        if let Ok(nurb) = bs.get_or_create_gw_nurb() {
            let m = nurb.m();
            for i in 0..=nurb.n() {
                if let Ok(pt) = nurb.cpt_mut(i, m) {
                    pt.z += gap;
                }
            }
        }
        assert!(bs.closes_within(SurfParamType::U, 0.0).unwrap());
        assert_eq!(bs.closes_within(SurfParamType::V, 0.0).unwrap(), gap == 0.0);
        edit_brep(k, &mut torus, |k, b, scope| {
            replace_surface_and_trims(k, b, scope.env, tf, Surface::from(bs))
        })
        .unwrap();
        assert_eq!(
            face_seam_problem_dirs(
                k,
                &torus,
                tf,
                &mut CurveOnClassifyCache::default(),
                &mut None,
            )
            .unwrap(),
            Some(SurfParamType::Both)
        );
        (torus, tf)
    }

    /// A tube that ends a rounding error past its start is healed as the exactly closed one is.
    /// The check read that gap as a step of the control net turning back, so each split of the
    /// face counted as one more failure and the repair was refused. The faces are valid and
    /// have the half torus's area, 2 pi^2 R r, less the 0.0022 mm^2 the repair of the closed
    /// tube loses too.
    #[test]
    fn a_tube_a_rounding_error_from_closed_heals_as_a_closed_one() {
        let exact = 2.0 * PI * PI * 20.0 * 5.0;
        let mut closed = None;
        for gap in [0.0, 1e-11, -1e-11, 1e-9] {
            let mut k = Kernel::default();
            let (mut torus, tf) = torus_with_a_tube_gap(&mut k, gap);
            let healed = heal_periodic_seams(&mut k, &mut torus).unwrap();
            assert!(healed.refused_faces.is_empty(), "{gap:e}: {healed:?}");
            assert_eq!(healed.healed_faces.len(), 1, "{gap:e}: {healed:?}");
            assert_eq!(healed.created_faces.len(), 3, "{gap:e}: {healed:?}");
            let (faces, edges) = (torus.face_list().to_vec(), torus.edge_list().to_vec());
            let check =
                check_brep_local(&mut k, &mut torus, CheckLevel::Level2, &faces, &edges).unwrap();
            assert_eq!(check.failures().count(), 0, "{gap:e}");
            let mut area = 0.0;
            for f in std::iter::once(tf).chain(healed.created_faces.iter().map(|c| c.0)) {
                area += face_area(&k, &mut torus, f, 1e-9).unwrap();
            }
            assert!((area - exact).abs() < 0.005, "{gap:e}: {area} vs {exact}");
            let closed = *closed.get_or_insert(area);
            assert!((area - closed).abs() < 1e-6, "{gap:e}: {area} vs {closed}");
        }
    }

    /// A patch of a torus (R 20, r 5) with a side 0.015 mm inside each seam of its B-spline
    /// surface, under the 0.02 mm tolerance of its edges, so both seams need repair; its tube
    /// ends 1e-11 mm past its start. The U seam can be moved off the patch. The V seam cannot,
    /// as its rows do not close exactly, and no side crosses it, so there is nothing to split.
    fn torus_patch_beside_both_seams(k: &mut Kernel) -> (Brep, FaceId) {
        let mut torus = create_torus_surface(k, Point3::ZERO, 20.0, 5.0).unwrap();
        torus.make_nurb(k).unwrap();
        let mut bs = torus.base.base().clone();
        bs.make_nurb().unwrap();
        let nurb = bs.get_or_create_gw_nurb().unwrap();
        let m = nurb.m();
        for i in 0..=nurb.n() {
            nurb.cpt_mut(i, m).unwrap().z += 1e-11;
        }
        let surface = Surface::from(bs);
        let d = surface.natural_uv_domain_with_nurb(k).unwrap();
        // The turn is four quadratic quarters, each with the speed sqrt(2) r at its ends.
        let inside = |radius: f64| 0.015 / (4.0 * std::f64::consts::SQRT_2 * radius);
        let (u_len, v_len) = (d.max.x - d.min.x, d.max.y - d.min.y);
        let part = Extent2d {
            min: Point2::new(
                d.min.x + inside(25.0) * u_len,
                d.min.y + inside(5.0) * v_len,
            ),
            max: Point2::new(d.min.x + 0.4 * u_len, d.min.y + 0.3 * v_len),
        };
        let side = |dir, at, back| {
            let mut c = surface
                .create_iso_parametric_curve(k, dir, at, 0.0, Some(&part), false)
                .unwrap()
                .curve;
            if back {
                let ivl = c.natural_interval();
                c.reverse_parameterization(k, &ivl).unwrap();
            }
            c
        };
        let sides = vec![
            side(SurfParamType::V, part.min.y, false),
            side(SurfParamType::U, part.max.x, false),
            side(SurfParamType::V, part.max.y, true),
            side(SurfParamType::U, part.min.x, true),
        ];
        let mut b = trim_surface_with_3d_curves(k, surface, &[4], sides).unwrap();
        edit_brep(k, &mut b, |k, b, _| {
            brep_p2::set_tolerance(k, b, 0.02, true, false)
        })
        .unwrap();
        let f = b.face_list()[0];
        (b, f)
    }

    fn problem_dirs(k: &Kernel, b: &Brep, f: FaceId) -> Option<SurfParamType> {
        face_seam_problem_dirs(k, b, f, &mut CurveOnClassifyCache::default(), &mut None).unwrap()
    }

    /// The patch's U seam is repaired before its V seam is refused, and nothing of the U repair
    /// is kept: the face needs both again.
    #[test]
    fn refused_v_repair_rolls_back_u_edit_and_heals_other_face() {
        let mut k = Kernel::default();
        let (patch, pf) = torus_patch_beside_both_seams(&mut k);
        assert_eq!(problem_dirs(&k, &patch, pf), Some(SurfParamType::Both));
        let (mut alone, map) = brep_copy_mapped(&mut k, &patch).unwrap();
        let Some(EntityRef::Face(af)) = map.get_at(Some(EntityRef::Face(pf))).unwrap() else {
            panic!("expected the patch's face")
        };
        let u = heal_face_direction(&mut k, &mut alone, af, SurfParamType::U, Plans::All).unwrap();
        assert_eq!(u, Ok((SeamHealKind::MovedSeam, Vec::new())));
        assert_eq!(problem_dirs(&k, &alone, af), Some(SurfParamType::V));

        let mut cyl = create_partial_cylinder(
            &mut k,
            Point3::new(100.0, 0.0, 0.0),
            10.0,
            20.0,
            15.0,
            195.0,
        )
        .unwrap();
        let seam_angle = 15.0_f64.to_radians() - 0.0005;
        introduce_near_miss_seam(&mut k, &mut cyl, SurfParamType::U, seam_angle, 0.02);

        let mut combined =
            crate::boolean::api_brep::combine_disjoint_breps(&mut k, vec![patch, cyl]).unwrap();
        let faces_before = combined.face_list().len();
        let healed = heal_periodic_seams(&mut k, &mut combined).unwrap();
        assert_eq!(healed.refused_faces.len(), 1);
        assert_eq!(healed.healed_faces.len(), 1);
        let refused_face = healed.refused_faces[0].0;
        assert_eq!(
            problem_dirs(&k, &combined, refused_face),
            Some(SurfParamType::Both)
        );
        assert!(healed
            .created_faces
            .iter()
            .all(|&(_, parent)| parent != refused_face));
        assert_eq!(
            combined.face_list().len(),
            faces_before + healed.created_faces.len()
        );
    }

    #[test]
    fn gaps_in_period_handles_large_wrapped_spans_and_overflow_safely() {
        assert_eq!(gaps_in_period(&[[2.0, 8.0]], 0.0, 10.0), [(4.0, 0.0)]);

        let a = 1.3e308;
        let b = 1.65e308;
        let wrapped = [[1.25e308, 1.5e308], [1.3e308, 1.31e308]];
        assert!(gaps_in_period(&wrapped, a, b).is_empty());

        let oa = 1.0e308;
        let ob = oa + 1.0e300;
        let unrepresentable = [[-1.0e308, -1.0e308], [oa + 1.0e299, oa + 2.0e299]];
        assert!(gaps_in_period(&unrepresentable, oa, ob).is_empty());

        let with_nan = [[f64::NAN, 1.0], [1.0, 2.0], [5.0, 6.0]];
        let gaps = gaps_in_period(&with_nan, 0.0, 10.0);
        assert!(!gaps.is_empty());
        assert!(gaps.iter().all(|(w, m)| w.is_finite() && m.is_finite()));
        assert!(gaps.windows(2).all(|w| w[0].0 >= w[1].0));
    }

    #[test]
    fn gaps_in_period_preserves_main_order_for_equal_gaps() {
        let spans = [
            [0.0, 0.5235987755982988],
            [std::f64::consts::FRAC_PI_2, 2.0943951023931953],
            [PI, 3.6651914291880923],
            [4.71238898038469, 5.235987755982988],
        ];
        let gaps = gaps_in_period(&spans, -PI, PI);
        assert_eq!(gaps[0].1, -0.5235987755982991);
    }
}
