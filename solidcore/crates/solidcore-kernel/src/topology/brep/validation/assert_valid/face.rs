//! The face and face-use checks.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `SmFaceuse.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `face` | `SmFace::AssertValid` |
//! | `faceuse` | `SmFaceuse::AssertValid` |
//! | `assert_test_face34` | `sm_AssertTestFace34` |
//! | `assert_test_face39` | `sm_AssertTestFace39` |
//!
//! Deviations: `sm_AssertTestFace39` finds a vertex shared by two loops through one
//! vertex-to-loop map instead of comparing every loop pair (same result). A face's
//! surface owner is resolved to a face through the run's identities. A face without
//! surface returns [`crate::SolidError::InvalidInput`] at test 27 (upstream
//! dereferences null). `sm_AssertTestFace34` (level 2 only) compares only the edge
//! pairs a box search over the edges' curve boxes leaves possible, in the all-pairs
//! order (#431, fork `ef9041d`): the pairs it skips are those whose boxes
//! `GlobalCoincidenceChecker` itself rejects, so the result is upstream's.
//! `sm_AssertTestFace34` does not count a range that is one point at the tolerance
//! on either edge (its tight box's diagonal is shorter than the tolerance; #18212,
//! WR-18212): two edges that leave a shared vertex at an angle stay within the
//! tolerance for a short way, and when one is split there (a hook at its start makes
//! every piece holding it half closed), `GlobalCoincidenceChecker` returned a piece
//! inside that way as a range or not depending on where the splits fell, so a
//! smaller tolerance could fail the test. A piece that misses the vertex is at most
//! about 0.4 of that way (`split_in_three` cuts at 0.375 and 0.625), and the way is
//! about `tol / sin(angle)`, so this covers edges meeting at about 24 degrees or
//! more. `GlobalCoincidenceChecker` itself keeps upstream's answer: other callers
//! rely on those ranges.

use std::collections::BTreeMap;

use super::{base, class, geometry_key, seams, Cx};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result};
use crate::geom::assert_array::AssertArray;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::{Extent2d, SS_NONE};
use crate::geom::solution_array::SolutionType;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{EFF_ZERO, EFF_ZERO_DEG, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::query::face::p2::{
    classification_builds_tree, face_vertices, point_classify_indexed,
    point_classify_indexed_prepared, FaceVertexIndex, PointClassifyOptions,
};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::HealLoopHandle;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::face::p1::SeamProblem;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p4::{has_seam_problem_in_brep_mut, HasSeamProblemOptions};
use crate::topology::{vertex as tv, vertexuse as tvu, Brep, FaceId, FaceuseId};

const C: i64 = class::FACE;

/// `SM_ZONE_TOL_3D`: the tolerance of a vertex use (`SmTopology::GetTolerance`, not
/// overridden by `SmVertexuse`), its `SmTol::GetZoneTol3d`.
const VERTEXUSE_ZONE_TOL_3D: f64 = crate::geom::tol::ZONE_TOL_3D;

/// The face whose identity is `owner` (`SmSurface::GetFace()`): this face when the
/// identities agree, else the first face of the B-rep list with that identity.
fn surface_face(b: &Brep, cx: &Cx<'_>, f: FaceId) -> Result<Option<FaceId>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(owner) = surface.owner() else {
        return Ok(None);
    };
    if owner.type_code != class::FACE {
        return Ok(None);
    }
    if owner == (cx.keys)(EntityRef::Face(f)) {
        return Ok(Some(f));
    }
    Ok(b.face_list()
        .iter()
        .copied()
        .find(|&x| (cx.keys)(EntityRef::Face(x)) == owner))
}

/// Results of the read-only geometric face tests (27, 28, 32, 33, 34), computed directly on
/// `&Brep` by [`face_shape_readonly`] in either serial or parallel mode.
#[allow(clippy::struct_excessive_bools)]
pub(super) struct FaceShapeReadonly {
    ok27: bool,
    ok28: bool,
    ok32: bool,
    ok33: bool,
    ok34: bool,
    spline_checked_clean: bool,
    /// Precomputed outcomes for Face Tests #12 and #13 (`(connections, test12_ok)` per face
    /// vertex) when every vertex classified read-only on `&Brep` without creating trims.
    vertex_classify: Option<Vec<(usize, Option<bool>)>>,
}

