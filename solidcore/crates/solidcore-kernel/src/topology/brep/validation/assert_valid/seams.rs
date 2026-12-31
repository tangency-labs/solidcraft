//! Calls from the `AssertValid` walk into checks other work packages port.
//!
//! Upstream: `source/SMLib/src/SmEdgeuse.cpp`, `SmBSplineCurve.cpp`, `SmLoopuse.cpp`,
//! `SmVertex.cpp`, `SmShell.cpp`, `SmFace.cpp`, `SmEdge.cpp`, `SmSurface.cpp` (and the
//! surface classes). The compound and Hermite curve checks, once seams here, are
//! ported in `curves`.
//!
//! | Rust (private seam)          | Upstream                                  |
//! |------------------------------|-------------------------------------------|
//! | `has_dog_leg_near_pole`      | `SmEdgeuse::HasDogLegNearPole`            |
//! | `assert_no_periodic_jump`    | `SmBSplineCurve::AssertNoPeriodicJump`    |
//! | `is_loopuse_side_in_surface` | `SmLoopuse::IsLoopuseSideInSurface`       |
//! | `vertex_check_pointers`      | `SmVertex::CheckPointers`                 |
//! | `is_inner_shell_of`          | `SmShell::IsInnerShellOf`                 |
//! | `assert_test_face37`         | `sm_AssertTestFace37`                     |
//! | `surface_assert_valid`       | `SmSurface::AssertValid` (virtual; wired) |
//! | `assert_test_face32`         | `sm_AssertTestFace32`                     |
//! | `assert_test_face33`         | `sm_AssertTestFace33`                     |
//! | `assert_test_face38`         | `sm_AssertTestFace38`                     |
//! | `assert_test_edge13`         | `sm_AssertTestEdge13`                     |
//! | `assert_test_vertex1`        | `sm_AssertTestVertex1`                    |
//!
//! Deviations: one function per upstream callee, so each package replaces exactly one
//! body. Until a callee is ported its seam returns [`crate::SolidError::Unported`]; a
//! difftest case reaching it is deferred, never passed. Upstream evaluates the level-2
//! seams (Face 32/33/38, Edge 13) only at `SM_LEVEL_2`; `sm_AssertTestVertex1` runs at
//! every level (only its report is level 2).
//!
//! Signatures are the contract with the packages porting the callees: keep them, and
//! replace a body with the call into the ported function.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::assert_array::{AssertArray, ObjectKey};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::query::brep::BrepFaceServices;
use crate::topology::brep_cache::CacheObject;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopuseId, ShellId, VertexId};

// ---- level-0 helpers (WP2, wired: #1472) ------------------------------------------------------------

