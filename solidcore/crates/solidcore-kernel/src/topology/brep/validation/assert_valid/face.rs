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
    face_vertices, point_classify_indexed, FaceVertexIndex, PointClassifyOptions,
};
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

/// `SmFace::AssertValid(SM_NO_WALK)`.
#[allow(clippy::too_many_lines)]
pub(super) fn face(k: &mut Kernel, b: &mut Brep, cx: &mut Cx<'_>, f: FaceId) -> Result<bool> {
    let this = EntityRef::Face(f);
    let mut rtn = true;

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
                // Not upstream: a pole at one of the face's own vertices is marked by that
                // vertex, which is what this test asks. The classification below finds that
                // vertex too, but first builds the face's whole trimmed-surface cache for this
                // one point: on a blend's corner patches, a fifth of the check of the result.
                if pole_at_vertex(b, f, pole, surface_face_zone_tol)? {
                    rtn &= cx.rep.this_bool(b, C, this, 24, true)?;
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

    // Check all connected Faceuses
    let (fu1, fu2) = fp2::faceuses(b, f)?;
    if let Some(fu) = fu1 {
        rtn &= faceuse(b, cx, fu)?;
    }
    if let Some(fu) = fu2 {
        rtn &= faceuse(b, cx, fu)?;
    }

    if geo {
        rtn &= face_shape(k, b, cx, f, &domain, has_surface)?;
    }
    // 39: no Vertex may be shared by two Face Loops
    let ok = !need || assert_test_face39(b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 39, ok)?;
    // The seam classifier reads and refreshes vertex-to-face gaps at every check level.
    if geo || !crate::geom::check_memo::face_tolerances_clean(k, f) {
        rtn &= face_seams(k, b, cx, f)?;
    }
    if geo && has_surface && cx.bases() {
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

/// How near a pole a vertex must be to mark it with no classification ([`pole_at_vertex`]), as
/// a share of the tolerance the classification gives that vertex: far above the rounding of a
/// vertex made at the pole, and far below the distance where the classification's own solve
/// could answer otherwise.
const POLE_AT_VERTEX: f64 = 0.01;

/// Whether the pole `pole` of face `f`'s surface is one of the face's own vertices: within
/// [`POLE_AT_VERTEX`] of the tolerance [`point_3d_classify`] gives that vertex (the largest of
/// the face's, the vertex's and `zone_tol`). A vertex further off, even within that tolerance,
/// is left to the classification, and so is one whose point is undefined: a NaN passes every
/// distance test (`closer_than` asks that no difference is past the distance), and the
/// undefined value itself lies at the origin within rounding.
///
/// # Errors
/// [`crate::error::SolidError::NotFound`] for a dangling id.
fn pole_at_vertex(b: &Brep, f: FaceId, pole: crate::math::Point3, zone_tol: f64) -> Result<bool> {
    let face_tol = b.face(f)?.tolerance;
    for v in face_vertices(b, f, false, None)? {
        let vertex = b.vertex(v)?;
        let tol = face_tol.max(vertex.tolerance).max(zone_tol);
        if !vertex.point.is_undef() && vertex.point.closer_than(POLE_AT_VERTEX * tol, pole) {
            return Ok(true);
        }
    }
    Ok(false)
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
) -> Result<bool> {
    let this = EntityRef::Face(f);
    let mut rtn = true;
    let need = cx.rep.need(0);
    let face_tol = fp2::tolerance(b, f)?;
    let domain = *domain;

    // 27: Zero Area Face degenerates to a point location
    let ok = !need || {
        let surface = super::super::required(b.face(f)?.surface.as_ref())?;
        !surface.is_degenerate_point(k, face_tol / 4.0, Some(&domain))?
    };
    rtn &= cx
        .rep
        .this_value(b, C, this, 27, ok, face_tol / 4.0, || UNDEF_DOUBLE)?;

    // 28: Zero Area Face degenerates to a curve shape
    let ok = !need || {
        let surface = super::super::required(b.face(f)?.surface.as_ref())?;
        !surface.is_degenerate_curve(k, EFF_ZERO_DEG, Some(&domain), face_tol / 4.0)?
    };
    rtn &= cx
        .rep
        .this_value(b, C, this, 28, ok, face_tol / 4.0, || UNDEF_DOUBLE)?;

    // 32: Face has Coincident Vertices
    let ok = !cx.rep.need(2) || seams::assert_test_face32(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 32, ok)?;
    // 33: Face has Coincident Edges
    let ok = !cx.rep.need(2) || seams::assert_test_face33(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 33, ok)?;
    // 34: Face has Coincident Edges
    let ok = !cx.rep.need(2) || assert_test_face34(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 34, ok)?;
    // 37: Face InnerLoops must nest inside the OuterLoop and outside each other
    let ok = !need || seams::assert_test_face37(k, b, f)?;
    rtn &= cx.rep.this_bool(b, C, this, 37, ok)?;
    // 38: Face Loops must be disjoint in the Face UVSpace; a Face with no Surface has
    // no UVSpace to check - AssertTest 3 reports it
    let ok = !cx.rep.need(2) || !has_surface || seams::assert_test_face38(k, b, f)?;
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
    use super::super::{edge, AssertArray, CheckLevel, NamingScheme, NetGapCache, Rep};
    use super::*;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::{create_cone, create_sphere};

    /// For each pole of `b`'s faces: whether [`pole_at_vertex`] takes it as marked, and the
    /// class [`point_3d_classify`] gives it, as [`face`]'s test 24 asks.
    fn poles(k: &mut Kernel, b: &mut Brep) -> Vec<(bool, PointClassType)> {
        let mut out = Vec::new();
        for f in b.face_list().to_vec() {
            let singular = b
                .face(f)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .get_singularities(k, true, false)
                .unwrap();
            let tol = fp2::tolerance(b, f).unwrap();
            for pole in singular.pole_points.into_iter().flatten() {
                if pole.is_undef() {
                    continue;
                }
                let mut pc = PointClassification::new(tol);
                point_3d_classify(
                    k,
                    b,
                    f,
                    pole,
                    tol,
                    true,
                    &mut pc,
                    Point3dClassifyOptions::default(),
                )
                .unwrap();
                out.push((pole_at_vertex(b, f, pole, tol).unwrap(), pc.point_class()));
            }
        }
        out
    }

    /// A sphere's two poles and a pointed cone's apex are vertices of their faces: taken as
    /// marked, and the classification skipped for them finds the vertex.
    #[test]
    fn a_pole_at_a_vertex_is_marked_as_its_classification_says() {
        let mut k = Kernel::default();
        let p = Point3::new(3.0, -2.0, 5.0);
        let mut sphere = create_sphere(&mut k, p, 4.0).unwrap();
        assert_eq!(
            poles(&mut k, &mut sphere),
            [(true, PointClassType::Vertex); 2]
        );
        let mut cone = create_cone(&mut k, p, 5.0, 0.0, 7.0).unwrap();
        assert_eq!(poles(&mut k, &mut cone), [(true, PointClassType::Vertex)]);
    }

    /// A vertex moved off its pole along the seam, by 100 times its tolerance, marks nothing:
    /// the pole goes to the classification, which finds it on the face, and test 24 fails as it
    /// does without the shortcut.
    #[test]
    fn a_pole_its_vertex_left_is_not_marked() {
        let mut k = Kernel::default();
        let mut sphere = create_sphere(&mut k, Point3::ZERO, 4.0).unwrap();
        make_surface_caches(&k, &mut sphere);
        let v = sphere.vertex_list()[0];
        let vertex = sphere.vertex_mut(v).unwrap();
        let off = 100.0 * vertex.tolerance.max(1e-4);
        vertex.point += Vec3::new(off, 0.0, 0.0);
        let found = poles(&mut k, &mut sphere);
        assert_eq!(found.iter().filter(|(marked, _)| *marked).count(), 1);
        let left = found.iter().find(|(marked, _)| !marked).unwrap();
        assert!(
            matches!(left.1, PointClassType::Face | PointClassType::Edge),
            "{:?}",
            left.1
        );
    }

    /// Makes the surface cache of each face of `b`. Made only after a vertex was moved, the cache
    /// raises that vertex's tolerance over the move, and the pole is at the vertex again.
    fn make_surface_caches(k: &Kernel, b: &mut Brep) {
        for f in b.face_list().to_vec() {
            crate::query::face::p2::note_face_surface_cache(k, b, f).unwrap();
        }
    }

    /// A vertex whose point is not a number, or was never set, marks no pole: on a sphere with
    /// its one pole at the origin, where the undefined value would lie on it, the pole of the
    /// vertex that keeps its point is the only one marked.
    #[test]
    fn a_vertex_without_a_point_marks_no_pole() {
        for lost in [Point3::new(f64::NAN, f64::NAN, f64::NAN), Point3::UNDEF] {
            let mut k = Kernel::default();
            let mut sphere = create_sphere(&mut k, Point3::new(0.0, 0.0, 4.0), 4.0).unwrap();
            let at_origin = sphere
                .vertex_list()
                .iter()
                .copied()
                .find(|&v| {
                    let point = sphere.vertex(v).unwrap().point;
                    point.closer_than(1e-9, Point3::ZERO)
                })
                .unwrap();
            sphere.vertex_mut(at_origin).unwrap().point = lost;
            let f = sphere.face_list()[0];
            let tol = fp2::tolerance(&sphere, f).unwrap();
            let marked =
                |z: f64| pole_at_vertex(&sphere, f, Point3::new(0.0, 0.0, z), tol).unwrap();
            assert!(!marked(0.0), "{lost:?}");
            assert!(marked(8.0), "{lost:?}");
        }
    }

    /// How many poles [`face`]'s test 24 reports as unmarked, over the faces of `b`.
    fn unmarked_poles(k: &mut Kernel, b: &mut Brep) -> usize {
        let mut reports = AssertArray::new();
        let keys = |e: EntityRef| crate::topology::owner_identity_of(NamingScheme::Notify, None, e);
        let index = base::Index::new(b);
        let mut cx = Cx {
            rep: Rep {
                array: Some(&mut reports),
                level: CheckLevel::Level2.code(),
                stitched: false,
            },
            keys: &keys,
            given: &std::collections::BTreeSet::new(),
            index,
            edge_sets: edge::EdgeSets::default(),
            net_gaps: NetGapCache::default(),
        };
        for f in b.face_list().to_vec() {
            face(k, b, &mut cx, f).unwrap();
        }
        reports
            .reports()
            .iter()
            .filter(|r| r.test_index == 24 && r.name == "Face missing PoleVertex" && !r.ok)
            .count()
    }

    /// Test 24 itself, not only its shortcut: a sound sphere has no unmarked pole, and one with
    /// either pole's vertex moved 100 times its tolerance off it has one.
    #[test]
    fn a_sphere_whose_pole_lost_its_vertex_fails_test_24() {
        for pole in 0..2 {
            let mut k = Kernel::default();
            let mut b = create_sphere(&mut k, Point3::new(3.0, -2.0, 5.0), 4.0).unwrap();
            assert_eq!(unmarked_poles(&mut k, &mut b), 0);
            assert_eq!(b.vertex_list().len(), 2);
            make_surface_caches(&k, &mut b);
            let v = b.vertex_list()[pole];
            let vertex = b.vertex_mut(v).unwrap();
            vertex.point += Vec3::new(100.0 * vertex.tolerance.max(1e-4), 0.0, 0.0);
            assert_eq!(unmarked_poles(&mut k, &mut b), 1, "pole {pole}");
        }
    }
}