/// Test 27: the face's surface does not degenerate to a point over its domain.
fn shape_test27(k: &Kernel, b: &Brep, f: FaceId, domain: &Extent2d, face_tol: f64) -> Result<bool> {
    let surface = super::super::required(b.face(f)?.surface.as_ref())?;
    Ok(!surface.is_degenerate_point(k, face_tol / 4.0, Some(domain))?)
}

/// Test 28: the face's surface does not degenerate to a curve over its domain.
fn shape_test28(k: &Kernel, b: &Brep, f: FaceId, domain: &Extent2d, face_tol: f64) -> Result<bool> {
    let surface = super::super::required(b.face(f)?.surface.as_ref())?;
    Ok(!surface.is_degenerate_curve(k, EFF_ZERO_DEG, Some(domain), face_tol / 4.0)?)
}

/// Evaluates the pure `&Brep` geometric tests of [`face_shape`] (tests 27, 28, 32, 33, 34).
fn face_shape_readonly(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    domain: &Extent2d,
    face_tol: f64,
    need: bool,
    need2: bool,
) -> Result<FaceShapeReadonly> {
    let ok27 = !need || shape_test27(k, b, f, domain, face_tol)?;
    let ok28 = !need || shape_test28(k, b, f, domain, face_tol)?;
    let ok32 = !need2 || seams::assert_test_face32(k, b, f)?;
    let ok33 = !need2 || seams::assert_test_face33(k, b, f)?;
    let ok34 = !need2 || assert_test_face34(k, b, f)?;
    Ok(FaceShapeReadonly {
        ok27,
        ok28,
        ok32,
        ok33,
        ok34,
        spline_checked_clean: false,
        vertex_classify: None,
    })
}

/// Evaluates Face Tests #12 and #13 (`point_classify_indexed`) read-only on `&Brep` for face `f`.
/// Returns `None` if any vertex requires mutating `b` (missing trim, global point solve, or
/// soft error falling back to 3D classification), leaving `face::face` to run its serial path.
fn face_vertex_classify_readonly(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    face_zone_tol: f64,
) -> Option<Vec<(usize, Option<bool>)>> {
    // Skip faces whose trimmed surface cache needs a mutable tree build so we don't waste
    // work before falling back to serial `point_classify_indexed`.
    if classification_builds_tree(b, f).unwrap_or(true) {
        return None;
    }
    let vertices = face_vertices(b, f, false, None).ok()?;
    let vertex_index = FaceVertexIndex::new(b, f);
    let mut out = Vec::with_capacity(vertices.len());
    for v in vertices {
        let mut connections = 0usize;
        let mut ok12 = None;
        for vu in tv::vertexuses(b, v).ok()? {
            let Some(fu) = tvu::faceuse(b, vu).ok()? else {
                continue;
            };
            if b.faceuse(fu).ok()?.face != Some(f) {
                continue;
            }
            connections += 1;
            let mut pc = PointClassification::new(face_zone_tol);
            let on_side = tvu::uv_on_singular_side(k, b, vu).ok()?;
            let uv = match on_side {
                Some(uv) => uv,
                None => tvu::compute_uv_point_read_only(k, b, vu, true).ok()??,
            };
            match point_classify_indexed_prepared(
                k,
                b,
                f,
                uv,
                &mut pc,
                PointClassifyOptions {
                    src_zone_tol_3d: VERTEXUSE_ZONE_TOL_3D,
                    do_boundary_intersections: true,
                    use_uv_classification: true,
                    ..PointClassifyOptions::default()
                },
                vertex_index.as_ref(),
            ) {
                Ok(()) => {}
                Err(crate::SolidError::PreparationRequired { .. }) => return None,
                Err(e) if e.is_unported_or_cancelled() => return None,
                Err(e) => {
                    if crate::error::ignored(Err::<(), _>(e)).is_err() {
                        return None;
                    }
                }
            }
            ok12 = Some(pc.point_class() != PointClassType::Unknown);
            break;
        }
        out.push((connections, ok12));
    }
    Some(out)
}