/// `SmEdgeuse::HasDogLegNearPole()` of `eu`: `true` when the UV trim's control polygon
/// turns to follow a singular surface boundary (Edgeuse test 20 fails on `true`).
pub(super) fn has_dog_leg_near_pole(k: &mut Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<bool> {
    crate::topology::edgeuse::p2::has_dog_leg_near_pole(k, b, eu).map(|d| d.has_dog_leg)
}

/// `m_pUVTrimCurve->AssertNoPeriodicJump(bClosedU, bClosedV, sUVDomain)`: `true` when
/// the UV trim `curve` of an edge use does not jump across a periodic boundary of the
/// surface domain `domain` (closed in U / V as given). Edgeuse test 7.
pub(super) fn assert_no_periodic_jump(
    _k: &Kernel,
    curve: &Curve,
    closed_u: bool,
    closed_v: bool,
    domain: &Extent2d,
) -> Result<bool> {
    crate::nurbs::b_spline_curve::p3::assert_no_periodic_jump_of(curve, closed_u, closed_v, domain)
}

/// `SmLoopuse::IsLoopuseSideInSurface()` of the loop's primary loop use `lu`. Loop
/// test 2.
pub(super) fn is_loopuse_side_in_surface(
    k: &mut Kernel,
    b: &mut Brep,
    lu: LoopuseId,
) -> Result<bool> {
    crate::topology::loopuse::is_loopuse_side_in_surface(k, b, lu, None, None).map(|r| r.in_surface)
}

/// `SmVertex::CheckPointers()` of `v`. Vertex test 2.
pub(super) fn vertex_check_pointers(_k: &mut Kernel, b: &mut Brep, v: VertexId) -> Result<bool> {
    crate::topology::vertex::check_pointers(b, v)
}

/// `pInnerShell->IsInnerShellOf(pOuterShell)` (`== TRUE`). Brep test 12, evaluated only
/// for the inner shells of a region other than the infinite one.
pub(super) fn is_inner_shell_of(
    k: &mut Kernel,
    b: &mut Brep,
    inner: ShellId,
    outer: ShellId,
    rays: &mut crate::topology::shell::NestingRays,
) -> Result<bool> {
    use crate::topology::shell;
    shell::is_inner_shell_of_kept(k, b, inner, Some(outer), rays).map(|r| r == shell::SM_TRUE)
}

/// `sm_AssertTestFace37(this)` (`== TRUE`): the face's inner loops nest inside the
/// outer loop and outside each other (with `sm_GetLoopSampleUVPoint`). Face test 37.
pub(super) fn assert_test_face37(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    crate::topology::face::p4::assert_test_face37(k, b, f)
}

// ---- geometry checks (WP3a / WP3b) ---------------------------------------------------

/// `m_pSurface->AssertValid(pAList, eTestLevel, SM_NO_WALK)` for the surface of face
/// `f` (virtual: the surface's class check, with its base classes), reporting into
/// `list` about the surface object `key`. `level` is `SM_LEVEL_0`..`SM_LEVEL_2` (the
/// call is skipped at `SM_LEVEL_GIVEN`). Called only when the face has a surface.
pub(super) fn surface_assert_valid(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
) -> Result<bool> {
    let surface = b.face(f)?.surface.as_ref().ok_or_else(|| {
        crate::error::Failure::new(
            "topology::brep::validation::assert_valid",
            crate::error::topology::TopologyFailure::Defect {
                why: "the face has no surface, though the assert calls this only for a face \
                          with one",
            },
        )
        .with_status(crate::error::SM_ERR_NULL_POINTER)
        .into_error()
    })?;
    // Only SmOffsetSurface reads the B-rep face solve context (self-intersection);
    // borrowing all other surface kinds directly avoids cloning the surface per face.
    if !matches!(
        surface.kind(),
        crate::surface::surface::SurfaceKind::OffsetSurface(_)
    ) {
        return surface.assert_valid_with_keys(k, list, level, key, &mut |ordinal| {
            Ok(ObjectKey(key.0.wrapping_add(ordinal)))
        });
    }
    let surface = surface.clone_for_evaluation()?;
    let mut services = BrepFaceServices::new(&mut *b);
    surface.assert_valid_with_face_context(
        k,
        list,
        level,
        key,
        &mut |ordinal| Ok(ObjectKey(key.0.wrapping_add(ordinal))),
        &mut services,
        CacheObject::Surface(f),
    )
}

// ---- level-2 tests (WP4) --------------------------------------------------------------

/// `sm_AssertTestFace32(this)` (`== TRUE`): no coincident vertices
/// (`HasCoincidentVertices`). Face test 32, evaluated only at `SM_LEVEL_2` and above.
pub(super) fn assert_test_face32(_k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    crate::topology::face::assert_tests::assert_test_face32(b, f)
}

/// `sm_AssertTestFace33(this)` (`== TRUE`): no coincident edges (`HasCoincidentEdges`).
/// Face test 33, evaluated only at `SM_LEVEL_2` and above.
pub(super) fn assert_test_face33(k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
    crate::topology::face::assert_tests::assert_test_face33(k, b, f)
}

/// `sm_AssertTestFace38(this)` (`== TRUE`): the face loops are disjoint in UV
/// (`sm_DoLoopsIntersectInUV`). Face test 38, evaluated only at `SM_LEVEL_2` and above
/// and only for a face with a surface.
pub(super) fn assert_test_face38(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    crate::topology::face::assert_tests::assert_test_face38(k, b, f)
}

/// `sm_AssertTestEdge13(this, &dMaxGap)`: `(passed, max_gap)`, the edge curve within
/// `SmTol::GetXSectTol3d(this, this)` of every face surface (`IsOnFaceEdgeForm`).
/// Edge test 13, evaluated only at `SM_LEVEL_2` and above; `max_gap` is the report
/// value (upstream initialises it to `0.0`).
pub(super) fn assert_test_edge13(k: &mut Kernel, b: &mut Brep, e: EdgeId) -> Result<(bool, f64)> {
    crate::topology::edge::edge_form::assert_test_edge13(k, b, e)
}

/// `sm_AssertTestVertex1(this, &dMaxGap3d, &pMaxGapFace)`: `(passed, max_gap_3d)`, the
/// vertex within its local tolerance of its faces. The
/// body's intersection tolerance remains the floor. Strict corner queries keep
/// their own semantics; this is the tolerant body's validity check. Called at
/// every level; its report (Vertex test 1) is level 2.
pub(super) fn assert_test_vertex1(
    k: &mut Kernel,
    b: &mut Brep,
    v: VertexId,
) -> Result<(bool, f64)> {
    use crate::topology::vertex::corner;

    let (_, face_gap, _) = corner::is_within_xsect_tol_3d_of_faces(k, b, v, false)?;
    let tolerance = vertex1_tolerance(k, b, v)?;
    // CalcCornerFromFaces is a placement query, not a distance to the tolerant
    // boundary. Its approximate intersection can slide along a shared curve;
    // even an exact ideal corner ignores the incident faces' tolerance bands.
    // As on main, Test 1 reports the measured vertex/face gap. Strict corner
    // queries used by placement and repair keep their independent semantics.
    Ok((face_gap <= tolerance, face_gap))
}

/// Certified-net fast path for [`assert_test_vertex1`]: proves every incident vertexuse of
/// `v` is within `vertex1_tolerance(k, b, v)` using cached gaps and certified B-spline net
/// upper bounds on procedural faces, falling back to exact [`assert_test_vertex1`] whenever
/// any face is uncached non-procedural or exceeds the certified upper bound.
pub(super) fn assert_test_vertex1_certified(
    k: &mut Kernel,
    b: &mut Brep,
    v: VertexId,
    net_gaps: &mut super::NetGapCache,
) -> Result<(bool, f64)> {
    if k.memoize_curve_caches {
        let tolerance = vertex1_tolerance(k, b, v)?;
        let mut all_proven = true;
        for vu in crate::topology::vertex::vertexuses(b, v)? {
            if !crate::topology::vertexuse::has_vertex_face_gap(b, vu)? {
                continue;
            }
            let cached = b.vertexuse(vu)?.vertex_face_gap;
            if cached.is_init() {
                if cached.gap_3d > tolerance {
                    all_proven = false;
                    break;
                }
                continue;
            }
            if let Some(&upper) = net_gaps.certified_vertex_face.get(&vu) {
                if upper <= tolerance {
                    continue;
                }
            }
            let face = match crate::topology::vertexuse::faceuse(b, vu)? {
                Some(fu) => b.faceuse(fu)?.face,
                None => None,
            };
            let Some(f) = face else {
                all_proven = false;
                break;
            };
            if super::brep::try_certify_vertex_face_gap(k, b, f, v, vu, None, tolerance, net_gaps)?
                .is_none()
            {
                all_proven = false;
                break;
            }
        }
        if all_proven {
            return Ok((true, 0.0));
        }
    }
    assert_test_vertex1(k, b, v)
}

/// The gap Vertex Test 1 allows: the vertex's own tolerance, with the body's intersection
/// tolerance as the floor. A tolerance past `GROWTH_PAST_RATIO` times the large/small size
/// limit (Test #82's refusal) excuses no gap, so such a vertex is held to the floor alone, as on
/// main; the check itself may have grown it there (an edge tolerance cascading to its vertices).
pub(super) fn vertex1_tolerance(k: &Kernel, b: &Brep, v: VertexId) -> Result<f64> {
    use crate::topology::vertex::corner;

    let floor = corner::xsect_tol_3d_of_brep(k, b);
    let local = b.vertex(v)?.tolerance;
    let refused = crate::topology::brep::validation::pointers::GROWTH_PAST_RATIO
        * crate::geom::tol::LARGE_SMALL_SIZE_RATIO
        * b.tolerance();
    Ok(if local > refused {
        floor
    } else {
        floor.max(local)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::{vertex, vertexuse};

    #[test]
    fn vertex_face_gap_is_not_the_ideal_corner_displacement() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0).unwrap();
        let v = b
            .vertex_list()
            .iter()
            .copied()
            .find(|&v| b.vertex(v).unwrap().point == Vec3::ZERO)
            .unwrap();
        // Prepare trim caches before changing the recorded vertex point.
        vertex::corner::is_on_face_corner(&k, &mut b, v).unwrap();
        let offset = 1.3e-5;
        let radius = 2.1e-5;
        b.vertex_mut(v).unwrap().point = Vec3::new(offset, offset, offset);
        b.vertex_mut(v).unwrap().tolerance = radius;
        for vu in vertex::vertexuses(&b, v).unwrap() {
            vertexuse::init_vertex_face_gap(&mut b, vu).unwrap();
        }
        let (_, corner) = vertex::corner::is_on_face_corner(&k, &mut b, v).unwrap();
        assert!(corner.found_point);
        assert!(corner.best_point.distance(b.vertex(v).unwrap().point) > radius);
        // The ideal intersection is outside the ball, but (1e-5, 1e-5, 1e-5)
        // is inside it and inside all three face bands. Report actual face gaps;
        // the independent whole-body tolerance checks retain their own bounds.
        let band = b.tolerance();
        let witness = Vec3::new(band, band, band);
        assert!(witness.distance(b.vertex(v).unwrap().point) < radius);
        assert!(corner.best_point.distance(Vec3::ZERO) < 1e-12);
        let (passed, gap) = assert_test_vertex1(&mut k, &mut b, v).unwrap();
        assert!(passed, "face gap {gap}");
        assert!((gap - offset).abs() < 1e-12, "face gap {gap}");
        assert_eq!(b.vertex(v).unwrap().tolerance, radius);
    }

    #[test]
    fn certified_vertex1_checks_each_vertexuse_own_cached_gap() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let v = b.vertex_list()[0];
        let vus = vertex::vertexuses(&b, v).unwrap();
        let vu_bad = vus[0];
        let f_shared = b
            .faceuse(vertexuse::faceuse(&b, vu_bad).unwrap().unwrap())
            .unwrap()
            .face
            .unwrap();
        let vu_good = vus
            .iter()
            .copied()
            .find(|&vu| {
                vu != vu_bad
                    && vertexuse::faceuse(&b, vu)
                        .unwrap()
                        .and_then(|fu| b.faceuse(fu).unwrap().face)
                        == Some(f_shared)
            })
            .unwrap();
        // Both vu_bad (visited first) and vu_good lie on (v, f_shared). Certify vu_good
        // valid, then seed vu_bad with a bad cached face gap: assert_test_vertex1_certified
        // must inspect vu_bad's own cached gap (never skipping via vu_good's certificate)
        // and match assert_test_vertex1 bit-for-bit.
        let mut net_gaps = super::super::NetGapCache::default();
        let tol = vertex1_tolerance(&k, &b, v).unwrap();
        assert!(super::super::brep::try_certify_vertex_face_gap(
            &k,
            &b,
            f_shared,
            v,
            vu_good,
            None,
            tol,
            &mut net_gaps
        )
        .unwrap()
        .is_some());
        b.vertexuse_mut(vu_bad).unwrap().vertex_face_gap.vertexuse = Some(vu_bad);
        b.vertexuse_mut(vu_bad).unwrap().vertex_face_gap.gap_3d = tol * 100.0;
        let mut b_ref = b.clone_standing_for_self().unwrap();
        let (cert_ok, cert_gap) =
            assert_test_vertex1_certified(&mut k, &mut b, v, &mut net_gaps).unwrap();
        let (ref_ok, ref_gap) = assert_test_vertex1(&mut k, &mut b_ref, v).unwrap();
        assert!(!cert_ok);
        assert_eq!(cert_ok, ref_ok);
        assert_eq!(cert_gap.to_bits(), ref_gap.to_bits());
    }
}
