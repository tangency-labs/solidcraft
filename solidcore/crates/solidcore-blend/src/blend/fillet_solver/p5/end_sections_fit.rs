//! `SmFilletSolver::EndSectionsFitTheirFaces`: whether a fillet's end section at each
//! Nx1 end lies on its end face.
//!
//! Not upstream (SMLib 1.0.1 has none): the SolidCraft fork's tangency-labs/smlib
//! `a307480` (WR-631), used
//! in the executive's cliff-overflow choice: an end section that runs off its end face
//! under material overflows it, and the blend is built as a cliff overflow is. A
//! material-removing blend crossing a sharp convex boundary of a planar end face is cut
//! the same way: the
//! end face's plane bounds the removal region, and the body clips that region at the
//! face beyond. Not the fork's: an end face that is a cylinder, cone, sphere or torus (a
//! rim chamfer's cone) bounds it by its surface continued as itself, judged where the rail
//! crosses that surface. A tangent continuation keeps the corner's global merge.
//!
//! Deviations: the fork's `sm_SrfSrfIntersection` takes two `SmFilletVertex` objects
//! holding the crossings; [`srf_srf_intersection`] takes the points. The section, a curve
//! in no body, is classified through [`RailClassificationContext::classify_free_curve`]
//! (`SmFace::CurveOnClassify`). Not the fork's (#15767): a rail leaving its face across a
//! smooth edge at a side edge's far end rolls on over it and judges no end section
//! (`leaves_across_tangent_edge_at`), unless the face beyond's offset by the ball folds at
//! the crossing (`ball_folds_beyond`), where the ball cannot roll onto it. There is no
//! recursion.

use super::{RailClassificationContext, LENT_CLASSIFICATION, OP};
use crate::blend::fillet_classification::FilletClassObject;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletGeomId, FilletGeomType};
use crate::blend::fillet_geom::p2::{srf_srf_intersection, SrfSrfCurves, SrfSrfOptions};
use crate::blend::fillet_solver::p1::{
    test_manifold_tangent_rollover, FilletSolver, FilletSolverOps,
};
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, FilletSetUp, SolverFailure};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::geom::tol::xsect_tol_3d_from_zones;
use crate::intersect::curve_class::p1::{CurveClassification, CurveInterval};
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE};
use crate::nurbs::knots::Side;
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::plane::p1::Plane;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{edge, edgeuse::p1 as eu, vertex, Brep, EdgeId, FaceId, VertexId};

use super::rails_fit::{edge_bounds_material, is_concave_edge};
use crate::blend::band_room::plane_normal;
use crate::blend::fillet_cliff_overflow::continued_surface;