/// Only offset surfaces need the owning face's solve context. For a B-spline
/// the same full check can run on its evaluation copy beside the shape tests.
/// Leave any warning, failure or error to the regular walk, in report order.
fn spline_checked_clean(k: &Kernel, b: &Brep, f: FaceId, level: u8) -> bool {
    let Some(surface) = b.face(f).ok().and_then(|face| face.surface.as_ref()) else {
        return false;
    };
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
        return false;
    }
    let mut list = AssertArray::new();
    let checked = surface.clone_for_evaluation().and_then(|copy| {
        copy.assert_valid(k, Some(&mut list), level, geometry_key(20002, f.index()))
    });
    matches!(checked, Ok(true)) && list.is_empty()
}

/// Precomputes [`FaceShapeReadonly`] across dirty faces directly on `&Brep` via
/// [`crate::beside::work_beside`] without cloning the body.
pub(super) fn precompute_faces_readonly(
    k: &mut Kernel,
    b: &Brep,
    faces: &[FaceId],
    cx: &Cx<'_>,
) -> Result<BTreeMap<FaceId, Result<FaceShapeReadonly>>> {
    let (need, need2) = (cx.rep.need(0), cx.rep.need(2));
    let gate = cx.rep.test_need(0);
    let level = cx.bases().then_some(cx.rep.level);
    if !(need || need2 || gate) || faces.len() < 4 || crate::beside::declines(k) {
        return Ok(BTreeMap::new());
    }
    let mut work: Vec<(FaceId, Extent2d, f64)> = Vec::new();
    for &f in faces {
        if crate::geom::check_memo::face_clean(k, f) {
            continue;
        }
        let Ok(face_tol) = fp2::tolerance(b, f) else {
            continue;
        };
        let Ok(domain) = fp2::uv_domain(b, f) else {
            continue;
        };
        work.push((f, domain, face_tol));
    }
    super::precompute(k, &work, |wk, &(f, domain, face_tol)| {
        let mut shape = face_shape_readonly(wk, b, f, &domain, face_tol, need, need2);
        if let Ok(result) = &mut shape {
            if let Some(lv) = level {
                result.spline_checked_clean = spline_checked_clean(wk, b, f, lv);
            }
            if gate {
                result.vertex_classify = face_vertex_classify_readonly(wk, b, f, face_tol);
            }
        }
        // Prewarm the shared 3D loop-walk orientation memo (`geom::check_memo`'s `LoopWalks`) in
        // parallel for faces with multiple loops so `assert_test_face37` hits the cache serially
        // without repeating walks.
        if need {
            if let Ok(loops) = fp2::loops(b, f, false, None) {
                if loops.len() >= 2 {
                    for l in loops {
                        let _ = crate::topology::face::p3::compute_loop_orientation_3d(
                            wk, b, f, l, None,
                        );
                    }
                }
            }
        }
        (f, shape)
    })
}

/// `SmFace::AssertValid(SM_NO_WALK)`.
#[allow(clippy::too_many_lines)]
pub(super) fn face(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    f: FaceId,
    pre: Option<Result<FaceShapeReadonly>>,
) -> Result<bool> {
    let this = EntityRef::Face(f);
    let mut rtn = true;
    let stamps_before = b.write_stamps();
    // (a precomputed failure is the walk's to meet: it tests the face itself, so the failure
    // comes where a walk on one thread meets it, after tests 27 and 28 have reported)
    let mut pre = pre.filter(Result::is_ok);

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::topology(b, cx, this)?;
    }

    // not upstream: the geometric tests of a face whose neighbourhood passed them on a
    // body before are skipped ([`crate::geom::check_memo`]); the structural ones run
    let geo = !crate::geom::check_memo::face_clean(k, f);

    // locals
    let face_zone_tol = fp2::tolerance(b, f)?;
    let domain = fp2::uv_domain(b, f)?;
    let need = cx.rep.need(0);
    // SM_ASSERT_TEST_NEED(n, SM_LEVEL_0) of the gated blocks: false at SM_LEVEL_GIVEN
    // (no test requests)
    let gate = cx.rep.test_need(0);

    // Face and the objects it attaches to need to share common contexts
    rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
    let has_surface = b.face(f)?.surface.is_some();
    if let Some(surface) = b.face(f)?.surface.as_ref() {
        let natural = surface.natural_uv_domain_with_nurb(k)?;
        rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
        let ok = !need || domain.is_contained_by(&natural, EFF_ZERO);
        rtn &= cx
            .rep
            .this_value(b, C, this, 2, ok, EFF_ZERO, || UNDEF_DOUBLE)?;
        let ok = !need || (domain.x_length() > EFF_ZERO && domain.y_length() > EFF_ZERO);
        rtn &= cx
            .rep
            .this_value(b, C, this, 22, ok, EFF_ZERO, || UNDEF_DOUBLE)?;
    }

    // check 1: Face->Surface pointer is not NULL
    rtn &= cx.rep.this_bool(b, C, this, 3, !need || has_surface)?;

    // check 1: Face<->Surface back pointers
    if let (true, true, Some(surface_face)) = (has_surface, gate, surface_face(b, cx, f)?) {
        let surface_face_zone_tol = fp2::tolerance(b, surface_face)?;

        // Face->Surface->Face must be this Face
        rtn &= cx.rep.this_bool(b, C, this, 4, surface_face == f)?;

        // The face UVDomain must be contained within the Surface domain
        let surface = super::super::required(b.face(f)?.surface.as_ref())?;
        let natural = surface.natural_uv_domain_with_nurb(k)?;
        let ok = domain.is_contained_by(&natural, EFF_ZERO);
        rtn &= cx
            .rep
            .this_value(b, C, this, 23, ok, 0.0, || UNDEF_DOUBLE)?;

        // Get Face->Surface->Poles (if any)
        let singular = if geo {
            Some(surface.get_singularities(k, true, false)?)
        } else {
            None
        };

        // When the surface has singularities (poles) - they must be marked by vertices
        // or out of the model
        if let Some(singular) = singular.filter(|s| s.singular != SS_NONE) {
            // for every possible pole:[UMinPole, VMinPole, UMaxPole, VMaxPole]
            for pole in singular
                .pole_points
                .unwrap_or([crate::math::Point3::UNDEF; 4])
            {
                // when point is a pole
                if pole.is_undef() {
                    continue;
                }
                // classify the point against the Face->Brep
                let mut pc = PointClassification::new(surface_face_zone_tol);
                crate::error::ignored(point_3d_classify(
                    k,
                    b,
                    f,
                    pole,
                    surface_face_zone_tol,
                    true,
                    &mut pc,
                    Point3dClassifyOptions::default(),
                ))?;
                let class = pc.point_class();
                let ok = class != PointClassType::Face && class != PointClassType::Edge;
                rtn &= cx.rep.this_bool(b, C, this, 24, ok)?;
            }
        }
    } else if has_surface && gate {
        // The surface used by this face must have an owner
        rtn &= cx.rep.this_bool(b, C, this, 35, false)?;
    }

    // vertices classify onto this face (tests 12-13)
    if gate {
        let pre_classified = if geo && b.write_stamps() == stamps_before {
            match &mut pre {
                Some(Ok(shape)) => shape.vertex_classify.take(),
                _ => None,
            }
        } else {
            None
        };
        if let Some(classified) = pre_classified {
            for (connections, ok12) in classified {
                if let Some(ok) = ok12 {
                    rtn &= cx.rep.this_bool(b, C, this, 12, ok)?;
                }
                rtn &= cx.rep.this_bool(b, C, this, 13, connections >= 1)?;
            }
        } else {
            let vertices = face_vertices(b, f, false, None)?;
            // (#431) each classification below would list the face's vertices again
            let vertex_index = FaceVertexIndex::new(b, f);
            for v in vertices {
                let mut connections = 0;
                for vu in tv::vertexuses(b, v)? {
                    // look for those vertexuses which connect this vertex to the face
                    let Some(fu) = tvu::faceuse(b, vu)? else {
                        continue;
                    };
                    if b.faceuse(fu)?.face != Some(f) {
                        continue;
                    }
                    // count the number of times the vertex connects to this face
                    connections += 1;
                    if !geo {
                        break;
                    }
                    let mut pc = PointClassification::new(face_zone_tol);
                    // Not upstream: a vertex use whose trims meet on a singular side of the surface
                    // (a pole, an apex) is classified at its edge use's trim end, a point of the
                    // face; its foot on the surface may lie outside the face's parameter range
                    // there, where the face cannot classify it (`tvu::uv_on_singular_side`)
                    let on_side = tvu::uv_on_singular_side(k, b, vu)?;
                    // side effect: builds the UV trim curve
                    match on_side.map_or_else(|| tvu::compute_uv_point(k, b, vu, true), Ok) {
                        Ok(uv) => {
                            crate::error::ignored(point_classify_indexed(
                                k,
                                b,
                                f,
                                uv,
                                &mut pc,
                                PointClassifyOptions {
                                    src_zone_tol_3d: VERTEXUSE_ZONE_TOL_3D,
                                    do_boundary_intersections: true,
                                    use_uv_classification: true,
                                    ..PointClassifyOptions::default()
                                },
                                vertex_index.as_ref(),
                            ))?;
                        }
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {
                            let point = b.vertex(v)?.point;
                            crate::error::ignored(point_3d_classify(
                                k,
                                b,
                                f,
                                point,
                                VERTEXUSE_ZONE_TOL_3D,
                                true,
                                &mut pc,
                                Point3dClassifyOptions::default(),
                            ))?;
                        }
                    }
                    // Every face->Vertex must classify back to the face
                    let ok = pc.point_class() != PointClassType::Unknown;
                    rtn &= cx.rep.this_bool(b, C, this, 12, ok)?;
                    // need to check only one VU of each Vertex that connects to this face
                    break;
                }
                // Every Face->Vertex must connect back to the face at least once
                rtn &= cx.rep.this_bool(b, C, this, 13, connections >= 1)?;
            }
        }
    }

    // Check all connected Faceuses
    let (fu1, fu2) = fp2::faceuses(b, f)?;
    if let Some(fu) = fu1 {
        rtn &= faceuse(b, cx, fu)?;
    }
    if let Some(fu) = fu2 {
        rtn &= faceuse(b, cx, fu)?;
    }

    let spline_checked_clean = matches!(&pre, Some(Ok(shape)) if shape.spline_checked_clean);
    if geo {
        rtn &= face_shape(k, b, cx, f, &domain, has_surface, pre)?;
    }
    // 39: no Vertex may be shared by two Face Loops
    let ok = !need || assert_test_face39(b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 39, ok)?;
    // The seam classifier reads and refreshes vertex-to-face gaps at every check level.
    if geo || !crate::geom::check_memo::face_tolerances_clean(k, f) {
        rtn &= face_seams(k, b, cx, f)?;
    }
    if spline_checked_clean {
        // A passing surface's final test clears the report array's last-add flag.
        if let Some(list) = cx.rep.array.as_deref_mut() {
            list.set_last_add(false);
        }
    } else if geo && has_surface && cx.bases() {
        let level = cx.rep.level;
        rtn &= seams::surface_assert_valid(
            k,
            b,
            f,
            cx.rep.array.as_deref_mut(),
            level,
            geometry_key(20002, f.index()),
        )?;
    }

    // all done
    Ok(rtn)
}