/// `smos_Min(a, b)`: `a < b ? a : b`.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max(a, b)`: `a > b ? a : b`.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// The intersection of a fillet's and its end face's `surfaces` at the rails' crossings `cross`.
/// A crossing can miss the curve by a little more than `tol`: the curve nearest the first one is
/// then taken, and the caller holds both to its own limit, ten times `tol`.
///
/// The search of the whole surfaces can also leave the section in two pieces that meet between the
/// crossings (#36578: at a knot line, beside a rail that runs almost along the end face's edge).
/// Where the curve found misses a crossing by more than that limit, the section is traced from the
/// first crossing towards the second, and taken where it comes nearer to both.
///
/// # Errors
/// Those of [`srf_srf_intersection`].
pub(super) fn end_section(
    k: &Kernel,
    [first, second]: [&Surface; 2],
    [from, to]: [Point3; 2],
    tol: f64,
    ang_tol: f64,
) -> Result<SrfSrfCurves> {
    let meet = |ends: Option<[Point3; 2]>, mut heading: Option<Vec3>, ref_point| {
        let opts = SrfSrfOptions {
            ref_point,
            ..SrfSrfOptions::default()
        };
        let [start, end] = ends.map_or([None; 2], |ends| ends.map(Some));
        srf_srf_intersection(
            k,
            start,
            end,
            heading.as_mut(),
            None,
            first,
            second,
            tol,
            ang_tol,
            opts,
        )
    };
    match meet(Some([from, to]), None, None) {
        Err(e)
            if matches!(
                e.blend_failure(),
                Some(BlendFailure::SrfSrfNoCurveThroughEnds { .. })
            ) => {}
        made => return made,
    }
    // how far the farther crossing is from a curve found
    let miss = |found: &SrfSrfCurves| -> Result<f64> {
        let Some(curve) = &found.curve_3d else {
            return Ok(f64::INFINITY);
        };
        let mut most = 0.0;
        for p in [from, to] {
            let dropped = curve.drop_point(
                k,
                &curve.natural_interval(),
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if !dropped.success {
                return Ok(f64::INFINITY);
            }
            most = smos_max(most, dropped.distance);
        }
        Ok(most)
    };
    let near = meet(None, None, Some(from))?;
    let off = miss(&near)?;
    if off <= 10.0 * tol {
        return Ok(near);
    }
    match meet(Some([from, to]), Some(to - from), None) {
        Ok(traced) if miss(&traced)? < off => Ok(traced),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        // (what is found so far stands, and the caller judges it)
        Ok(_) | Err(_) => Ok(near),
    }
}

/// Whether the stretch from a rail's crossing `from` to the end `to` of the end section found
/// runs along the side edge the rail crosses (`run`, [`side_run`]), within `limit` of it and of
/// the fillet's `surface`.
///
/// The fillet is tangent to the rail's face at the crossing, and the side edge lies in that
/// face: at a distance `d` from the rail the two are only `d^2 / 2r` apart, so a fillet of
/// radius `r` known to `tol` leaves the edge anywhere within `sqrt(2 r tol)` of the crossing,
/// 0.009 for `r` 1 and `tol` 4e-5. The section may start there. What is missing of it is the end
/// face's own edge, so no part of it runs off that face.
///
/// # Errors
/// Those of the edge lookups and of the drops.
pub(super) fn leaves_along_side(
    k: &Kernel,
    target: &Brep,
    surface: &Surface,
    run: &[(EdgeId, VertexId)],
    [from, to]: [Point3; 2],
    limit: f64,
) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for i in 0..=4 {
        let p = from + (to - from) * (f64::from(i) / 4.0);
        let foot = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if foot.gap > limit {
            return Ok(false);
        }
        let mut on_side = false;
        for &(e, _) in run {
            let Some(curve) = edge::curve(target, e)? else {
                continue;
            };
            let dropped = curve.drop_point(
                k,
                &edge::interval(target, e)?,
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            on_side |= dropped.success && dropped.distance <= limit;
        }
        if !on_side {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The operands of a rail's intersection with the round's section plane at an end of its
/// edge, named as the solver's solutions name them.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SectionOperand {
    /// The rail's curve, with its natural interval.
    Rail(Extent1d),
    /// The end face's plane or surface continued, with its natural domain.
    Surface(Extent2d),
}

impl SolutionObject for SectionOperand {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Rail(_) => ObjectKind::Curve,
            Self::Surface(_) => ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Rail(ivl) => Some(*ivl),
            Self::Surface(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        match self {
            Self::Surface(domain) => Some(*domain),
            Self::Rail(_) => None,
        }
    }
}

/// Where rail `curve` meets the end face's plane, the plane through the edge's end `v_point`
/// (a vertex of the end face) with the end face's unit `normal`, taken unbounded: the
/// crossing nearest `v_point`, where the end section starts on that rail (the end is cut by
/// that plane). `None` where the rail does not reach it. Neither the rail's own end nor the
/// plane square to the edge is that point: a rail runs on past the edge's ends (the trace
/// reaches past them), and a curved rail turns away from the side edge's line as it does
/// (#17710); an end face oblique to the edge meets the rail away from the section square to
/// the edge.
fn rail_at_end_plane(
    k: &Kernel,
    curve: &Curve,
    v_point: Point3,
    normal: Vec3,
    tol: f64,
) -> Result<Option<Point3>> {
    let normal = normal.unitize()?;
    // any unit vector square to the normal spans the plane with the third
    let x = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0).cross(normal)
    } else {
        Vec3::new(0.0, 1.0, 0.0).cross(normal)
    }
    .unitize()?;
    let y = normal.cross(x);
    let plane = Surface::from(Plane::create_canonical(&Axis2Placement::new(
        v_point, x, y,
    ))?);
    let ivl = curve.natural_interval();
    let domain = plane.natural_uv_domain_with_nurb(k)?;
    let solutions = plane.global_curve_intersect(
        k,
        [SectionOperand::Rail(ivl), SectionOperand::Surface(domain)],
        &domain,
        curve,
        &ivl,
        tol,
    )?;
    let mut nearest: Option<(f64, Point3)> = None;
    for sol in solutions.as_slice() {
        let mut ts = vec![sol.start.param(0)?];
        if sol.solution_type == SolutionType::RangeOfValues {
            ts.push(sol.end.param(0)?);
        }
        for t in ts {
            let p = curve.evaluate_point(k, t)?;
            let d = p.distance(v_point);
            if nearest.is_none_or(|(n, _)| d < n) {
                nearest = Some((d, p));
            }
        }
    }
    Ok(nearest.map(|(_, p)| p))
}

/// Where rail `curve` meets the surface of end face `g` continued exactly as itself (a
/// cylinder, cone, sphere or torus, [`continued_surface`]), as [`rail_at_end_plane`] does for
/// a planar end face: the crossing nearest `v_point`. The surface is continued far enough to
/// hold the feet of the rail's points. `None` where the rail does not reach it, or the end
/// face's surface does not continue exactly (any other kind, which is not judged).
///
/// # Errors
/// Those of the continuation, the samples and the intersection.
fn rail_at_end_surface(
    k: &Kernel,
    target: &Brep,
    g: FaceId,
    curve: &Curve,
    v_point: Point3,
    tol: f64,
) -> Result<Option<Point3>> {
    if !cuts_as_continued(k, target, g)? {
        return Ok(None);
    }
    let ivl = curve.natural_interval();
    let mut points = Vec::with_capacity(RAIL_SAMPLES + 1);
    for i in 0..=RAIL_SAMPLES {
        #[allow(clippy::cast_precision_loss)] // a small count
        let t = ivl.evaluate(i as f64 / RAIL_SAMPLES as f64);
        points.push(curve.evaluate_point(k, t)?);
    }
    let continued = continued_surface(k, target, g, &points, tol)?;
    if !continued.exact {
        return Ok(None);
    }
    let surface = continued.surface;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let solutions = surface.global_curve_intersect(
        k,
        [SectionOperand::Rail(ivl), SectionOperand::Surface(domain)],
        &domain,
        curve,
        &ivl,
        tol,
    )?;
    let mut nearest: Option<(f64, Point3)> = None;
    for sol in solutions.as_slice() {
        let mut ts = vec![sol.start.param(0)?];
        if sol.solution_type == SolutionType::RangeOfValues {
            ts.push(sol.end.param(0)?);
        }
        for t in ts {
            let p = curve.evaluate_point(k, t)?;
            let d = p.distance(v_point);
            if nearest.is_none_or(|(n, _)| d < n) {
                nearest = Some((d, p));
            }
        }
    }
    Ok(nearest.map(|(_, p)| p))
}

/// The points along a rail whose feet [`rail_at_end_surface`]'s end surface is continued to
/// hold (the rail's ends among them).
const RAIL_SAMPLES: usize = 8;

/// Whether `crossing`, a rail's crossing of its end face's plane, lies past the far end `far`
/// of the side edge from `v_point`: its projection on the side edge's line runs beyond `far`
/// (by more than `tol`).
fn crossing_past_side_edge_end(crossing: Point3, v_point: Point3, far: Point3, tol: f64) -> bool {
    let axis = far - v_point;
    let len = axis.length();
    if len <= tol {
        return false;
    }
    (crossing - v_point).dot(axis) / len > len + tol
}

/// The side edges of fillet geometry `id`'s two rails at an end vertex of the filleted edge
/// `fil_edge` (each the edge of its rail's face, other than `fil_edge`, among `vertex_edges`,
/// the edges at that vertex), in rail order, and the end face they share beyond them. `None`
/// where the corner does not take that end face as it is: a rail has no such side edge, the
/// two sides lead to different end faces, or a side edge is not of the filleted edge's
/// convexity (`concave`) or is tangent (a tangent continuation keeps the corner's global
/// merge).
///
/// Not the fork's (#30373): both rails are settled before either rail's crossing is judged
/// ([`FilletSolver::end_sections_fit_their_faces_with_ops`]). Judged rail by rail, a first
/// rail running past its side edge refused the end before the second rail could rule the end
/// out; the rails' order follows the filleted edge's direction, so of an end and its mirror
/// image one was refused and the other built.
///
/// # Errors
/// A missing rail or rail face (as the judging loop); those of the face lookups and of the
/// concavity and tangency tests.
#[allow(clippy::too_many_arguments)]
fn end_face_sides(
    k: &Kernel,
    target: &mut Brep,
    fillets: &FilletBrep,
    id: FilletGeomId,
    fil_edge: EdgeId,
    vertex_edges: &[EdgeId],
    concave: bool,
    tangency_tol: f64,
) -> Result<Option<([EdgeId; 2], FaceId)>> {
    let mut end_face: Option<FaceId> = None;
    let mut sides = [fil_edge; 2];
    for (ii, slot) in sides.iter_mut().enumerate() {
        let rail = fillets.geom(id)?.rail(ii).ok_or_else(|| {
            SolidError::blend_solver(
                OP,
                SolverFailure::FilletGeomWithoutRail {
                    fillet_geom: id,
                    side: ii,
                },
            )
        })?;
        let face = fillets
            .fillet_edge(rail)?
            .original_face()
            .ok_or_else(|| SolidError::blend_solver(OP, SolverFailure::RailWithoutFace { rail }))?;
        let mut side = None;
        for &e in vertex_edges {
            let faces = edge::faces(target, e, None)?;
            if e != fil_edge && faces.len() == 2 && faces.contains(&face) {
                side = Some(e);
                let other = if faces.first() == Some(&face) {
                    faces.get(1)
                } else {
                    faces.first()
                }
                .copied();
                if end_face.is_some() && end_face != other {
                    side = None;
                }
                end_face = other;
            }
        }
        let Some(side) = side.filter(|_| end_face.is_some()) else {
            return Ok(None);
        };
        // An end face the corner takes as it is: a side edge of the filleted edge's
        // convexity, and not tangent
        if is_concave_edge(k, target, side)? != concave
            || test_manifold_tangent_rollover(k, target, side, tangency_tol)?.0
        {
            return Ok(None);
        }
        *slot = side;
    }
    Ok(end_face.map(|g| (sides, g)))
}

/// The side edge `side` from `v` with the edges it runs on into between the same two faces,
/// each with its end away from `v`, in order: at each end, the run goes on along the one other
/// edge of those two faces there (a side split by a seam, such as a tube's joint on an end face
/// split by the tube's cylinder seam, #16654), and stops where there is none or more than one,
/// or back at `v` (a closed run). An unsplit side is itself alone. Each end of the run is still
/// judged for what stands on the end face there. The walk ends: an edge joins the run once.
fn side_run(target: &Brep, side: EdgeId, v: VertexId) -> Result<Vec<(EdgeId, VertexId)>> {
    let faces = edge::faces(target, side, None)?;
    let same_faces = |other: &[FaceId]| {
        other.len() == faces.len()
            && other.iter().all(|f| faces.contains(f))
            && faces.iter().all(|f| other.contains(f))
    };
    let mut run = Vec::new();
    let (mut e, mut from) = (side, v);
    loop {
        let (a, b) = edge::start_end_vertices(target, e)?;
        let Some(far) = (if a == Some(from) { b } else { a }) else {
            break;
        };
        run.push((e, far));
        if far == v {
            break;
        }
        let mut next = None;
        let mut ambiguous = false;
        for n in vertex::edges(target, far, None)? {
            if n == e || run.iter().any(|(r, _)| *r == n) {
                continue;
            }
            if same_faces(&edge::faces(target, n, None)?) {
                ambiguous |= next.is_some();
                next = Some(n);
            }
        }
        match next.filter(|_| !ambiguous) {
            Some(n) => (e, from) = (n, far),
            None => break,
        }
    }
    Ok(run)
}

/// Whether crossing an end face's boundary needs the overflow's cut: under material at
/// a concave edge, or into the open at a sharp convex edge of an end face the open-end cut
/// can continue ([`cuts_as_continued`]) for a material-removing blend.
/// `convex_off_face` means the material-removing section is known to leave the face.
/// Tangent continuations belong to the corner's global merge, not this cut.
fn boundary_requires_cut(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    end_face: FaceId,
    convex_off_face: bool,
    tangency_tol: f64,
) -> Result<bool> {
    Ok(is_concave_edge(k, target, e)?
        || (convex_off_face
            && edge_bounds_material(target, e)?
            && cuts_as_continued(k, target, end_face)?
            && !test_manifold_tangent_rollover(k, target, e, tangency_tol)?.0))
}

/// Whether the overflow's open-end cut can cut a blend off at end face `f` by its surface
/// continued: a planar face by its plane, a cylinder, cone, sphere or torus by itself
/// continued exactly (`cut_fillet_at_open_end`). Any other surface does not continue exactly.
///
/// # Errors
/// Those of the plane test and the face lookup.
fn cuts_as_continued(k: &Kernel, target: &Brep, f: FaceId) -> Result<bool> {
    if plane_normal(k, target, f)?.is_some() {
        return Ok(true);
    }
    Ok(crate::topology::face::p2::surface(target, f)?
        .is_some_and(OffsetSurface::continues_as_itself))
}

/// Whether face `g` has a boundary requiring a cut, other than one of the side's `run`,
/// at vertex `at`.
fn boundary_requires_cut_at(
    k: &Kernel,
    target: &mut Brep,
    run: &[(EdgeId, VertexId)],
    at: VertexId,
    g: FaceId,
    convex_off_face: bool,
    tangency_tol: f64,
) -> Result<bool> {
    for e in vertex::edges(target, at, None)? {
        if run.iter().any(|(r, _)| *r == e) || !edge::faces(target, e, None)?.contains(&g) {
            continue;
        }
        if boundary_requires_cut(k, target, e, g, convex_off_face, tangency_tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a rail, classified on its face as `intervals`, leaves that face (a run off it,
/// `PointClassType::Unknown`) across an edge that ends at `at` and is tangent to the face
/// beyond within `tangency_tol` (`sm_TestManifoldTangentRollover`): the rail rolls over that
/// edge there, as `RailsFitTheirFaces` judges it (#15767).
///
/// Only where the ball can roll onto the face beyond: `ball` is the rail's face's surface
/// and the solver's offset distance d along its natural normal N, so the ball's centre over a
/// point P of that face is `P + d N`. Across the tangent edge, at the rail's crossing X, the
/// face beyond has the same normal line, so its offset by the ball is by `d_b = d (N . N_b)`
/// along its natural normal `N_b`; that offset moves by `(1 - d_b k_i)` times the base's motion
/// along each principal direction, `k_i` the principal curvature positive towards `N_b`
/// (`EvaluateGeometric`'s convention). Where a factor is not positive at X the offset folds
/// back or collapses there (the ball inside a convex cylinder narrower than itself:
/// `1 - 3.5 / 3 < 0`): no ball of the round touches the face beyond next to the edge, the
/// rail does not roll over it, and the end section is judged as on main (the app-built
/// narrowing wall at radius 3.5, #20757's review). The roll-over is taken only where every
/// factor is proved positive: a crossing that does not drop onto either surface, cannot be
/// evaluated there, or a solver without the rail's face's offset (`ball` `None`) proves
/// nothing, and the end section is judged as on main. So does a failure of the test itself
/// (a topology query, the tangency test or an evaluation): main judged the end section
/// without it, so it is `false`, not a bare error main never reached.
///
/// # Errors
/// Those `SolidError::is_unported_or_cancelled` passes on (cancellation, unported callees,
/// unavailable face trims, a spent certificate budget) only.
fn leaves_across_tangent_edge_at(
    k: &Kernel,
    target: &mut Brep,
    intervals: &[CurveInterval<FilletClassObject>],
    curve: &Curve,
    face: FaceId,
    ball: Option<(&Surface, f64)>,
    at: VertexId,
    tangency_tol: f64,
) -> Result<bool> {
    match tangent_leave_proven(k, target, intervals, curve, face, ball, at, tangency_tol) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
        ok => ok,
    }
}

/// The ball over the rail's face `face` for [`leaves_across_tangent_edge_at`]: the base
/// surface of `solver`'s offset of that face and its offset distance. `None` where the
/// solver has no rail on `face`, no offset surface for it, or a lookup fails: the roll-over
/// is then unproven and the end section is judged as on main.
///
/// # Errors
/// Those `SolidError::is_unported_or_cancelled` passes on (cancellation, unported callees,
/// unavailable face trims, a spent certificate budget) only.
fn ball_over_face(
    target: &Brep,
    solver: &FilletSolver,
    face: FaceId,
) -> Result<Option<(Surface, f64)>> {
    let lookup = || -> Result<Option<(Surface, f64)>> {
        for j in 0..2 {
            let Some(seu) = solver.edgeuse(j)? else {
                continue;
            };
            if eu::face(target, seu)? != Some(face) {
                continue;
            }
            if let Some(slot) = solver.surface(j)? {
                return Ok(Some((
                    slot.surface.base_surface().clone(),
                    slot.surface.offset_distance(),
                )));
            }
        }
        Ok(None)
    };
    match lookup() {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        ok => ok,
    }
}

/// The test of [`leaves_across_tangent_edge_at`], `false` where it proves nothing.
///
/// # Errors
/// Those of the topology queries, of the tangency test and of the surface evaluations.
fn tangent_leave_proven(
    k: &Kernel,
    target: &mut Brep,
    intervals: &[CurveInterval<FilletClassObject>],
    curve: &Curve,
    face: FaceId,
    ball: Option<(&Surface, f64)>,
    at: VertexId,
    tangency_tol: f64,
) -> Result<bool> {
    for ivl in intervals {
        if ivl.mid.point_class() != PointClassType::Unknown {
            continue;
        }
        for (pc, t) in [
            (&ivl.start, ivl.interval.min()),
            (&ivl.end, ivl.interval.max()),
        ] {
            if pc.point_class() != PointClassType::Edge {
                continue;
            }
            let Some(o) = pc.object() else {
                continue;
            };
            let EntityRef::Edge(e) = o.target_entity()? else {
                continue;
            };
            if !edge::vertices(target, e, None)?.contains(&Some(at)) {
                continue;
            }
            if !test_manifold_tangent_rollover(k, target, e, tangency_tol)?.0 {
                continue;
            }
            let folds = match ball {
                Some(ball) => {
                    ball_folds_beyond(k, target, e, face, ball, curve.evaluate_point(k, t)?)?
                }
                None => None,
            };
            if folds == Some(false) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the ball, offset `ball.1` along the natural normal of the rail's face's surface
/// `ball.0`, cannot touch the face across tangent edge `e` from `face` at the crossing `x`:
/// the face beyond's offset by it folds or collapses there (see
/// [`leaves_across_tangent_edge_at`]). `Some(true)` where it folds, `Some(false)` where every
/// factor is positive (the ball rolls onto the face beyond), `None` where the crossing proves
/// neither: no face or surface beyond, a drop that fails, an evaluation that fails there (a
/// pole or an apex of the face beyond on the tangent edge), or a factor that is NaN.
///
/// # Errors
/// Cancellation and unported callees only; any other failure of the drops and evaluations
/// at the crossing is `None`.
fn ball_folds_beyond(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    face: FaceId,
    ball: (&Surface, f64),
    x: Point3,
) -> Result<Option<bool>> {
    match fold_factors_beyond(k, target, e, face, ball, x) {
        Ok(Some(factors)) => Ok(if factors.iter().any(|&f| f <= 0.0) {
            Some(true)
        } else if factors.iter().all(|&f| f > 0.0) {
            Some(false)
        } else {
            None
        }),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(None) | Err(_) => Ok(None),
    }
}

/// The factors `1 - d_b k_i` of [`ball_folds_beyond`] at the crossing `x`, `None` where the
/// face beyond, its surface or a drop onto either surface is missing.
///
/// # Errors
/// Those of the topology queries, the drops and the evaluations.
fn fold_factors_beyond(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    face: FaceId,
    (base, d): (&Surface, f64),
    x: Point3,
) -> Result<Option<[f64; 2]>> {
    let Some(beyond) = edge::faces(target, e, None)?
        .into_iter()
        .find(|f| *f != face)
    else {
        return Ok(None);
    };
    let Some(surface) = crate::topology::face::p2::surface(target, beyond)? else {
        return Ok(None);
    };
    let on_f = base.drop_point::<NoObject>(
        k,
        x,
        &base.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    let on_b = surface.drop_point::<NoObject>(
        k,
        x,
        &surface.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    if !on_f.success || !on_b.success {
        return Ok(None);
    }
    let n_f = base.evaluate_normal(k, on_f.result_uv, Side::Left, Side::Left)?;
    let n_b = surface.evaluate_normal(k, on_b.result_uv, Side::Left, Side::Left)?;
    let g = surface.evaluate_geometric(k, on_b.result_uv, Side::Left, Side::Left)?;
    let d_b = if n_f.dot(n_b) < 0.0 { -d } else { d };
    Ok(Some([
        1.0 - d_b * g.principle_curvature1,
        1.0 - d_b * g.principle_curvature2,
    ]))
}

/// Whether a rail, classified against its face (`intervals`), runs past the far end of its side
/// (each end along the side's `run`) and off the face there into the air: a run off the face
/// that leaves it across the face's boundary at such an end (that vertex, or an edge from it)
/// and whose middle lies outside the body's material. A run off the face elsewhere (the rail
/// continued past the part's far side) is none of this end's. Nor is a round's (`round`) past a
/// far end where the end face `g` runs on smoothly ([`runs_on_smoothly_at`]): the wall beyond ends
/// the round there, whether or not the rail meets `g`'s own surface (#38050). A chamfer's is: the
/// corner's End does not close a chamfer across that smooth edge (its result is an open body), and
/// the overflow, trimmed at the creases, does.
fn rail_leaves_face_into_air_past(
    k: &Kernel,
    target: &mut Brep,
    curve: &Curve,
    intervals: &[CurveInterval<FilletClassObject>],
    run: &[(EdgeId, VertexId)],
    g: FaceId,
    round: bool,
    tangency_tol: f64,
) -> Result<bool> {
    for ivl in intervals {
        if ivl.mid.point_class() != PointClassType::Unknown {
            continue;
        }
        let mut far_ends: Vec<VertexId> = Vec::new();
        for pc in [&ivl.start, &ivl.end] {
            let ends = match pc.object().map(FilletClassObject::target_entity) {
                Some(Ok(EntityRef::Edge(e))) => {
                    let (a, b) = edge::start_end_vertices(target, e)?;
                    [a, b]
                }
                Some(Ok(EntityRef::Edgeuse(use_))) => match eu::edge(target, use_)? {
                    Some(e) => {
                        let (a, b) = edge::start_end_vertices(target, e)?;
                        [a, b]
                    }
                    None => [None, None],
                },
                Some(Ok(EntityRef::Vertex(v))) => [Some(v), None],
                _ => [None, None],
            };
            far_ends.extend(
                ends.into_iter()
                    .flatten()
                    .filter(|v| run.iter().any(|(_, far)| far == v)),
            );
        }
        if far_ends.is_empty() {
            continue;
        }
        let at = curve.evaluate_point(k, 0.5 * (ivl.interval.min() + ivl.interval.max()))?;
        if crate::blend::fillet_overflow::in_material(k, target, at)?.0 {
            continue;
        }
        for far in far_ends {
            if !(round && runs_on_smoothly_at(k, target, run, far, g, tangency_tol)?) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether end face `g` runs on smoothly at vertex `at`, the far end of the side's `run`: every
/// other edge of `g` there joins it to one face tangent to it, as the half cylinder at a slot's
/// end runs on into the slot's flat wall. Such a continuation belongs to the corner's global
/// merge, as in [`boundary_requires_cut`].
fn runs_on_smoothly_at(
    k: &Kernel,
    target: &mut Brep,
    run: &[(EdgeId, VertexId)],
    at: VertexId,
    g: FaceId,
    tangency_tol: f64,
) -> Result<bool> {
    let mut smooth = false;
    for e in vertex::edges(target, at, None)? {
        if run.iter().any(|(r, _)| *r == e) {
            continue;
        }
        let faces = edge::faces(target, e, None)?;
        if !faces.contains(&g) {
            continue;
        }
        if faces.len() != 2 || !test_manifold_tangent_rollover(k, target, e, tangency_tol)?.0 {
            return Ok(false);
        }
        smooth = true;
    }
    Ok(smooth)
}

/// Not the fork's (SolidCraft #27668): a rail of a convex blend that runs off its face past
/// the far end of the face's side at an Nx1 end of mixed convexity
/// ([`FilletSolver::mixed_end_runs_with_ops`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixedEndRun {
    /// The rail's face.
    pub face: FaceId,
    /// The far end of the side the rail runs past: the rail of the largest blend that
    /// stays on the face passes through it.
    pub past: Point3,
    /// Whether the rail meets the end face's plane past that far end by more than the
    /// solver's tolerance; else it meets it there to within the tolerance (at the face's
    /// corner: the rail of the largest blend that stays on the face, or a hair past it).
    pub clear: bool,
    /// Whether the rail then lies inside the body's material: where it meets the end
    /// face's plane, when `clear`; else just past the far end on the side's line (ten
    /// tolerances on). Otherwise it is on the body's boundary or outside it.
    pub into_material: bool,
}

impl FilletSolver {
    /// Not the fork's (SolidCraft #27668): the rails of a convex blend that, at an Nx1 end of
    /// mixed convexity on a planar end face, run off their face past the far end of its
    /// side before they reach that end face.
    ///
    /// At such an end the filleted edge is convex and the side edge of one of its faces F
    /// is concave: the end face G hangs from F on the void's side (a window's side wall
    /// under its ceiling), and the End caps the blend on G's plane continued into the
    /// material, between the rail's crossing of the side edge and the vertex.
    /// [`FilletSolver::end_sections_fit_their_faces_with_ops`] judges no such end (the
    /// corner does not take the end face as it is), and `RailsFitTheirFaces` passes a run
    /// off F that leaves it on or beyond the end's cross section as the End's to trim. So
    /// a rail that reaches no edge of the side's run, and meets G's plane past the run's
    /// far end, was judged by neither: another boundary of F stopped the face short of G's
    /// plane there. Where the rail meets G's plane inside the body
    /// ([`MixedEndRun::into_material`]: the boundary is the top edge of a second wall
    /// hanging from F), the blend overflows F into the material, as a run off F between
    /// the edge's ends does: the executive builds it on F continued and trims it in place
    /// (a chamfer), or refuses it (a round, whose face would meet F's continuation
    /// tangentially). Elsewhere the rail left the body (past F's far edge).
    ///
    /// A rail that meets G's plane at the run's far end to within the tolerance
    /// (`clear` false) is listed too, with what lies just past that end: it is the rail of
    /// the largest blend that stays on F there, which the End may build or not; the
    /// executive overflows nothing for it, and only names its size where the build fails.
    ///
    /// Only a planar end face is judged (its plane cuts the open end).
    ///
    /// # Errors
    /// Missing rails, faces, edge uses or curves; those of the classifications, the
    /// concavity and tangency tests, the intersection and the corner lookup.
    pub fn mixed_end_runs_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
    ) -> Result<Vec<MixedEndRun>> {
        let mut runs = Vec::new();
        let fil_eu = solver.solver().edgeuse(0)?.ok_or_else(|| {
            SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index: 0 })
        })?;
        let fil_edge = eu::edge(target, fil_eu)?.ok_or_else(|| {
            SolidError::blend_at(
                OP,
                BlendFailure::EdgeUseWithoutEdge,
                EntityRef::Edgeuse(fil_eu),
            )
        })?;
        if !edge_bounds_material(target, fil_edge)? || is_concave_edge(k, target, fil_edge)? {
            return Ok(runs);
        }
        let approx_tol = solver.solver().this_approx_tol_3d();
        let tangency_tol = solver.solver().tangency_tolerance;
        let (start, end) = edge::start_end_vertices(target, fil_edge)?;
        for id in solver.solver().fillet_geoms() {
            if fillets.geom(id)?.fillet_geom_type() != FilletGeomType::Default {
                continue;
            }
            for v in [start, end].into_iter().flatten() {
                let is_nx1 = match context.corner_of_vertex(v)? {
                    Some(c) => context.corner_blend_tests(c)?.1,
                    None => false,
                };
                let vertex_edges = vertex::edges(target, v, None)?;
                if !is_nx1 || vertex_edges.len() != 3 {
                    continue;
                }
                let v_point = vertex::point(target, v)?;
                for ii in 0..2 {
                    let rail = fillets.geom(id)?.rail(ii).ok_or_else(|| {
                        SolidError::blend_solver(
                            OP,
                            SolverFailure::FilletGeomWithoutRail {
                                fillet_geom: id,
                                side: ii,
                            },
                        )
                    })?;
                    let face = fillets.fillet_edge(rail)?.original_face().ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailWithoutFace { rail })
                    })?;
                    // the rail's face's side edge at the vertex, and the end face beyond it
                    let mut side = None;
                    for &e in &vertex_edges {
                        let faces = edge::faces(target, e, None)?;
                        if e != fil_edge && faces.len() == 2 && faces.contains(&face) {
                            let other = faces.iter().copied().find(|&f| f != face);
                            side = other.map(|g| (e, g));
                        }
                    }
                    let Some((side, end_face)) = side else {
                        continue;
                    };
                    // the mixed side: concave under a convex blend, and sharp
                    if !is_concave_edge(k, target, side)?
                        || test_manifold_tangent_rollover(k, target, side, tangency_tol)?.0
                    {
                        continue;
                    }
                    let Some(normal) = plane_normal(k, target, end_face)? else {
                        continue;
                    };
                    let curve = edge::curve(fillets.brep(), rail)?
                        .ok_or_else(|| {
                            SolidError::blend(
                                OP,
                                BlendFailure::FilletSetUpInvalid(FilletSetUp::RailCurve),
                            )
                        })?
                        .clone();
                    let primary = eu::primary_edgeuse(fillets.brep(), rail)?.ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                    })?;
                    let mate = eu::mate(fillets.brep(), primary)?.ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                    })?;
                    let run = side_run(target, side, v)?;
                    let mut cc = CurveClassification::new(k);
                    cc.reset(
                        k,
                        &ResetOptions {
                            curve: Some(context.rail_curve(rail)),
                            interval: Some(curve.natural_interval()),
                            uv_curve: context.rail_mate_uv_curve(fillets.brep(), mate),
                            zone_tol_3d: approx_tol,
                            ..ResetOptions::default()
                        },
                    )?;
                    let attached = fillets.fillet_edge_mut(rail)?.curve_class.replace(cc);
                    let classified = fillets.with_rail_classification(rail, |pseudo, cc| {
                        context.classify(k, target, pseudo, face, cc)
                    });
                    let intervals = fillets
                        .fillet_edge(rail)?
                        .curve_class()
                        .map(|cc| cc.intervals().to_vec());
                    fillets.fillet_edge_mut(rail)?.curve_class = attached;
                    classified?;
                    let intervals = intervals
                        .ok_or_else(|| SolidError::blend_null_defect(OP, LENT_CLASSIFICATION))?;
                    // the side's far end, where its faces stop meeting each other
                    let Some(&(_, far)) = run.last() else {
                        continue;
                    };
                    // a rail that reaches the side short of that end (an edge of its run, or
                    // a vertex of one) ends there, as the End builds it
                    let mut reaches_side = false;
                    let mut reaches_far = false;
                    let mut leaves_face = false;
                    for ivl in &intervals {
                        leaves_face |= ivl.mid.point_class() == PointClassType::Unknown;
                        for pc in [&ivl.start, &ivl.end] {
                            match (pc.point_class(), pc.object()) {
                                (PointClassType::Edge, Some(o)) => {
                                    if let Ok(EntityRef::Edge(e)) = o.target_entity() {
                                        reaches_side |= run.iter().any(|(r, _)| *r == e);
                                    }
                                }
                                (PointClassType::Vertex, Some(o)) => {
                                    if let Ok(EntityRef::Vertex(w)) = o.target_entity() {
                                        reaches_far |= w == far;
                                        reaches_side |= w != far
                                            && (w == v || run.iter().any(|(_, f)| *f == w));
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if reaches_side {
                        continue;
                    }
                    let past = vertex::point(target, far)?;
                    let axis = past - v_point;
                    let len = axis.length();
                    if len <= approx_tol {
                        continue;
                    }
                    let axis = axis / len;
                    let crossing = rail_at_end_plane(k, &curve, v_point, normal, approx_tol)?;
                    let along = crossing.map(|x| (x - v_point).dot(axis));
                    let clear = leaves_face && along.is_some_and(|a| a > len + approx_tol);
                    let at_end =
                        reaches_far || along.is_some_and(|a| (a - len).abs() <= approx_tol);
                    let probe = match crossing {
                        Some(x) if clear => x,
                        _ if at_end => past + axis * (10.0 * approx_tol),
                        _ => continue,
                    };
                    let into_material =
                        crate::blend::fillet_overflow::in_material(k, target, probe)?.0;
                    runs.push(MixedEndRun {
                        face,
                        past,
                        clear,
                        into_material,
                    });
                }
            }
        }
        Ok(runs)
    }

    /// The fork's `SmFilletSolver::EndSectionsFitTheirFaces` (tangency-labs/smlib
    /// `a307480`): whether the fillet's end section at each Nx1 end lies on the end
    /// face (`false` when it runs off it). Where a convex blend's section leaves a
    /// planar end face past a side run's far vertex that has a corner, and the
    /// boundary there needs the cut, it also returns that vertex and the rail's face:
    /// the first such end only, the other end's is not reported.
    ///
    /// At a vertex of three edges where only this edge is filleted (an Nx1 corner) the
    /// fillet ends on the third face E, the end face: its end section is where the
    /// fillet's surface meets E's, from rail 0's crossing of its side edge (the edge of
    /// its face and E at the vertex) to rail 1's. Where E is narrower than the fillet and
    /// something stands on it next to the vertex (a lip on a shelled box's rim, the
    /// section running under the lip's foot: off E across a concave edge of it), the
    /// fillet overflows its end face. A material-removing blend whose section crosses a
    /// sharp convex edge of planar E is cut by the same construction, clipped to the body beyond
    /// E. A tangent continuation keeps the corner's global merge. The section is the
    /// surfaces' exact intersection between the two crossings, classified against E.
    /// Judged only where the corner
    /// takes the end face as it is: both side edges of the filleted edge's convexity,
    /// neither tangent.
    ///
    /// # Errors
    /// Missing rails, faces, edge uses or surfaces (upstream dereferences them); `SM_ERR`
    /// when a crossing does not drop onto the section within ten times the solver's
    /// tolerance, unless the section leaves it along the side edge there
    /// ([`leaves_along_side`]); those of the classifications, the concavity and tangency tests, the
    /// intersection and the corner lookup.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub fn end_sections_fit_their_faces_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
    ) -> Result<(bool, Option<(VertexId, FaceId)>)> {
        let mut fit = true;
        let mut past_corner = None;
        let fil_eu = solver.solver().edgeuse(0)?.ok_or_else(|| {
            SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index: 0 })
        })?;
        let fil_edge = eu::edge(target, fil_eu)?.ok_or_else(|| {
            SolidError::blend_at(
                OP,
                BlendFailure::EdgeUseWithoutEdge,
                EntityRef::Edgeuse(fil_eu),
            )
        })?;
        // A sheet's edge bounds no material: no end section can run off its end face under
        // material, and there is no body to subtract an overflow from, so the corner trims
        // the fillet as it does any other (not the fork's, whose `IsConcaveEdge` fails there,
        // and the fillet with it).
        if !edge_bounds_material(target, fil_edge)? {
            return Ok((true, None));
        }
        let concave = is_concave_edge(k, target, fil_edge)?;
        let approx_tol = solver.solver().this_approx_tol_3d();
        let ang_tol = solver.solver().this_ang_tol_rad();
        let tangency_tol = solver.solver().tangency_tolerance;
        for id in solver.solver().fillet_geoms() {
            if !fit {
                break;
            }
            if fillets.geom(id)?.fillet_geom_type() != FilletGeomType::Default {
                continue;
            }
            let fillet_surface = fillets
                .geom(id)?
                .fillet_surface(None)?
                .ok_or_else(|| {
                    SolidError::blend_solver(
                        OP,
                        SolverFailure::FilletGeomWithoutSurface { fillet_geom: id },
                    )
                })?
                .clone();
            let (start, end) = edge::start_end_vertices(target, fil_edge)?;
            for v in [start, end] {
                let v = v.ok_or_else(|| {
                    SolidError::blend_solver(
                        OP,
                        SolverFailure::EdgeWithoutVertex { edge: fil_edge },
                    )
                })?;
                let corner = context.corner_of_vertex(v)?;
                let vertex_edges = vertex::edges(target, v, None)?;
                // the fork's IsEndOnEndFace() (53c47b8; WR-697): the Nx1 corner pinned
                let is_nx1 = match corner {
                    Some(c) => context.corner_blend_tests(c)?.1,
                    None => false,
                };
                if !is_nx1 || vertex_edges.len() != 3 {
                    continue;
                }
                let v_point = vertex::point(target, v)?;
                // each rail's side edge at the vertex and the end face they share, settled for
                // both rails before either rail's crossing is judged: the end is judged only
                // where the corner takes the end face as it is (#30373)
                let Some((sides, shared_end)) = end_face_sides(
                    k,
                    target,
                    fillets,
                    id,
                    fil_edge,
                    &vertex_edges,
                    concave,
                    tangency_tol,
                )?
                else {
                    continue;
                };
                let end_face = Some(shared_end);
                // where each rail crosses its side edge
                let mut cross = [Point3::default(); 2];
                let mut both = true;
                for (ii, cross_at) in cross.iter_mut().enumerate() {
                    if !both {
                        break;
                    }
                    let rail = fillets.geom(id)?.rail(ii).ok_or_else(|| {
                        SolidError::blend_solver(
                            OP,
                            SolverFailure::FilletGeomWithoutRail {
                                fillet_geom: id,
                                side: ii,
                            },
                        )
                    })?;
                    let curve = edge::curve(fillets.brep(), rail)?
                        // a rail edge with no curve is [`FilletSetUp::RailCurve`]
                        .ok_or_else(|| SolidError::blend(OP, BlendFailure::FilletSetUpInvalid(FilletSetUp::RailCurve)))?
                        .clone();
                    let face = fillets.fillet_edge(rail)?.original_face().ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailWithoutFace { rail })
                    })?;
                    let primary = eu::primary_edgeuse(fillets.brep(), rail)?.ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                    })?;
                    let mate = eu::mate(fillets.brep(), primary)?.ok_or_else(|| {
                        SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                    })?;
                    let Some(&side) = sides.get(ii) else {
                        both = false;
                        continue;
                    };
                    // the rail's crossing of the side nearest the vertex: of the side edge
                    // or of an edge it runs on into (a side split by a seam is one side)
                    let run = side_run(target, side, v)?;
                    let mut cc = CurveClassification::new(k);
                    cc.reset(
                        k,
                        &ResetOptions {
                            curve: Some(context.rail_curve(rail)),
                            interval: Some(curve.natural_interval()),
                            uv_curve: context.rail_mate_uv_curve(fillets.brep(), mate),
                            zone_tol_3d: approx_tol,
                            ..ResetOptions::default()
                        },
                    )?;
                    let attached = fillets.fillet_edge_mut(rail)?.curve_class.replace(cc);
                    let classified = fillets.with_rail_classification(rail, |pseudo, cc| {
                        context.classify(k, target, pseudo, face, cc)
                    });
                    let intervals = fillets
                        .fillet_edge(rail)?
                        .curve_class()
                        .map(|cc| cc.intervals().to_vec());
                    fillets.fillet_edge_mut(rail)?.curve_class = attached;
                    classified?;
                    let intervals = intervals
                        .ok_or_else(|| SolidError::blend_null_defect(OP, LENT_CLASSIFICATION))?;
                    let mut nearest = BIG_DOUBLE;
                    for ivl in &intervals {
                        for (pc, t) in [
                            (&ivl.start, ivl.interval.min()),
                            (&ivl.end, ivl.interval.max()),
                        ] {
                            let on_side = pc.point_class() == PointClassType::Edge
                                && match pc.object() {
                                    Some(o) => {
                                        matches!(o.target_entity(), Ok(EntityRef::Edge(e)) if run.iter().any(|(r, _)| *r == e))
                                    }
                                    None => false,
                                };
                            if !on_side {
                                continue;
                            }
                            let at = curve.evaluate_point(k, t)?;
                            let dist = at.distance(v_point);
                            if dist < nearest {
                                nearest = dist;
                                *cross_at = at;
                            }
                        }
                    }
                    if nearest == BIG_DOUBLE {
                        // The rail crosses no side edge at the vertex because it runs
                        // past the side edge's far end P
                        // (where it meets the end face's plane, the end section's start,
                        // projects past P on the side edge's line), and the end face has a
                        // boundary requiring a cut at P: the end section lies past that face.
                        // Its plane cuts the removal region, and subtraction clips it to the
                        // body. Tangent continuations keep the corner's global merge.
                        // A rail that crosses no side edge because its face runs on past
                        // the end face (the side edge
                        // leaves the vertex the other way) is short of the vertex there, not
                        // past P (#17710).
                        // P is each end along the side's run: a side split only by a seam
                        // (the joint of a tube, split by the tube's seam) has no end at the
                        // split, and the run's next edge there is the side, not something
                        // standing on the end face (#16654).
                        if let Some(g) = end_face {
                            // a planar end face cuts by its plane; one that continues
                            // exactly as itself (a cylinder, cone, sphere or torus) by its
                            // surface continued (not the fork's, which judges no end face
                            // that is not planar); any other is not judged
                            let end_normal = plane_normal(k, target, g)?;
                            let crossing = match end_normal {
                                Some(normal) => {
                                    rail_at_end_plane(k, &curve, v_point, normal, approx_tol)?
                                }
                                None => {
                                    rail_at_end_surface(k, target, g, &curve, v_point, approx_tol)?
                                }
                            };
                            // Not the fork's: a convex blend's rail that leaves its face into the
                            // air before it meets the end face's surface at all (a chamfer
                            // between two chamfered notches, its rail on the notch's wall
                            // running out through the part's rim past the narrow tooth there)
                            // has no end section for the End to cap: it overflows its face as a
                            // run off it between the edge's ends does, and is built as a cliff
                            // overflow, trimmed at its creases. Where the end face runs on
                            // smoothly past the side's end, a round's End is capped by the face
                            // beyond too, and nothing overflows (#38050).
                            if crossing.is_none()
                                && !concave
                                && rail_leaves_face_into_air_past(
                                    k,
                                    target,
                                    &curve,
                                    &intervals,
                                    &run,
                                    g,
                                    solver.solver().chamfer.is_none(),
                                    tangency_tol,
                                )?
                            {
                                fit = false;
                            }
                            // the ball over the rail's face: its surface and the solver's
                            // offset of it (#15767)
                            let ball_slot = ball_over_face(target, solver.solver(), face)?;
                            for &(_, far) in &run {
                                // a curved end face's run end where another blend of this
                                // session ends (a corner's vertex) is where the two blends'
                                // bands meet past their free ends: theirs to build in turns
                                // (#22798, a sphere-trimmed block's top), not an open end the
                                // end face's surface cuts (#26203)
                                if end_normal.is_none() && context.corner_of_vertex(far)?.is_some()
                                {
                                    continue;
                                }
                                // #15767: a rail that leaves its face across a smooth edge
                                // ending at P rolls on over that edge onto the face beyond
                                // (`RailsFitTheirFaces`' rollover, `ProcessRollOver`): its
                                // crossing past P is the rail continued on its face's
                                // surface, not the rolled rail, and judges no end section
                                if leaves_across_tangent_edge_at(
                                    k,
                                    target,
                                    &intervals,
                                    &curve,
                                    face,
                                    ball_slot.as_ref().map(|(base, d)| (base, *d)),
                                    far,
                                    tangency_tol,
                                )? {
                                    continue;
                                }
                                let p = vertex::point(target, far)?;
                                if let Some(x) = crossing.filter(|x| {
                                    crossing_past_side_edge_end(*x, v_point, p, approx_tol)
                                }) {
                                    // Past P can run into an L-shaped end face instead of
                                    // leaving it. Only an off-face crossing admits the new
                                    // convex cut; concave boundaries keep their existing rule.
                                    let convex_off_face = !concave && {
                                        let mut pc =
                                            PointClassification::<EntityRef>::new(approx_tol);
                                        point_3d_classify(
                                            k,
                                            target,
                                            g,
                                            x,
                                            approx_tol,
                                            true,
                                            &mut pc,
                                            Point3dClassifyOptions::default(),
                                        )?;
                                        pc.point_class() == PointClassType::Unknown
                                    };
                                    if boundary_requires_cut_at(
                                        k,
                                        target,
                                        &run,
                                        far,
                                        g,
                                        convex_off_face,
                                        tangency_tol,
                                    )? {
                                        fit = false;
                                        if past_corner.is_none()
                                            && end_normal.is_some()
                                            && convex_off_face
                                            && context.corner_of_vertex(far)?.is_some()
                                        {
                                            past_corner = Some((far, face));
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                        both = false;
                    }
                }
                let Some(end_face) = end_face.filter(|_| both) else {
                    continue;
                };
                let Some(end_surface) = crate::topology::face::p2::surface(target, end_face)?
                else {
                    continue;
                };
                let end_surface = end_surface.clone();
                // the end section, and whether the end face holds it
                let curves = end_section(
                    k,
                    [&fillet_surface, &end_surface],
                    cross,
                    approx_tol,
                    ang_tol,
                )?;
                let section = curves.curve_3d.ok_or_else(|| {
                    SolidError::blend_null_defect(
                        OP,
                        "the end section's intersection succeeded without a 3D curve: \
                             `srf_srf_intersection` returns its 3D curve on every success",
                    )
                })?;
                // the section from one crossing to the other (the intersection may run
                // on past them)
                let mut ends = [0.0; 2];
                for ((p, at), &side) in cross.iter().zip(ends.iter_mut()).zip(&sides) {
                    let dropped = section.drop_point(
                        k,
                        &section.natural_interval(),
                        *p,
                        None,
                        BIG_DOUBLE,
                        None,
                        SolverOperation::Minimize,
                    )?;
                    if !dropped.success {
                        return Err(SolidError::blend_solver(
                            OP,
                            SolverFailure::CrossingDoesNotDropOnEndSection,
                        ));
                    }
                    let limit = 10.0 * approx_tol;
                    if dropped.distance > limit
                        && !leaves_along_side(
                            k,
                            target,
                            &fillet_surface,
                            &side_run(target, side, v)?,
                            [*p, section.evaluate_point(k, dropped.parameter)?],
                            limit,
                        )?
                    {
                        return Err(SolidError::blend_solver(
                            OP,
                            SolverFailure::CrossingOffEndSection {
                                distance: dropped.distance,
                                limit,
                            },
                        ));
                    }
                    *at = dropped.parameter;
                }
                let between =
                    Extent1d::from_min_max(smos_min(ends[0], ends[1]), smos_max(ends[0], ends[1]));
                let intervals = context.classify_free_curve(
                    k,
                    target,
                    fillets.brep(),
                    end_face,
                    &section,
                    between,
                    curves.uv_curve2.as_ref(),
                    approx_tol,
                )?;
                let n = intervals.len();
                for (j, ivl) in intervals.iter().enumerate() {
                    if !fit {
                        break;
                    }
                    if ivl.mid.point_class() != PointClassType::Unknown {
                        continue;
                    }
                    // The section's ends lie on the side edges: a first or last run off the
                    // face no longer than the classification's intersection tolerance against
                    // the boundary entity it meets (`approx_tol + entity_tol`, matching
                    // `curve_class::p9::edge_solutions`) is its end on that edge.
                    if j == 0 || j + 1 == n {
                        let a = section.evaluate_point(k, ivl.interval.min())?;
                        let b = section.evaluate_point(k, ivl.interval.max())?;
                        let mut boundary_zone = 0.0_f64;
                        for pc in [&ivl.start, &ivl.end] {
                            match (pc.point_class(), pc.object()) {
                                (PointClassType::Edge, Some(o)) => {
                                    if let Ok(EntityRef::Edge(e)) = o.target_entity() {
                                        let zone = target.edge(e)?.tolerance;
                                        if zone.is_finite() && zone > boundary_zone {
                                            boundary_zone = zone;
                                        }
                                    }
                                }
                                (PointClassType::Vertex, Some(o)) => {
                                    if let Ok(EntityRef::Vertex(v)) = o.target_entity() {
                                        let zone = target.vertex(v)?.tolerance;
                                        if zone.is_finite() && zone > boundary_zone {
                                            boundary_zone = zone;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        let end_tol = if boundary_zone > 0.0 {
                            xsect_tol_3d_from_zones(k, boundary_zone, approx_tol)
                        } else {
                            approx_tol
                        };
                        if a.distance(b) <= end_tol {
                            continue;
                        }
                    }
                    // The same boundary event as a rail past its side edge's far end:
                    // the end face no longer holds the section, so its plane cuts the
                    // removal region and the body clips it at the boundary beyond.
                    let mut leaves = false;
                    for pc in [&ivl.start, &ivl.end] {
                        if pc.point_class() != PointClassType::Edge {
                            continue;
                        }
                        let Some(o) = pc.object() else {
                            continue;
                        };
                        let EntityRef::Edge(e) = o.target_entity()? else {
                            return Err(SolidError::blend_solver(
                                OP,
                                SolverFailure::ClassificationEdgePointNotOnEdge,
                            ));
                        };
                        if boundary_requires_cut(k, target, e, end_face, !concave, tangency_tol)? {
                            leaves = true;
                        }
                    }
                    if leaves {
                        fit = false;
                    }
                }
            }
        }
        Ok((fit, past_corner))
    }
}