/// The geometric tests of [`face`] on its shape: degenerate faces (27, 28), coincident
/// vertices and edges (32-34), the loops' nesting and overlaps (37, 38).
fn face_shape(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    f: FaceId,
    domain: &Extent2d,
    has_surface: bool,
    pre: Option<Result<FaceShapeReadonly>>,
) -> Result<bool> {
    let this = EntityRef::Face(f);
    let mut rtn = true;
    let need = cx.rep.need(0);
    let need2 = cx.rep.need(2);
    let face_tol = fp2::tolerance(b, f)?;
    let domain = *domain;

    // Precomputed answers where the face has them; otherwise each test runs just before its
    // report, so a failing test comes after the reports of the tests before it.
    let ro = match pre {
        Some(res) => Some(res?),
        None => None,
    };

    // 27: Zero Area Face degenerates to a point location
    let ok = match &ro {
        Some(ro) => ro.ok27,
        None => !need || shape_test27(k, b, f, &domain, face_tol)?,
    };
    rtn &= cx
        .rep
        .this_value(b, C, this, 27, ok, face_tol / 4.0, || UNDEF_DOUBLE)?;

    // 28: Zero Area Face degenerates to a curve shape
    let ok = match &ro {
        Some(ro) => ro.ok28,
        None => !need || shape_test28(k, b, f, &domain, face_tol)?,
    };
    rtn &= cx
        .rep
        .this_value(b, C, this, 28, ok, face_tol / 4.0, || UNDEF_DOUBLE)?;

    // 32: Face has Coincident Vertices
    let ok = match &ro {
        Some(ro) => ro.ok32,
        None => !need2 || seams::assert_test_face32(k, b, f)?,
    };
    rtn &= cx.rep.this_bool(b, C, this, 32, ok)?;
    // 33: Face has Coincident Edges
    let ok = match &ro {
        Some(ro) => ro.ok33,
        None => !need2 || seams::assert_test_face33(k, b, f)?,
    };
    rtn &= cx.rep.this_bool(b, C, this, 33, ok)?;
    // 34: Face has Coincident Edges
    let ok = match &ro {
        Some(ro) => ro.ok34,
        None => !need2 || assert_test_face34(k, b, f)?,
    };
    rtn &= cx.rep.this_bool(b, C, this, 34, ok)?;
    // 37: Face InnerLoops must nest inside the OuterLoop and outside each other
    let ok = !need || seams::assert_test_face37(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 37, ok)?;
    // 38: Face Loops must be disjoint in the Face UVSpace; a Face with no Surface has
    // no UVSpace to check - AssertTest 3 reports it
    let ok = !need2 || !has_surface || seams::assert_test_face38(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 38, ok)?;
    Ok(rtn)
}

/// The geometric tests of [`face`] on its seams (29, 31, 36).
fn face_seams(k: &mut Kernel, b: &mut Brep, cx: &mut Cx<'_>, f: FaceId) -> Result<bool> {
    let this = EntityRef::Face(f);
    let mut rtn = true;

    // Test = FALSE when pFace->Edges intersects pFace->PeriodicSurface->Seam (run at
    // every level; status ignored)
    let problem = crate::error::ignored(has_seam_problem_in_brep_mut::<HealLoopHandle>(
        k,
        b,
        f,
        HasSeamProblemOptions::default(),
    ))?
    .map_or(
        SeamProblem {
            crossed: SurfParamType::Neither,
            missing: SurfParamType::Neither,
            near_miss: SurfParamType::Neither,
        },
        |c| c.problem,
    );
    // 29: Face OuterLoop boundaries cannot cross a periodic surface seam
    let ok = !cx.rep.need(2) || problem.crossed == SurfParamType::Neither;
    rtn &= cx.rep.this_bool(b, C, this, 29, ok)?;
    // 31: FaceSeams must be represented by Edges
    let ok = !cx.rep.need(2) || problem.missing == SurfParamType::Neither;
    rtn &= cx.rep.this_bool(b, C, this, 31, ok)?;
    // 36: FaceSeams must not have near miss
    let ok = !cx.rep.need(2) || problem.near_miss == SurfParamType::Neither;
    rtn &= cx.rep.this_bool(b, C, this, 36, ok)?;

    Ok(rtn)
}

/// `SmFaceuse::AssertValid(SM_NO_WALK)`: the base classes and the (intrinsic) face and
/// mate contexts.
pub(super) fn faceuse(b: &Brep, cx: &mut Cx<'_>, fu: FaceuseId) -> Result<bool> {
    const FC: i64 = class::FACEUSE;
    let this = EntityRef::Faceuse(fu);
    let mut rtn = true;
    if cx.bases() {
        rtn &= base::owning(b, cx, this)?;
    }
    if b.faceuse(fu)?.face.is_some() {
        rtn &= cx.rep.this_bool(b, FC, this, 0, true)?;
    }
    if b.faceuse(fu)?.mate.is_some() {
        rtn &= cx.rep.this_bool(b, FC, this, 1, true)?;
    }
    Ok(rtn)
}

/// `sm_AssertTestFace34`: `false` when two edges of the face are coincident over a
/// range (`GlobalCoincidenceChecker` within the larger edge tolerance).
pub(crate) fn assert_test_face34(k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    let edges = crate::topology::face::p4::edges(b, f, None, false, None)?;

    // (#431) GlobalCoincidenceChecker finds nothing for two curves whose boxes over
    // their intervals are farther apart than the tolerance, after degeneracy tests
    // that cannot fail for these curve kinds: only the pairs a box search finds within
    // the largest edge tolerance are compared (a pair with another curve kind, a box
    // that cannot be computed or a tolerance that is not finite still is)
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut boxes = Vec::new();
    let mut max_tol = 0.0;
    let mut finite_tols = true;
    for &e in &edges {
        let edge = b.edge(e)?;
        finite_tols &= edge.tolerance.is_finite();
        if edge.tolerance > max_tol {
            max_tol = edge.tolerance;
        }
        let bbox = edge.curve.as_ref().and_then(|c| match c.kind() {
            CurveKind::BSpline(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Parabola(_)
            | CurveKind::Line(_) => c
                .calculate_bounding_box(k, &edge.interval, req, true)
                .ok()
                .and_then(|found| found.normal),
            _ => None,
        });
        boxes.push(bbox);
    }
    let search = SpatialIndex::new(boxes.iter().copied());

    // Compare each edge with all others
    for (ii, &e1) in edges.iter().enumerate() {
        let c1 = super::super::required(b.edge(e1)?.curve.as_ref())?;
        let i1 = b.edge(e1)?.interval;
        let t1 = b.edge(e1)?.tolerance;
        let candidates = match boxes.get(ii) {
            Some(Some(bbox)) if finite_tols => search.boxes_in_box(bbox, max_tol),
            _ => (0..edges.len()).collect(),
        };
        for e2 in candidates
            .into_iter()
            .filter(|&jj| jj > ii)
            .filter_map(|jj| edges.get(jj).copied())
        {
            let c2 = super::super::required(b.edge(e2)?.curve.as_ref())?;
            let i2 = b.edge(e2)?.interval;
            let t2 = b.edge(e2)?.tolerance;
            let t = if t1 > t2 { t1 } else { t2 };
            if partially_coincident(k, c1, &i1, c2, &i2, t)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Test 34's verdict for one edge pair: whether `GlobalCoincidenceChecker` (with
/// `snap_to_ends`) finds the curves over `i1` and `i2` coincident over a range at `t`
/// that is longer than a point at `t` on both (not upstream, #18212). A failed check
/// counts as no range (its status is ignored).
pub(super) fn partially_coincident(
    k: &Kernel,
    c1: &Curve,
    i1: &Extent1d,
    c2: &Curve,
    i2: &Extent1d,
    t: f64,
) -> Result<bool> {
    let Some(found) = crate::error::ignored(
        c1.global_coincidence_checker::<crate::topology::ObjectHandle>(
            k,
            i1,
            c2,
            i2,
            t,
            true,
            [None, None],
        ),
    )?
    else {
        return Ok(false);
    };
    // Check solutions for range intersections
    for s in &found.solutions {
        if s.solution_type != SolutionType::RangeOfValues {
            continue;
        }
        // Not upstream (#18212): a range that is one point at t on either curve is a
        // touch, not a stretch the edges share; one that cannot be measured counts
        let point = |c: &Curve, a: f64, b: f64| -> Result<bool> {
            Ok(crate::error::ignored(is_one_point_at(k, c, a, b, t))?.unwrap_or(false))
        };
        if !point(c1, s.start.param(0)?, s.end.param(0)?)?
            && !point(c2, s.start.param(1)?, s.end.param(1)?)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `c` between the parameters `a` and `b` (either order) is one point at `t`:
/// its ends are closer than `t` and its tight box (the ends, the tangent
/// discontinuous knots and the turning points) has a diagonal shorter than `t`, so
/// every two of its points are closer than `t`.
fn is_one_point_at(k: &Kernel, c: &Curve, a: f64, b: f64, t: f64) -> Result<bool> {
    let end = c.evaluate_point(k, b)?;
    if c.evaluate_point(k, a)?.distance(end) >= t {
        return Ok(false);
    }
    let stretch = Extent1d::from_min_max(a.min(b), a.max(b));
    let tight = c.calculate_tight_bounding_box(k, &stretch)?;
    Ok(!tight.has_negative_volume() && tight.size().length() < t)
}

/// `sm_AssertTestFace39`: `false` when a vertex is used by two loops of the face.
fn assert_test_face39(b: &Brep, f: FaceId) -> Result<bool> {
    let loops = fp2::loops(b, f, false, None)?;

    // no work - a Face with fewer than 2 Loops has no Loop pair to share a Vertex
    if loops.len() < 2 {
        return Ok(true);
    }

    // any Vertex two Loops both use connects Loops that must be disjoint
    let mut owner: BTreeMap<crate::topology::VertexId, usize> = BTreeMap::new();
    for (i, &l) in loops.iter().enumerate() {
        for v in crate::topology::loopuse::loop_vertices(b, l)?
            .into_iter()
            .flatten()
        {
            match owner.get(&v) {
                Some(&j) if j != i => return Ok(false),
                Some(_) => {}
                None => {
                    owner.insert(v, i);
                }
            }
        }
    }

    // arrive here when no Vertex is shared by two Face Loops
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    /// [`face`] of face `f` on a copy of `b` at level 2 with `pre` precomputed: its result and
    /// its reports, as text.
    fn face_checked(
        k: &mut Kernel,
        b: &Brep,
        f: FaceId,
        pre: Option<Result<FaceShapeReadonly>>,
    ) -> (String, Vec<String>) {
        let mut b = b.clone_standing_for_self().unwrap();
        let keys = |x: EntityRef| {
            crate::topology::owner_identity_of(crate::topology::NamingScheme::Notify, None, x)
        };
        let index = base::Index::new(&b);
        let given = BTreeSet::new();
        let mut reports = AssertArray::new();
        let got = {
            let mut cx = Cx {
                rep: super::super::Rep {
                    array: Some(&mut reports),
                    level: 2,
                    stitched: false,
                },
                keys: &keys,
                given: &given,
                index: &index,
                edge_sets: super::super::edge::EdgeSets::default(),
                net_gaps: super::super::NetGapCache::default(),
            };
            format!("{:?}", face(k, &mut b, &mut cx, f, pre))
        };
        let lines = reports.reports().iter().map(|r| format!("{r:?}")).collect();
        (got, lines)
    }

    /// With nothing precomputed each shape test runs just before its report, as a walk on one
    /// thread always ran them: a face whose test 27 fails (a domain of one point) and whose test
    /// 32 errors (a vertex use without its vertex) has test 27 reported when the error comes.
    #[test]
    fn a_shape_test_error_comes_after_the_reports_of_the_tests_before_it() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let f = b.face_list()[0];
        let lu = crate::topology::face::p4::upward_loopuses(&b, f, false, None).unwrap()[0];
        let vu = crate::topology::loopuse::vertexuses(&b, lu, None).unwrap()[0].unwrap();
        b.vertexuse_mut(vu).unwrap().vertex = None;
        let keys = |x: EntityRef| {
            crate::topology::owner_identity_of(crate::topology::NamingScheme::Notify, None, x)
        };
        let index = base::Index::new(&b);
        let given = BTreeSet::new();
        let mut reports = AssertArray::new();
        let point = Extent2d::from_bounds(0.0, 0.0, 0.0, 0.0);
        let got = {
            let mut cx = Cx {
                rep: super::super::Rep {
                    array: Some(&mut reports),
                    level: 2,
                    stitched: false,
                },
                keys: &keys,
                given: &given,
                index: &index,
                edge_sets: super::super::edge::EdgeSets::default(),
                net_gaps: super::super::NetGapCache::default(),
            };
            face_shape(&mut k, &mut b, &mut cx, f, &point, true, None)
        };
        assert!(got.is_err(), "test 32 errors: {got:?}");
        let tests: Vec<u64> = reports.reports().iter().map(|r| r.test_index).collect();
        assert!(
            tests.contains(&27),
            "test 27 reported before the error: {tests:?}"
        );
        assert!(!tests.iter().any(|&t| t >= 32), "{tests:?}");
    }

    /// A face whose precomputed shape tests failed is tested by the walk itself (F32): the same
    /// result and reports as with nothing precomputed, tests 27 and 28 reported before any
    /// failure of tests 32 to 34, as a walk on one thread reports them.
    #[test]
    fn a_precomputed_face_failure_is_left_to_the_walk() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        for &f in b.face_list() {
            let want = face_checked(&mut k, &b, f, None);
            let failed = Err(crate::SolidError::invalid_input("test", "test 33 failed"));
            assert_eq!(face_checked(&mut k, &b, f, Some(failed)), want, "{f:?}");
        }
    }
}
