//! B-rep region/orientation queries and vertex/edge construction.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`find_infinite_region`] | `SmBrep::FindInfiniteRegion` |
//! | [`orient_sheet_surfaces`], [`OrientSheetNote`] | `SmBrep::OrientSheetSurfaces` |
//! | [`make_shell_vertex`], [`make_shell_vertex_with_kernel_context`] | `SmBrep::MakeShellVertex` |
//! | [`make_vertex_loop`] | `SmBrep::MakeVertexLoop` |
//! | [`make_vertex_split_edge`], [`make_vertex_split_edge_with_kernel_context`] | `SmBrep::MakeVertexSplitEdge` |
//! | [`make_edge_in_face_with_vu`], [`drop_edge_curve`] | `SmBrep::MakeEdgeInFaceWithVU` |
//!
//! Deviations: typed ids replace pointers; notification storage and geometry
//! identities are caller-owned. Kernel-context entrypoints bind those stores to
//! the actual kernel context at notification sites; legacy environments retain
//! their external context, including null. Editing state is part 1's `Brep::editing_enabled`.
//! Ordinary split failures retain the nearby vertex alongside their status. Not upstream:
//! the split's near-end test is its own function, which the split calls and [`split_lands`]
//! answers as a query (no edit, no notification), so a caller asking where a cut falls and
//! the split always agree. All six
//! owned bodies are present; individual dependency calls defer to their owners.
//! `FindInfiniteRegion` retries a failed `SmShell::RayFire` as upstream, but propagates
//! errors that have no upstream status (unported, stale id, pending preparation, any
//! port invariant such as B-rep cache owner/handle resolution) instead of treating them
//! as a missed ray; so does its `SmBrep::RayFire` fallback. Not upstream: where none of its
//! rays finds a region, or the one that does meets a curved face at a glancing angle, the rays
//! that meet the body at a clear angle decide it, unless in the second case a short ray straight at
//! a flat face says the same.
//! Part 1's `add_*_record` appends a face, edge or vertex to its owning list at
//! allocation; native `PostInsert`s later, with no same-kind allocation in between,
//! so the list order matches, but a record allocated before a dependency error stays
//! listed (native leaks it unlisted). Deleted loops and loop uses leave their arenas
//! (`Brep::remove_*_record`), as part 1's deleted vertex uses do. Topology record
//! construction uses the shared arena model (no allocator/debug notifications).
//! Owned geometry arguments are dropped on Rust errors. The shell-to-no-shell
//! retry is a two-pass loop (at most one retry), so there is no recursion. Inner
//! loop transfer errors must decrease the source list length, otherwise return an
//! error instead of looping forever. Incomplete edgeuse pairs and native null
//! dereferences return `InvalidInput`; nonfinite split parameters retain native
//! refusal/output behavior. `OrientSheetSurfaces` returns its native final TRUE
//! status (1), distinct from its early `SM_SUCCESS` (0), as a note with its success
//! ([`OrientSheetNote::Reoriented`]); callers that stop on it use
//! [`OrientSheetNote::into_error`] (status 1). Mutation success paths
//! remain uncertified while part 2 and face notification dependencies defer;
//! passing refusal/projection comparisons do not certify those paths.
//! Not upstream (WR-469, tangency-labs/solidcraft#17985): after `RefreshTolerance`, which
//! keeps a vertex's tolerance as it was, `MakeEdgeInFaceWithVU` grows each end vertex's
//! tolerance to twice the farthest edge end at it (the new edge's end and every other
//! edge's end at the vertex; doubling is exact, so every such end lies within half of it;
//! only if larger), as
//! `UpdateVertexEdgeIntervals` sets it. The pinned C++ leaves gaps up to the full
//! tolerance, which `AssertValid` refuses above half of it.
//! See `WR-469`.
//! Not upstream (WR-527, #1527): on two planes, `MakeEdgeInFaceWithVU` leaves an inner loop whose
//! test point lies outside the new face's outer loop box (at the retry tolerance)
//! in place without classifying it, as the fork's tangency-labs/smlib@60b1c6a; on a
//! cone or cylinder too where the new face's outer loop, lifted across the seam, bounds
//! a disk on its left (winding 0, certified positive area), which keeps the face within
//! the box (not the fork; #14453).
//! Each inner loop it goes on to classify adds one to
//! [`WorkCounters::loops_classified`](crate::kernel::WorkCounters::loops_classified)
//! (the fork's work count, tangency-labs/smlib@edf7414); it changes no result.

use crate::curve::curve::Curve;
use crate::error::topology::TopologyFailure;
use crate::error::{ignore_status, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::object::NotifyOperation;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::BrepQuery;
use crate::query::brep::{self as qbrep, BoundingBoxOptions};
use crate::query::face::p2::FaceClassifyIndex;
use crate::surface::surface::Surface;
use crate::topology::brep::loop_samples::LoopSamples;
use crate::topology::brep::p2::RayFireResult;
use crate::topology::edge;
use crate::topology::vertex;
use crate::topology::vertexuse;
use crate::topology::{
    Brep, EdgeId, FaceId, Loop, LoopId, Loopuse, LoopuseStart, RegionId, ShellId, Vertex, VertexId,
    Vertexuse, VertexuseId, VertexuseOwner,
};
use crate::EntityRef;

/// The operation this module's failures name.
pub const OP: &str = "topology::brep::p9";

/// A topology failure of p9 ([`SolidError::topology`]).
fn failure(cause: TopologyFailure) -> SolidError {
    SolidError::topology(OP, cause)
}

/// A defect ([`TopologyFailure::Defect`]) with the status `status` of the site it replaces.
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, TopologyFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// Identity transport at the actual curve construction event. Legacy callbacks
/// keep their existing domain; Actual receives the original object and live stores.
#[derive(Clone, Copy)]
pub enum CurveIdentity<'a> {
    /// Existing infallible edge/type resolver.
    Legacy(&'a dyn Fn(EdgeId, i64) -> crate::geom::object::ObjectRef),
    /// Existing checked edge/type resolver.
    Checked(&'a dyn Fn(EdgeId, i64) -> Result<crate::geom::object::ObjectRef>),
    /// Checked issuer with the real curve, including a not-yet-installed copy.
    Actual(
        &'a dyn Fn(
            EdgeId,
            &mut Curve,
            &mut edge::NotifyEnv<'_>,
        ) -> Result<crate::geom::object::ObjectRef>,
    ),
}
impl CurveIdentity<'_> {
    pub(crate) fn resolve(
        self,
        edge: EdgeId,
        curve: &mut Curve,
        env: &mut edge::NotifyEnv<'_>,
    ) -> Result<crate::geom::object::ObjectRef> {
        match self {
            Self::Legacy(resolve) => Ok(resolve(edge, curve.type_code())),
            Self::Checked(resolve) => resolve(edge, curve.type_code()),
            Self::Actual(issue) => issue(edge, curve, env),
        }
    }
}

/// Issue the real Curve identity through the caller's retained notification context.
/// No topology key or temporary kernel context substitutes for the geometry slot.
/// # Errors
/// Missing notification context or a geometry identity owned by another context.
pub fn issue_curve_identity(
    _edge: EdgeId,
    curve: &mut Curve,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<crate::geom::object::ObjectRef> {
    let type_code = curve.type_code();
    let context = env.context.as_deref_mut().ok_or_else(|| {
        SolidError::invalid_input(
            OP,
            "curve identity requires the actual notification context",
        )
    })?;
    let key = context.geometry_key(curve.notify_identity_slot())?;
    Ok(crate::geom::object::ObjectRef { type_code, key })
}

/// Outputs of `MakeVertexSplitEdge`, including the endpoint on ordinary failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SplitEdgeOutput {
    /// Whether the operation split the edge (`SM_SUCCESS`). False means `SM_ERR`.
    pub split: bool,
    /// Reused edge and new edge, assigned only on successful completion.
    pub edges: Option<[EdgeId; 2]>,
    /// New split vertex, or the nearby endpoint when the split was refused.
    pub vertex: Option<VertexId>,
}

/// `FindInfiniteRegion`, including its optional shell and bounding box arguments.
///
/// The first call, `GetRegions`, requires the B-rep's native owning-list order.
/// An arena's allocation order cannot substitute for it. Ray selection and its
/// single shell retry follow that individual dependency call. `query` (the B-rep's
/// identities and cache) serves both the shell's ray fires and the B-rep's.
///
/// # Errors
/// Returns the owning unit's `Unported` error, without selecting a guessed region.
pub fn find_infinite_region(
    k: &mut Kernel,
    b: &mut Brep,
    query: &BrepQuery<'_>,
    shell: Option<ShellId>,
    bbox: Option<&crate::geom::extent3d::Extent3d>,
) -> Result<Option<RegionId>> {
    use crate::intersect::point_class::PointClassification;
    use crate::topology::brep_cache::CacheObject;
    use crate::topology::shell::{ShellRayInput, ShellRayState};
    let brep_id = query.identity().brep_id;
    let mut shell_to_test = shell;
    let mut supplied_box = bbox.copied();
    // The native recursive retry drops the optional shell AND bounding box. It
    // can happen only once; this loop preserves its traversal/evaluation order.
    for _ in 0..2 {
        let regions = brep_regions(b)?;
        if let [region] = regions.as_slice() {
            return Ok(Some(*region));
        }
        k.work_counters.add_infinite_region_search();
        let tolerance = b.tolerance();
        let mut state = ShellRayState {
            region: None,
            classification: PointClassification::<CacheObject>::new(tolerance),
        };
        let bounds = match supplied_box {
            Some(bounds) => bounds,
            None => qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?,
        };
        if shell_to_test.is_none() && supplied_box.is_none() && has_offset_screw_wall(b) {
            if let Some(region) = exterior_from_planar_face(k, b, query, &bounds, &regions)? {
                return Ok(Some(region));
            }
        }
        let ray_start = bounds.max() + (bounds.max() - bounds.min()) * 0.5;
        let mut direction = Vec3::new(1.0, 1.0, 1.0);
        let parameters = [0.12345, 0.34567, 0.56789, 0.78912, 0.86571];
        let face_shell = match shell_to_test {
            Some(shell) if b.shell(shell)?.is_faceuse_shell() => Some(shell),
            _ => None,
        };
        if let Some(shell) = face_shell {
            let uses = b.shell(shell)?.get_faceuses()?;
            let mut distance = crate::math::BIG_DOUBLE;
            let mut best_edge = None;
            for pass in 0..2 {
                if pass == 1 && distance != crate::math::BIG_DOUBLE {
                    continue;
                }
                for fu in &uses {
                    let use_ = b.faceuse(*fu)?;
                    let mate = required(use_.mate, "shell faceuse without mate")?;
                    if use_.shell == b.faceuse(mate)?.shell {
                        continue;
                    }
                    let face = required(use_.face, "shell faceuse without face")?;
                    let edges = crate::topology::topology_traverser::face_edges(b, face)?;
                    if edges.is_empty() {
                        return Err(failure(TopologyFailure::NoEdgeToAimAt));
                    }
                    for edge_id in edges {
                        required(
                            b.edge(edge_id)?.curve.as_ref(),
                            "ray target edge without curve",
                        )?;
                        // Preserve short-circuiting of both calls in each pass. IsSeam
                        // may create UV trim curves, so it runs before the curve borrow.
                        let dubious = edge::is_seam(k, b, edge_id)?
                            || required(
                                b.edge(edge_id)?.curve.as_ref(),
                                "ray target edge without curve",
                            )?
                            .has_repeated_end_control_points(k, crate::geom::tol::ZONE_TOL_3D)?;
                        if (pass == 0 && dubious) || (pass == 1 && !dubious) {
                            continue;
                        }
                        let record = b.edge(edge_id)?;
                        let curve =
                            required(record.curve.as_ref(), "ray target edge without curve")?;
                        for parameter in parameters {
                            let point =
                                curve.evaluate_point(k, record.interval.evaluate(parameter))?;
                            let ray = point - ray_start;
                            let squared = ray.length_squared();
                            if squared < distance {
                                best_edge = Some(edge_id);
                                direction = ray;
                                distance = squared;
                            }
                        }
                    }
                }
            }
            direction = ray_direction(direction)?;
            let radius = bounds.sphere_bound().radius;
            let attempt = crate::topology::shell::ray_fire(
                k,
                b,
                brep_id,
                shell,
                query,
                ShellRayInput {
                    start: ray_start,
                    direction,
                    zone_tolerance: tolerance,
                    sphere_bound: Some(radius),
                    state,
                },
            );
            let success = ray_success(&attempt.status)?;
            state = attempt.state;
            if !success {
                let edge_id = best_edge.ok_or_else(|| {
                    Failure::new(OP, TopologyFailure::NoEdgeToAimAt)
                        .with_status(SM_ERR_NULL_POINTER)
                        .into_error()
                })?;
                let record = b.edge(edge_id)?;
                // (a copy: the ray fires may add UV trim curves to the B-rep)
                let curve =
                    required(record.curve.as_ref(), "ray target edge without curve")?.clone();
                let interval = record.interval;
                let point = curve.evaluate_point(k, interval.evaluate(0.789))?;
                let attempt = crate::topology::shell::ray_fire(
                    k,
                    b,
                    brep_id,
                    shell,
                    query,
                    ShellRayInput {
                        start: ray_start,
                        direction: point - ray_start,
                        zone_tolerance: tolerance,
                        sphere_bound: None,
                        state,
                    },
                );
                let success = ray_success(&attempt.status)?;
                state = attempt.state;
                if !success {
                    let point = curve.evaluate_point(k, interval.evaluate(0.189))?;
                    let start = bounds.min() - (bounds.max() - bounds.min()) * 0.5;
                    let attempt = crate::topology::shell::ray_fire(
                        k,
                        b,
                        brep_id,
                        shell,
                        query,
                        ShellRayInput {
                            start,
                            direction: point - start,
                            zone_tolerance: tolerance,
                            sphere_bound: None,
                            state,
                        },
                    );
                    let success = ray_success(&attempt.status)?;
                    state = attempt.state;
                    if !success {
                        shell_to_test = None;
                        supplied_box = None;
                        continue;
                    }
                }
            }
        } else {
            let edges = brep_edges(b)?;
            if edges.is_empty() {
                return Err(failure(TopologyFailure::NoEdgeToAimAt));
            }
            let mut distance = crate::math::BIG_DOUBLE;
            for pass in 0..6 {
                if pass >= 1 && distance != crate::math::BIG_DOUBLE {
                    break;
                }
                for edge_id in &edges {
                    // (not upstream) cooperative cancellation once per edge (solidcore#3247)
                    k.check_cancelled(OP)?;
                    let record = b.edge(*edge_id)?;
                    let curve = required(record.curve.as_ref(), "ray target edge without curve")?;
                    let big_tolerance = record.tolerance > 1.01 * b.tolerance();
                    let repeated =
                        curve.has_repeated_end_control_points(k, crate::geom::tol::ZONE_TOL_3D)?;
                    // IsSeam may create UV trim curves; reborrow the edge afterwards.
                    let seam = edge::is_seam(k, b, *edge_id)?;
                    let record = b.edge(*edge_id)?;
                    let curve = required(record.curve.as_ref(), "ray target edge without curve")?;
                    let approximated = is_intersector_approx(curve)?;
                    let round = if !big_tolerance && !repeated && !seam && !approximated {
                        0
                    } else if !big_tolerance && !repeated && !seam && approximated {
                        1
                    } else if big_tolerance && !repeated && !seam && approximated {
                        2
                    } else if big_tolerance && !repeated && seam && approximated {
                        3
                    } else if repeated {
                        4
                    } else {
                        5
                    };
                    if pass != round {
                        continue;
                    }
                    for parameter in parameters {
                        let point = curve.evaluate_point(k, record.interval.evaluate(parameter))?;
                        let ray = point - ray_start;
                        let squared = ray.length_squared();
                        if squared < distance {
                            direction = ray;
                            distance = squared;
                        }
                    }
                }
            }
            direction = ray_direction(direction)?;
            // (the rays solve on one cache: nothing edits the B-rep in between)
            let mut fire = |b: &mut Brep, start: Point3, direction: Vec3| {
                brep_ray_fire(k, query, b, start, direction, tolerance, &mut state)
            };
            let mut hit = fire(b, ray_start, direction)?.map(|hit| (hit, direction));
            if hit.is_none() {
                // Native retries use edges[0], not the closest sampled edge.
                let edge_id = *required(edges.first(), "missing first ray edge")?;
                let record = b.edge(edge_id)?;
                // (a copy: the ray fires may add UV trim curves to the B-rep)
                let curve =
                    required(record.curve.as_ref(), "ray target edge without curve")?.clone();
                let interval = record.interval;
                let point = curve.evaluate_point(k, interval.evaluate(0.789))?;
                let ray = point - ray_start;
                hit = fire(b, ray_start, ray)?.map(|hit| (hit, ray));
                if hit.is_none() {
                    let point = curve.evaluate_point(k, interval.evaluate(0.189))?;
                    let start = bounds.min() - (bounds.max() - bounds.min()) * 0.5;
                    let ray = point - start;
                    hit = fire(b, start, ray)?.map(|hit| (hit, ray));
                }
            }
            // Not upstream (solidcraft#41128): the three rays aim at edges, and a hit within the
            // tolerance of an edge is read there. An edge whose faces are narrower than the step
            // its sectors are read at (a sliver where a flat touches a spline side) says nothing,
            // and a thin plate turned in its plane puts both starts in that plane, so each ray
            // can end at such an edge. Then the clear rays are the next rays, as after a ray
            // that met a curved face at a glancing angle.
            let Some((hit, ray)) = hit else {
                // A body pressed flat has no inside, and rays that cannot read its faces decide
                // nothing: both stay refused.
                let region = if encloses_nothing(k, b, &edges)? {
                    None
                } else {
                    match region_by_clear_rays(k, query, b, &edges, &parameters, ray_start) {
                        Err(SolidError::FaceTrimsUnavailable { .. }) => None,
                        region => region?,
                    }
                };
                return region
                    .map(Some)
                    .ok_or_else(|| failure(TopologyFailure::RayFoundNoRegion));
            };
            if meets_clearly(k, b, &hit, ray)? == Some(false) {
                // (a body whose walls cross can show a flat face the wrong way round: only a second
                // reading that says the same as the first settles it without a vote)
                if hit.region.is_some()
                    && region_before_a_flat_face(k, query, b, &bounds)? == hit.region
                {
                    return Ok(hit.region);
                }
                if let Some(region) =
                    region_by_clear_rays(k, query, b, &edges, &parameters, ray_start)?
                {
                    return Ok(Some(region));
                }
            }
        }
        return Ok(state.region);
    }
    Err(SolidError::invalid_input(
        OP,
        "infinite region shell retry exceeded its single retry",
    ))
}

/// Use the extra witness only for bodies with an exact offset screw wall.
fn has_offset_screw_wall(b: &Brep) -> bool {
    b.face_list().iter().any(|&face| {
        b.face(face)
            .ok()
            .and_then(|face| face.surface.as_ref())
            .and_then(Surface::procedural_sweep)
            .is_some_and(|definition| definition.sweep.normal_offset_source().is_some())
    })
}

/// Whether `b` has a thread: a wall that keeps the definition of a screw, live or as its label
/// only, as in a body read from a record.
pub(crate) fn has_screw_wall(b: &Brep) -> bool {
    b.face_list().iter().any(|&face| {
        b.face(face)
            .ok()
            .and_then(|face| face.surface.as_ref())
            .and_then(Surface::kept_sweep)
            .is_some_and(|sweep| sweep.screw().is_some())
    })
}

/// Whether a trimmed piece of the curved `surface` is nowhere farther along the unit vector `out`
/// than on its own edges. `false` where that is not known.
///
/// A smooth face is farthest along `out` on an edge, or where `out` is its normal. The normal of a
/// cylinder or cone leans off its axis everywhere but at a cone's tip, so along the axis there is
/// no such point. A patch that runs to a tip there is not known to be: no edge needs to end at it.
///
/// A net's curve of one parameter crosses a plane no more often than its control polygon does (its
/// weights are positive), so where every such polygon only rises along `out`, so does every such
/// curve, and following it from any point of the piece ends on an edge no lower. The weights
/// depend on that parameter alone, so the polygon at any value of the other is a mean of the
/// net's, and rises as they do. So a thread's flank shows it by its turns, with or without its
/// definition, which rises by its pitch as the net does.
#[must_use]
pub fn is_farthest_on_its_edges(surface: &Surface, out: Vec3) -> bool {
    use crate::surface::surface::SurfaceKind;
    let net = match surface.kind() {
        SurfaceKind::Cone(cone) => {
            let form = cone.canonical();
            let axis = form.origin.z_axis();
            let leans = form.semi_angle_deg.abs() < 89.0;
            // the radius where the patch ends along `out`: none at the tip or past it
            let last = if axis.dot(out) > 0.0 {
                cone.top_radius()
            } else {
                cone.bot_radius()
            };
            return leans && axis.cross(out).length() <= 1e-9 && last > 1e-6;
        }
        SurfaceKind::BSpline(net) => net,
        _ => return false,
    };
    // (a definition other than a plain screw about `out` may not rise where its net does)
    let known = surface.kept_sweep().is_none_or(|sweep| {
        sweep.screw().is_some_and(|motion| {
            let axis = motion.axis();
            motion.law().is_none()
                && motion.pitch() != 0.0
                && axis.cross(out).length() <= 1e-9 * axis.length()
        })
    });
    let Ok((rows, columns, points)) = net.control_points() else {
        return false;
    };
    if !known || rows == 0 || columns == 0 {
        return false;
    }
    // each point's height along `out` and its weight
    let rational = net.is_rational();
    let (mut heights, mut places) = (Vec::new(), Vec::new());
    for p in &points {
        let w = if rational { p.w } else { 1.0 };
        let place = Vec3::new(p.x, p.y, p.z) / w;
        let height = place.dot(out);
        if !(w > 0.0 && w.is_finite() && height.is_finite()) {
            return false;
        }
        heights.push((height, w));
        places.push(place);
    }
    // (a side of the net drawn together in one point is a tip, as a cone's)
    let tip = |mut side: Vec<Vec3>| {
        let first = side.pop();
        first.is_some_and(|first| side.iter().all(|&p| (p - first).length() <= 1e-6))
    };
    let row = |i: usize| places.iter().skip(i * columns).take(columns).copied();
    let column = |i: usize| places.iter().skip(i).step_by(columns).copied();
    if [0, rows - 1].into_iter().any(|i| tip(row(i).collect()))
        || [0, columns - 1]
            .into_iter()
            .any(|i| tip(column(i).collect()))
    {
        return false;
    }
    [true, false]
        .into_iter()
        .any(|along_u| polygons_only_rise(&heights, [rows, columns], along_u))
}

/// Whether the control polygons along `u` (else along `v`) of a net, given as each point's height
/// and weight row by row of `u`, all only rise or all only fall, with weights that are the same
/// from polygon to polygon.
fn polygons_only_rise(net: &[(f64, f64)], [rows, columns]: [usize; 2], along_u: bool) -> bool {
    let at = |step: usize, line: usize| {
        let i = if along_u {
            step * columns + line
        } else {
            line * columns + step
        };
        net.get(i).copied()
    };
    let (steps, lines) = if along_u {
        (rows, columns)
    } else {
        (columns, rows)
    };
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    for step in 0..steps {
        let Some((_, shared)) = at(step, 0) else {
            return false;
        };
        for line in 0..lines {
            let Some((height, w)) = at(step, line) else {
                return false;
            };
            if (w - shared).abs() > 1e-12 * shared {
                return false;
            }
            if step + 1 < steps {
                let Some((next, _)) = at(step + 1, line) else {
                    return false;
                };
                least = least.min(next - height);
                most = most.max(next - height);
            }
        }
    }
    let some = crate::math::EFF_ZERO;
    least.is_finite() && most.is_finite() && (least > some || most < -some)
}

/// The infinite region, read from the flat faces that face away from all of `b`: nothing of the
/// body lies in front of such an end. No ray is fired and `b` is not changed. `None` where no flat
/// face is shown to be an end, or where two ends name different regions: a piece's face can lie on
/// the end of the block around it, and what is in front of it is then not the outside.
///
/// The body lies behind the face's plane, within three times the largest tolerance of its parts,
/// where all its edges' certified boxes do and no curved face reaches farther than its edges
/// ([`is_farthest_on_its_edges`]).
///
/// # Errors
///
/// Those of the edges' boxes; [`SolidError::NotFound`] for a dangling id.
pub(crate) fn infinite_region_by_flat_end(k: &Kernel, b: &Brep) -> Result<Option<RegionId>> {
    use crate::surface::surface::SurfaceKind;
    let mut tolerance = b.tolerance();
    let (mut flats, mut curved) = (Vec::new(), Vec::new());
    for &face in b.face_list() {
        let record = b.face(face)?;
        tolerance = tolerance.max(record.tolerance);
        let Some(surface) = record.surface.as_ref() else {
            return Ok(None);
        };
        if let SurfaceKind::Plane(plane) = surface.kind() {
            let at = plane.position();
            let turned = (plane.uv_scale().x * plane.uv_scale().y).signum();
            let normal = at.x_axis().cross(at.y_axis()) * turned;
            flats.push((face, at.origin(), normal, OrientType::Same));
            flats.push((face, at.origin(), -normal, OrientType::Opposite));
        } else {
            curved.push(surface);
        }
    }
    // the vertices first: they leave only the few flat faces at the body's outside
    let mut points = Vec::new();
    for v in crate::topology::brep::p1::vertices(b, None)? {
        let record = b.vertex(v)?;
        tolerance = tolerance.max(record.tolerance);
        points.push(record.point);
    }
    flats.retain(|&(_, origin, out, _)| {
        points
            .iter()
            .all(|&point| (point - origin).dot(out) <= 3.0 * tolerance)
    });
    flats.retain(|&(_, _, out, _)| {
        curved
            .iter()
            .all(|surface| is_farthest_on_its_edges(surface, out))
    });
    if flats.is_empty() {
        return Ok(None);
    }
    let mut boxes = Vec::new();
    for &e in b.edge_list() {
        let record = b.edge(e)?;
        tolerance = tolerance.max(record.tolerance);
        let bounds = match record.curve.as_ref() {
            Some(curve) => curve.certified_bounding_box(k, &record.interval)?,
            None => None,
        };
        let Some(bounds) = bounds else {
            return Ok(None);
        };
        boxes.push(bounds);
    }
    if boxes.is_empty() {
        return Ok(None);
    }
    let mut outside = None;
    for (face, origin, out, side) in flats {
        // the boxes' corner farthest out
        let most = boxes.iter().fold(f64::NEG_INFINITY, |most, bounds| {
            let (lo, hi) = (bounds.min() - origin, bounds.max() - origin);
            most.max(
                (lo.x * out.x).max(hi.x * out.x)
                    + (lo.y * out.y).max(hi.y * out.y)
                    + (lo.z * out.z).max(hi.z * out.z),
            )
        });
        let behind = most <= 3.0 * tolerance;
        if !behind {
            continue;
        }
        let Some(up) = b.face(face)?.faceuse else {
            continue;
        };
        for of in [Some(up), b.faceuse(up)?.mate].into_iter().flatten() {
            let of = b.faceuse(of)?;
            if of.orientation != side {
                continue;
            }
            let region = match of.shell {
                Some(shell) => b.shell(shell)?.region,
                None => None,
            };
            if region.is_none() || outside.is_some_and(|known| Some(known) != region) {
                return Ok(None);
            }
            outside = region;
        }
    }
    Ok(outside)
}

/// With two closed face shells of one solid, try a short ray from outside the body box
/// towards the interior of a nearby plane. The first face hit still determines the exterior.
/// A missed or ambiguous ray leaves the original search in charge.
fn exterior_from_planar_face(
    k: &Kernel,
    b: &mut Brep,
    query: &BrepQuery<'_>,
    bounds: &crate::geom::extent3d::Extent3d,
    regions: &[RegionId],
) -> Result<Option<RegionId>> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face::p2::surface;

    let [a, c] = regions else { return Ok(None) };
    let [a] = b.region(*a)?.shells.as_slice() else {
        return Ok(None);
    };
    let [c] = b.region(*c)?.shells.as_slice() else {
        return Ok(None);
    };
    for &shell in [a, c] {
        if !b.shell(shell)?.is_faceuse_shell() || !b.shell(shell)?.is_closed(b, shell)? {
            return Ok(None);
        }
    }

    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let mut best = None;
    // Look only near the outside of the box so the witness ray is short.
    // These limits affect the choice of ray, never the region classification.
    let max_travel = bounds.max_length() * 0.1;
    let mut closest = max_travel;
    for &face in b.face_list() {
        k.check_cancelled(OP)?;
        let Some(s) = surface(b, face)? else { continue };
        let SurfaceKind::Plane(plane) = s.kind() else {
            continue;
        };
        let frame = plane.position();
        let normal = frame.z_axis();
        let origin = frame.origin();
        for axis in axes {
            if normal.dot(axis).abs() < 0.999_999_999_999 {
                continue;
            }
            for outward in [axis, -axis] {
                let bound = bounds.max().dot(outward).max(bounds.min().dot(outward));
                let gap = (bound - origin.dot(outward)).abs();
                if gap < closest {
                    closest = gap;
                    best = Some((face, bound, outward));
                }
            }
        }
    }
    let Some(target) = best else {
        return Ok(None);
    };
    let hit = fire_straight_at(k, b, query, bounds, target, max_travel)?;
    Ok(hit
        .filter(|hit| hit.intersection.face_object().is_some())
        .and_then(|hit| hit.region)
        .filter(|region| regions.contains(region)))
}

/// Not upstream: the region outside `b`, read by one short ray that comes from outside the body's
/// box `bounds` straight at a point inside a flat face. `None` where `b` has no flat face, or the
/// ray meets something else first.
///
/// The ray starts outside the body, so the region before its first hit is the outside, and it meets
/// a plane square on and away from its edges, where the side it comes from is read for certain.
/// Only a body that crosses itself (a loft turned through its own start) can show such a face the
/// wrong way round. The ray is short: of a rod it meets one end, where the rays of
/// [`region_by_clear_rays`] at the rod's side run along its whole wall. The face is the one that
/// lies nearest its side of the box. It is fired at a copy, as those are.
///
/// # Errors
///
/// A cancellation; those of the copy, and of the ray with no upstream status.
fn region_before_a_flat_face(
    k: &Kernel,
    query: &BrepQuery<'_>,
    b: &Brep,
    bounds: &crate::geom::extent3d::Extent3d,
) -> Result<Option<RegionId>> {
    let (lo, hi) = (bounds.min(), bounds.max());
    let mut best = None;
    let mut closest = f64::INFINITY;
    for &face in b.face_list() {
        k.check_cancelled(OP)?;
        let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
            continue;
        };
        let crate::surface::surface::SurfaceKind::Plane(plane) = surface.kind() else {
            continue;
        };
        let frame = plane.position();
        let Ok(normal) = frame.z_axis().unitize() else {
            continue;
        };
        for outward in [normal, -normal] {
            let farther = |lo: f64, hi: f64, along: f64| (lo * along).max(hi * along);
            let bound = farther(lo.x, hi.x, outward.x)
                + farther(lo.y, hi.y, outward.y)
                + farther(lo.z, hi.z, outward.z);
            let gap = (bound - frame.origin().dot(outward)).abs();
            if gap < closest {
                closest = gap;
                best = Some((face, bound, outward));
            }
        }
    }
    let Some(target) = best else {
        return Ok(None);
    };
    let query = BrepQuery::new(query.effective_identity());
    let mut copy = b.clone_standing_for_self()?;
    let hit = fire_straight_at(k, &mut copy, &query, bounds, target, f64::INFINITY)?;
    Ok(hit
        .filter(|hit| hit.intersection.face_object() == Some(EntityRef::Face(target.0)))
        .and_then(|hit| hit.region))
}

/// The first hit of a ray straight at a point inside the flat face `target.0`, from outside the
/// body's box `bounds`, whose side towards the unit `target.2` lies `target.1` along it. `None`
/// where the way to the face is longer than `max_travel`, or the ray says nothing.
///
/// # Errors
///
/// Those of the point and of the ray with no upstream status.
fn fire_straight_at(
    k: &Kernel,
    b: &mut Brep,
    query: &BrepQuery<'_>,
    bounds: &crate::geom::extent3d::Extent3d,
    target: (FaceId, f64, Vec3),
    max_travel: f64,
) -> Result<Option<RayFireResult>> {
    use crate::query::face::p1::probe;
    let (face, bound, outward) = target;
    let point = crate::topology::face::p2::calculate_an_internal_point_snapshot(k, b, face);
    let Some(point) = probe(point)? else {
        return Ok(None);
    };
    let tolerance = b.tolerance();
    let margin = (32.0 * tolerance).max(1.0e-5 * (1.0 + bounds.max_dimension()));
    let travel = bound - point.dot(outward) + margin;
    if !(0.0..=max_travel + margin).contains(&travel) {
        return Ok(None);
    }
    let start = point + travel * outward;
    if start.dot(outward) <= bound + tolerance {
        return Ok(None);
    }
    crate::error::native_failure(query.ray_fire_live(
        k,
        b,
        start,
        -outward,
        tolerance,
        Some(travel + margin),
    ))
}

fn brep_regions(b: &Brep) -> Result<Vec<RegionId>> {
    crate::topology::brep::p1::regions(b, None)
}

fn brep_edges(b: &Brep) -> Result<Vec<EdgeId>> {
    crate::topology::brep::p1::edges(b, None)
}

/// Not upstream: whether `b` is closed (no edge of `edges`, all of its edges, ends a single face)
/// with every face on a plane and every edge in one plane, within the tolerance: a box thinner than
/// the tolerance, whose walls are gone and whose two ends lie on each other. It has no inside. A
/// flat sheet has open edges and is none.
///
/// # Errors
///
/// Those of the topology queries, and of the evaluations with no upstream status.
fn encloses_nothing(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    let mut plane = None;
    for &face in b.face_list() {
        let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
            return Ok(false);
        };
        let crate::surface::surface::SurfaceKind::Plane(p) = surface.kind() else {
            return Ok(false);
        };
        if plane.is_none() {
            let (point, normal, _) = p.is_planar();
            plane = Some((point, normal));
        }
    }
    let Some((point, normal)) = plane else {
        return Ok(false);
    };
    for &e in edges {
        let record = b.edge(e)?;
        // (a face uses an edge from both its sides)
        let Some(curve) = record.curve.as_ref().filter(|_| record.edgeuses.len() >= 4) else {
            return Ok(false);
        };
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let at = curve.evaluate_point(k, record.interval.evaluate(t));
            let Some(at) = crate::error::native_failure(at)? else {
                return Ok(false);
            };
            if (at - point).dot(normal).abs() > b.tolerance() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// How many more rays [`region_by_clear_rays`] fires.
const CLEAR_RAYS: usize = 24;

/// Not upstream (solidcraft#38764): whether `ray` meets the curved faces at its `hit` on `b` at
/// a clear angle (`SECTOR_CLEAR_ANGLE`, as the sectors of an edge are read). The rays of
/// [`find_infinite_region`] aim at edges, and the side a ray comes from is read by steps back
/// along it: beside a curved face it runs almost along, they can read the face's other side. A
/// plane does not bend back towards the ray and is not asked. An edge two of the faces leave
/// almost together (the thin end of a wedge, [`closes_at`]) is not met clearly from any side
/// (solidcraft#41734): a step back along the ray lies as well in the sliver between them. `None`
/// where it cannot be told.
///
/// # Errors
///
/// Those of the topology queries and evaluations with no upstream status.
fn meets_clearly(k: &Kernel, b: &Brep, hit: &RayFireResult, ray: Vec3) -> Result<Option<bool>> {
    let found = &hit.intersection;
    let (faces, point) = match found.object() {
        Some(EntityRef::Face(f)) => (vec![f], None),
        Some(EntityRef::Edge(e)) => {
            let Some(curve) = b.edge(e)?.curve.as_ref() else {
                return Ok(None);
            };
            let point = curve.evaluate_point(k, found.t_param());
            if closes_at(k, b, e, found.t_param())? {
                return Ok(Some(false));
            }
            (
                edge::faces(b, e, None)?,
                crate::error::native_failure(point)?,
            )
        }
        Some(EntityRef::Vertex(v)) => (vertex::faces(b, v)?, Some(b.vertex(v)?.point)),
        _ => return Ok(None),
    };
    let Ok(ray) = ray.unitize() else {
        return Ok(None);
    };
    let clear = crate::math::det::sin(crate::query::edge::SECTOR_CLEAR_ANGLE);
    for f in faces {
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
            return Ok(None);
        };
        if matches!(
            surface.kind(),
            crate::surface::surface::SurfaceKind::Plane(_)
        ) {
            continue;
        }
        let uv = match point {
            Some(p) => {
                let foot = crate::query::api_queries::surface_closest_point(k, surface, p);
                crate::error::native_failure(foot)?.and_then(|foot| foot.uvs.first().copied())
            }
            None => Some(found.uv_param()),
        };
        let Some(uv) = uv else { return Ok(None) };
        let flags = crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags::default();
        let Some(d) = crate::error::native_failure(surface.evaluate(k, uv, 1, 1, flags))? else {
            return Ok(None);
        };
        let (Some(&du), Some(&dv)) = (
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) else {
            return Ok(None);
        };
        let Ok(normal) = du.cross(dv).unitize() else {
            return Ok(None);
        };
        if normal.dot(ray).abs() < clear {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

/// Whether two faces leave edge `e` at its parameter `t` within `SECTOR_CLEAR_ANGLE` of each
/// other, one of them curved: the body, or the space outside it, can close to nothing there. Two
/// planes part at the same angle all along the edge and never close, so a hit between them reads
/// right however narrow they are. Reads `b` only. An edge use whose direction into its face cannot
/// be told is passed over.
///
/// # Errors
///
/// Those of the topology queries and evaluations with no upstream status.
fn closes_at(k: &Kernel, b: &Brep, e: EdgeId, t: f64) -> Result<bool> {
    use crate::query::brep::LazyBrep;
    use crate::topology::edgeuse::p3::{evaluate_binormal_in, BinormalOptions};

    let mut leaving: Vec<(FaceId, Vec3)> = Vec::new();
    for eu in edge::edgeuses(b, e, None, None)? {
        let Some(face) = crate::topology::edgeuse::p1::face(b, eu)? else {
            continue;
        };
        // an edge use and its mate are on one face
        if leaving.last().is_some_and(|(last, _)| *last == face) {
            continue;
        }
        let mut read = LazyBrep::from(b);
        let into = evaluate_binormal_in(k, &mut read, eu, t, true, BinormalOptions::default());
        if let Some(into) = crate::error::native_failure(into)? {
            leaving.push((face, into.eval.binormal));
        }
    }
    let apart = crate::math::det::cos(crate::query::edge::SECTOR_CLEAR_ANGLE);
    Ok(leaving.iter().enumerate().any(|(i, (face, into))| {
        let mut others = leaving.iter().skip(i + 1);
        others.any(|(other, there)| {
            other != face
                && into.dot(*there) > apart
                && !(on_a_plane(b, *face) && on_a_plane(b, *other))
        })
    }))
}

/// Whether `face` lies on a plane.
fn on_a_plane(b: &Brep, face: FaceId) -> bool {
    use crate::surface::surface::SurfaceKind;
    let surface = b.face(face).ok().and_then(|face| face.surface.as_ref());
    surface.is_some_and(|surface| matches!(surface.kind(), SurfaceKind::Plane(_)))
}

/// Not upstream (solidcraft#38764): the region `start`, a point outside `b`, lies in, as nearly
/// all of up to [`CLEAR_RAYS`] rays that meet `b` at a clear angle ([`meets_clearly`]) read it.
/// They aim at points spread evenly over those of `edges` at `parameters`. One alone does not
/// decide: a few clear rays are read wrong too, at an edge whose faces meet almost flat, and their
/// targets lie side by side. `None` where no region has more than three quarters of the clear
/// rays: where the walls of a body cross they disagree (6 to 3 on a loft that pinches through
/// itself), and most of them prove nothing. They are fired at a copy: a ray fire may add UV trim
/// curves, and what is built from `b` later would come out differently for having been asked.
///
/// # Errors
///
/// A cancellation; those of the copy, the evaluations, and of the rays with no upstream status.
fn region_by_clear_rays(
    k: &Kernel,
    query: &BrepQuery<'_>,
    b: &Brep,
    edges: &[EdgeId],
    parameters: &[f64],
    start: Point3,
) -> Result<Option<RegionId>> {
    let mut copy = b.clone_standing_for_self()?;
    let query = BrepQuery::new(query.effective_identity());
    let targets: Vec<(EdgeId, f64)> = edges
        .iter()
        .flat_map(|&e| parameters.iter().map(move |&parameter| (e, parameter)))
        .collect();
    let fired = targets.len().min(CLEAR_RAYS);
    let tolerance = b.tolerance();
    let mut votes: Vec<(RegionId, usize)> = Vec::new();
    let mut clear = 0;
    for ray in 0..fired {
        k.check_cancelled(OP)?;
        let target = (ray * targets.len()).checked_div(fired);
        let Some(&(e, parameter)) = target.and_then(|i| targets.get(i)) else {
            continue;
        };
        let record = b.edge(e)?;
        let curve = required(record.curve.as_ref(), "ray target edge without curve")?;
        let aim = curve.evaluate_point(k, record.interval.evaluate(parameter))? - start;
        let Ok(aim) = aim.unitize() else { continue };
        let hit = query.ray_fire_live(k, &mut copy, start, aim, tolerance, None);
        let Some(hit) = crate::error::native_failure(hit)? else {
            continue;
        };
        let Some(region) = hit.region else { continue };
        if meets_clearly(k, &copy, &hit, aim)? != Some(true) {
            continue;
        }
        clear += 1;
        match votes.iter_mut().find(|(voted, _)| *voted == region) {
            Some((_, count)) => *count += 1,
            None => votes.push((region, 1)),
        }
    }
    Ok(votes
        .into_iter()
        .find(|&(_, count)| 4 * count > 3 * clear)
        .map(|(region, _)| region))
}

/// `this->RayFire(start, direction, tolerance, pRegion, sPC)` (unit `topology.brep_p2`)
/// on `query`'s cache: the hit, with the region in `state`, on success, `None` on
/// an ordinary failure (the caller tries its next ray). Errors with no upstream status
/// propagate, as for the shell ray fires. The intersection is not read
/// after the ray fires, so `state.classification` stays as it was.
fn brep_ray_fire<O>(
    k: &Kernel,
    query: &BrepQuery<'_>,
    b: &mut Brep,
    start: Point3,
    direction: Vec3,
    tolerance: f64,
    state: &mut crate::topology::shell::ShellRayState<O>,
) -> Result<Option<RayFireResult>> {
    let fired = query.ray_fire_live(k, b, start, direction, tolerance, None);
    let hit = crate::error::native_failure(fired)?;
    if let Some(hit) = &hit {
        state.region = hit.region;
    }
    Ok(hit)
}

fn ray_direction(direction: Vec3) -> Result<Vec3> {
    direction
        .unitize()
        .map_err(|_| failure(TopologyFailure::ZeroLengthVector))
}

/// Whether a `SmShell::RayFire` call succeeded. Upstream retries on any failed status;
/// an error with no upstream status (an unported callee, a stale id, a pending
/// geometry preparation, or any port invariant such as the B-rep cache failing to
/// resolve an owner under the query's identities) is propagated instead, so a naming
/// mismatch cannot pass for a missed ray and silently select another region.
fn ray_success(status: &Result<()>) -> Result<bool> {
    Ok(crate::error::native_failure(status.clone())?.is_some())
}

fn is_intersector_approx(curve: &Curve) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    match curve.kind() {
        CurveKind::BSpline(c) => c.is_intersector_approx(),
        CurveKind::Ellipse(c) => c.base().is_intersector_approx(),
        CurveKind::Hyperbola(c) => c.base().is_intersector_approx(),
        CurveKind::Parabola(c) => c.base().is_intersector_approx(),
        CurveKind::Line(c) => c.base_with_nurb()?.is_intersector_approx(),
        _ => Ok(false),
    }
}

/// A note [`orient_sheet_surfaces`] returns with its success. It is not a failure: the
/// caller decides whether to stop on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrientSheetNote {
    /// The sheet was not oriented, so its faces were walked from the given face and
    /// turned to agree with it. Upstream returns `TRUE` (status `1`) here, where an
    /// already oriented sheet returns `SM_SUCCESS`.
    Reoriented,
}

impl OrientSheetNote {
    /// The error of a caller that stops on this note, as upstream's callers stop on the
    /// status `1` (a status other than `SM_SUCCESS`): a failure of the orientation whose
    /// comparison status ([`SolidError::sm_status`]) is `1`.
    #[must_use]
    pub fn into_error(self) -> SolidError {
        match self {
            Self::Reoriented => failure(TopologyFailure::SheetReoriented),
        }
    }

    /// `result` as a caller that stops on the note takes it: `Ok` without a note, the
    /// note's error ([`OrientSheetNote::into_error`]) with one.
    ///
    /// # Errors
    ///
    /// Those of `result`, and the note's error.
    pub fn stop_on_note(result: Result<Option<Self>>) -> Result<()> {
        match result? {
            Some(note) => Err(note.into_error()),
            None => Ok(()),
        }
    }
}

/// `OrientSheetSurfaces`. `same=true` is upstream's default orientation policy. The
/// face UV swaps' edit notifications (each face's and its surface's) go through `env`.
/// `Ok(None)` for a sheet that was already oriented (after its UV swap when `same` is
/// false); [`OrientSheetNote::Reoriented`] when its faces were walked and turned.
///
/// # Errors
/// `SM_ERR` for a face not in the B-rep or a B-rep that is not a sheet; those of the
/// part-2 sheet/oriented-sheet predicates and of `SwapUV`. The UV swaps' own statuses
/// are ignored, as upstream.
pub fn orient_sheet_surfaces(
    k: &mut Kernel,
    b: &mut Brep,
    face: Option<FaceId>,
    same: bool,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<Option<OrientSheetNote>> {
    let faces = brep_faces(b)?;
    let Some(face) = face.filter(|face| faces.contains(face)) else {
        return Err(failure(TopologyFailure::NotInBrep));
    };
    if !is_sheet(k, b)? {
        return Err(failure(TopologyFailure::NotASheet));
    }
    if is_oriented_sheet(k, b)? {
        if !same {
            // Status ignored upstream (SmBrep.cpp:11644).
            swap_brep_uv(k, b, env)?;
        }
        return Ok(None);
    }
    crate::geom::context::with_mark_lock(k, crate::geom::context::ALL_MARKS, |k, mark| {
        use crate::topology::topology_traverser::{Entity, Marks};
        let mut marks = Marks::default();
        if !same {
            // Status ignored upstream (SmBrep.cpp:11659).
            ignore_status(swap_face_uv(k, b, &mut marks, face, env))?;
        }
        let upward = required(
            crate::topology::face::p2::upward_faceuse(b, face)?,
            "sheet face without upward faceuse",
        )?;
        let mut pending = vec![upward];
        while let Some(fu) = pending.pop() {
            if marks.is_marked(k, Entity::Faceuse(fu), mark) {
                continue;
            }
            marks.mark(k, Entity::Faceuse(fu), mark);
            for neighbor in crate::topology::edgeuse::p1::faceuse_neighbors(b, fu, true)? {
                if marks.is_marked(k, Entity::Faceuse(neighbor), mark) {
                    continue;
                }
                let f = required(b.faceuse(neighbor)?.face, "neighbor without face")?;
                if crate::topology::face::p2::upward_faceuse(b, f)? != Some(neighbor) {
                    // Status ignored upstream (SmBrep.cpp:11690).
                    ignore_status(swap_face_uv(k, b, &mut marks, f, env))?;
                }
                pending.push(neighbor);
            }
        }
        // Upstream's final return is TRUE (1), unlike the earlier SM_SUCCESS (0).
        Ok(Some(OrientSheetNote::Reoriented))
    })?
}

/// Every face of `b`.
pub fn brep_faces(b: &Brep) -> Result<Vec<FaceId>> {
    crate::topology::brep::p1::faces(b, None)
}

/// `IsSheet()` ([`crate::topology::brep::p2::is_sheet`]).
fn is_sheet(k: &mut Kernel, b: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_sheet(k, b)
}

/// `IsOrientedSheet()` ([`crate::topology::brep::p2::is_oriented_sheet`]).
pub fn is_oriented_sheet(k: &mut Kernel, b: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_oriented_sheet(k, b)
}

/// `SwapUV()` ([`crate::topology::brep::p2::swap_uv`], which claims its own mark).
fn swap_brep_uv(k: &mut Kernel, b: &mut Brep, env: &mut edge::NotifyEnv<'_>) -> Result<()> {
    let mut marks = crate::topology::topology_traverser::Marks::default();
    crate::topology::brep::p2::swap_uv(k, b, &mut marks, env)
}

/// `sm_SwapFaceUV(pFace, SM_MT_NOMARK)`: swap without marking the face.
pub fn swap_face_uv(
    k: &Kernel,
    b: &mut Brep,
    marks: &mut crate::topology::topology_traverser::Marks,
    face: FaceId,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<()> {
    crate::topology::brep::p1::swap_face_uv(
        k,
        b,
        marks,
        face,
        crate::geom::context::MarkType::NoMark,
        env,
    )
}

/// `MakeShellVertex`: `region=None` selects the infinite region.
///
/// # Errors
/// Those of part 2's `MakeShellVertexTopology` (allocation and linking), the vertex
/// point and tolerance setters and the two `ADD_TO_BREP` notifications.
pub fn make_shell_vertex(
    b: &mut Brep,
    region: Option<RegionId>,
    point: Point3,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<(ShellId, VertexId)> {
    make_shell_vertex_with_context(
        None,
        b,
        region,
        point,
        &mut edge::NotifyState::from_env(env),
    )
}

/// [`make_shell_vertex`] using the actual kernel context and caller-owned stores.
/// The same incomplete topology barriers and allocation order apply.
pub fn make_shell_vertex_with_kernel_context(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    point: Point3,
    stores: &mut edge::NotificationStores<'_>,
) -> Result<(ShellId, VertexId)> {
    make_shell_vertex_with_state(
        k,
        b,
        region,
        point,
        &mut edge::NotifyState::from_kernel_stores(stores),
    )
}

pub(crate) fn make_shell_vertex_with_state(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    point: Point3,
    state: &mut edge::NotifyState<'_>,
) -> Result<(ShellId, VertexId)> {
    make_shell_vertex_with_context(Some(&mut k.context), b, region, point, state)
}

// No geometry call in this routine needs the whole kernel. The optional context
// lets the immutable-kernel legacy face constructor use this same algorithm.
pub(crate) fn make_shell_vertex_with_context(
    mut kernel_context: Option<&mut crate::geom::context::Context>,
    b: &mut Brep,
    region: Option<RegionId>,
    point: Point3,
    state: &mut edge::NotifyState<'_>,
) -> Result<(ShellId, VertexId)> {
    let region = match region {
        Some(region) => Some(region),
        // GetInfiniteRegion: the stored m_pInfiniteRegion.
        None => b.infinite_region(),
    };
    if let Some(region) = region {
        b.region(region)?;
    }
    let (shell, vertex) = state.with_context(kernel_context.as_deref_mut(), |env| {
        make_shell_vertex_topology(b, region, env)
    })?;
    register_state_entities(state, &[EntityRef::Shell(shell), EntityRef::Vertex(vertex)]);
    for vu in b.vertex(vertex)?.vertexuses.clone() {
        register_state_entities(state, &[EntityRef::Vertexuse(vu)]);
    }
    state.with_context(kernel_context.as_deref_mut(), |env| {
        ignore_status(set_vertex_point(b, vertex, point, env))
    })?;
    vertex::set_tolerance(b, vertex, b.tolerance(), true, true)?;
    state.with_context(kernel_context.as_deref_mut(), |env| {
        brep_notify(
            b,
            env,
            NotifyOperation::AddToBrep,
            EntityRef::Vertex(vertex),
            None,
            None,
        )
    })?;
    state.with_context(kernel_context, |env| {
        brep_notify(
            b,
            env,
            NotifyOperation::AddToBrep,
            EntityRef::Shell(shell),
            None,
            None,
        )
    })?;
    Ok((shell, vertex))
}

fn make_shell_vertex_topology(
    b: &mut Brep,
    region: Option<RegionId>,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<(ShellId, VertexId)> {
    // MakeShellVertexTopology sends no notification; the caller registers the records
    let _ = env;
    crate::topology::brep::p2::make_shell_vertex_topology(b, region)
}

/// `MakeVertexLoop`: creates a vertex loop with the supplied orientation
/// (upstream's default is `OrientType::Opposite`).
///
/// # Errors
/// The face's `PRE_EDIT` notification is the first operation. It belongs to part 3,
/// and must execute before allocating/linking loop uses or emitting ADD notifications.
pub fn make_vertex_loop(
    b: &mut Brep,
    face: FaceId,
    point: Point3,
    orientation: OrientType,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<(LoopId, VertexId)> {
    b.face(face)?;
    let listened = env
        .context
        .as_deref()
        .is_some_and(crate::geom::context::Context::has_notify_observers);
    let face_loops_synced = !listened && b.is_face_cache_synced(face);
    face_notify(b, face, env, NotifyOperation::PreEdit)?;
    // the caller's face as supplied: checked before any record is made, so a face without
    // face uses leaves the B-rep as it was
    let fu1 = crate::topology::face::p2::upward_faceuse(b, face)?
        .ok_or_else(|| failure(TopologyFailure::FaceWithoutUses))?;
    let fu2 = b.faceuse(fu1)?.mate.ok_or_else(|| {
        defect(
            "a face use has no mate, though the kernel makes face uses in mated pairs",
            SM_ERR_NULL_POINTER,
        )
    })?;
    let loop_ = b.add_loop_record(Loop {
        face,
        edges: Vec::new(),
        loopuse: None,
    })?;
    let lu1 = b.add_loopuse_record(Loopuse::default())?;
    let lu2 = b.add_loopuse_record(Loopuse::default())?;
    let vertex = b.add_vertex_record(Vertex::default())?;
    let vu1 = b.add_vertexuse_record(Vertexuse::default())?;
    let vu2 = b.add_vertexuse_record(Vertexuse::default())?;
    register_entities(
        env,
        &[
            EntityRef::Loop(loop_),
            EntityRef::Loopuse(lu1),
            EntityRef::Loopuse(lu2),
            EntityRef::Vertex(vertex),
            EntityRef::Vertexuse(vu1),
            EntityRef::Vertexuse(vu2),
        ],
    );
    // These are the same owning-list insertions as the existing face/edge ports:
    // append in native PostInsert order and set each child's owner.
    for vu in [vu1, vu2] {
        b.vertex_mut(vertex)?.vertexuses.push(vu);
        b.vertexuse_mut(vu)?.vertex = Some(vertex);
    }
    ignore_status(set_vertex_point(b, vertex, point, env))?;
    b.loop_mut(loop_)?.loopuse = Some(lu1);
    for (lu, mate, fu, vu) in [(lu1, lu2, fu1, vu1), (lu2, lu1, fu2, vu2)] {
        *b.loopuse_mut(lu)? = Loopuse {
            faceuse: Some(fu),
            loop_: Some(loop_),
            mate: Some(mate),
            start: LoopuseStart::Vertexuse(Some(vu)),
            orientation,
        };
        b.faceuse_mut(fu)?.loopuses.push(lu);
        b.vertexuse_mut(vu)?.owner = VertexuseOwner::Loopuse(Some(lu));
    }
    insert_brep_entity(b, EntityRef::Vertex(vertex))?;
    vertex::set_tolerance(b, vertex, b.face(face)?.tolerance, true, true)?;
    brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        EntityRef::Vertex(vertex),
        None,
        None,
    )?;
    brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        EntityRef::Loop(loop_),
        None,
        None,
    )?;
    if listened {
        face_notify(b, face, env, NotifyOperation::PostEdit)?;
    } else {
        // Not upstream (mirrors #12063): adding an isolated vertex loop does not touch
        // any other loop's vertices, curves or surface, so with no notify callback only
        // the new loop's vertex use needs the post-edit notice.
        face_notify_loops(b, face, env, NotifyOperation::PostEdit, &[loop_])?;
    }
    if face_loops_synced {
        // The new vertex loop already carries `face` and empty `edges`; no prior loop changed.
        b.face_mut(face)?.loops.push(loop_);
    } else {
        sync_face_cache(b, face)?;
    }
    b.mark_faces_cache_synced(face, None);
    Ok((loop_, vertex))
}

fn register_entities(env: &mut edge::NotifyEnv<'_>, entities: &[EntityRef]) {
    register_state_entities(&mut edge::NotifyState::from_env(env), entities);
}

fn register_state_entities(state: &mut edge::NotifyState<'_>, entities: &[EntityRef]) {
    for &entity in entities {
        state.records.or_default((state.key_of)(entity).key);
    }
}

fn set_vertex_point(
    b: &mut Brep,
    v: VertexId,
    point: Point3,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<()> {
    vertex::set_point(
        b,
        v,
        point,
        env.records,
        env.attributes,
        env.context.as_deref_mut(),
        (env.key_of)(EntityRef::Vertex(v)),
        &|vu| (env.key_of)(EntityRef::Vertexuse(vu)),
    )
}

/// `m_p{Face,Edge,Vertex}ListHead->PostInsert`: appends to the owning list. Part 1's
/// `add_*_record` already appended the record at allocation, and no record of the
/// same kind is allocated in between, so the list order is native; this checks it.
fn insert_brep_entity(b: &mut Brep, entity: EntityRef) -> Result<()> {
    let listed = match entity {
        EntityRef::Face(f) => b.face_list().last() == Some(&f),
        EntityRef::Edge(e) => b.edge_list().last() == Some(&e),
        EntityRef::Vertex(v) => b.vertex_list().last() == Some(&v),
        _ => false,
    };
    if listed {
        Ok(())
    } else {
        Err(SolidError::invalid_input(
            OP,
            "new topology record is not last on its owning list",
        ))
    }
}

fn brep_notify(
    b: &mut Brep,
    env: &mut edge::NotifyEnv<'_>,
    operation: NotifyOperation,
    object: EntityRef,
    other: Option<EntityRef>,
    geometry: Option<crate::geom::object::ObjectRef>,
) -> Result<()> {
    let object = (env.key_of)(object);
    let other = other.map(env.key_of);
    let data = match operation {
        NotifyOperation::AddToBrep => [Some(object), Some(brep_ref(b)), geometry],
        NotifyOperation::SplitInBrep => [Some(object), Some(object), other],
        NotifyOperation::TrimNoSplitInBrep => [Some(object), other, None],
        _ => {
            return Err(SolidError::invalid_input(
                OP,
                "unsupported construction notification",
            ))
        }
    };
    ignore_status(brep_notify_call(b, env, operation, data))
}

fn brep_notify_call(
    b: &mut Brep,
    env: &mut edge::NotifyEnv<'_>,
    operation: NotifyOperation,
    data: [Option<crate::geom::object::ObjectRef>; 3],
) -> Result<()> {
    // no B-rep cache is held by the caller (`brep::p2::notify` with no cache slot)
    let data = data.map(|d| d.map(crate::topology::brep::p2::NotifyArg::Object));
    crate::topology::brep::p2::notify(b, env, None, operation, data)
}

fn face_notify(
    b: &mut Brep,
    face: FaceId,
    env: &mut edge::NotifyEnv<'_>,
    operation: NotifyOperation,
) -> Result<()> {
    let data = [
        Some((env.key_of)(EntityRef::Face(face))),
        Some(brep_ref(b)),
        None,
    ];
    ignore_status(face_notify_call(b, face, env, operation, data))
}

fn face_notify_loops(
    b: &mut Brep,
    face: FaceId,
    env: &mut edge::NotifyEnv<'_>,
    operation: NotifyOperation,
    loops: &[LoopId],
) -> Result<()> {
    let data = [
        Some((env.key_of)(EntityRef::Face(face))),
        Some(brep_ref(b)),
        None,
    ];
    ignore_status(crate::topology::face::p3::notify_loops(
        b,
        face,
        env,
        None,
        operation,
        data,
        Some(loops),
    ))
}

fn face_notify_call(
    b: &mut Brep,
    face: FaceId,
    env: &mut edge::NotifyEnv<'_>,
    operation: NotifyOperation,
    data: [Option<crate::geom::object::ObjectRef>; 3],
) -> Result<()> {
    crate::topology::face::p3::notify(b, face, env, None, operation, data)
}

fn required<T>(v: Option<T>, reason: &'static str) -> Result<T> {
    v.ok_or_else(|| SolidError::invalid_input(OP, reason))
}

fn brep_ref(b: &Brep) -> crate::geom::object::ObjectRef {
    crate::geom::object::ObjectRef {
        key: b.key(),
        type_code: 16011,
    }
}

fn set_curve_owner(
    b: &mut Brep,
    edge_id: EdgeId,
    env: &mut edge::NotifyEnv<'_>,
    curve_ref: crate::geom::object::ObjectRef,
) -> Result<()> {
    let owner = (env.key_of)(EntityRef::Edge(edge_id));
    let curve = required(b.edge_mut(edge_id)?.curve.as_mut(), "edge without curve")?;
    let (_, change) = curve.set_owner(Some(owner), None);
    b.set_geometry_owner_key(EntityRef::Edge(edge_id), Some(owner));
    if let Some(change) = change {
        ignore_status(crate::geom::a_object::notify(
            env.attributes,
            env.context.as_deref_mut(),
            NotifyOperation::ChangeOwner,
            curve_ref,
            change.new_owner,
            change.new_owner_brep,
            change.old_owner,
        ))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct SplitUvInput {
    original: crate::topology::EdgeuseId,
    new: crate::topology::EdgeuseId,
    point: Point3,
    parameter: f64,
    scaled_zero: f64,
    orientation: OrientType,
    for_tessellation: bool,
    moved_ends: [f64; 2],
}

/// `sm_MakeVertexSplitUVTrimCurve` for one original edge use and its new piece.
///
/// (not upstream, which ignores the status and keeps whatever the failed split left) A
/// split of the UV trim curve that fails drops the trim curves of both uses, as the split
/// itself does where the split point is off the trim curve: a UV trim curve is the edge
/// use's lazy cache of its 3D curve on the face, rebuilt when next asked for. The edge's
/// split has already rewired the edge uses here, so returning the error would leave them
/// on an edge the B-rep never takes in (review of #16956), and keeping the failed
/// split's curve would leave the original use's trim spanning the whole edge it had.
/// Unported dependencies, cancellations and preparation requests still propagate.
fn split_uv_trim(k: &Kernel, b: &mut Brep, input: SplitUvInput) -> Result<()> {
    let SplitUvInput {
        original,
        new,
        point,
        parameter,
        scaled_zero,
        orientation,
        for_tessellation,
        moved_ends,
    } = input;
    let split = crate::topology::brep::p1::make_vertex_split_uv_trim_curve(
        k,
        b,
        original,
        new,
        point,
        parameter,
        scaled_zero,
        orientation,
        for_tessellation,
        moved_ends,
    );
    // `error::ignored`, not `native_failure`, on purpose: the edge split must
    // complete even when a trim split fails.
    if crate::error::ignored(split)?.is_none() {
        for eu in [original, new] {
            crate::error::ignored(crate::topology::edgeuse::p1::set_uv_trim_curve(
                b,
                eu,
                crate::topology::edgeuse::p1::UvTrimCurveArg::Null,
                0.0,
                true,
                None,
            ))?;
        }
    }
    Ok(())
}

/// `MakeVertexSplitEdge`: preserve the scaled parameter boundary, the two-stage
/// length tests (2 and 10 samples), start-before-end precedence, and the nearby
/// endpoint returned together with `SM_ERR`.
///
/// The editing state is the B-rep's `m_bEditingEnabled` ([`Brep::editing_enabled`]):
/// false from the constructor, set by editing scopes. Ordinary no-split results are
/// successful Rust returns whose [`SplitEdgeOutput::split`] is false (upstream's
/// `SM_ERR`); this preserves outputs that C++ callers consume despite that status.
/// Dependency/invalid-graph errors remain `Err`.
///
/// # Errors
/// Invalid graph; evaluator errors; face notifications or the
/// unported UV-split helper reached by an interior split.
pub fn make_vertex_split_edge(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    env: &mut edge::NotifyEnv<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> crate::geom::object::ObjectRef,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_state(
        k,
        b,
        edge_id,
        parameter,
        &mut edge::NotifyState::from_env(env),
        curve_ref,
    )
}

/// [`make_vertex_split_edge`] notifying through the actual kernel context.
/// `stores` supplies real topology/attribute records; `curve_ref` identifies each
/// edge's curve, including the newly allocated edge. Refusal and errors retain the
/// same outputs and partial edits as the legacy entrypoint.
pub fn make_vertex_split_edge_with_kernel_context(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    stores: &mut edge::NotificationStores<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> crate::geom::object::ObjectRef,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_state(
        k,
        b,
        edge_id,
        parameter,
        &mut edge::NotifyState::from_kernel_stores(stores),
        curve_ref,
    )
}

/// `make_vertex_split_edge` reporting to the notification state the caller holds.
pub fn make_vertex_split_edge_with_state(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    state: &mut edge::NotifyState<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> crate::geom::object::ObjectRef,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_identity(k, b, edge_id, parameter, state, &|e, kind| {
        Ok(curve_ref(e, kind))
    })
}

/// The same native split with a caller identity resolver that can refuse an
/// unregistered newly allocated curve. Partial topology and notifications remain
/// visible on an identity error, just as on downstream constructor errors.
pub(crate) fn make_vertex_split_edge_with_identity(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    state: &mut edge::NotifyState<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> Result<crate::geom::object::ObjectRef>,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_curve_identity_state(
        k,
        b,
        edge_id,
        parameter,
        state,
        CurveIdentity::Checked(curve_ref),
    )
}

/// Split with an actual-curve issuer at Copy/SetCurve, retaining the native prefix.
/// # Errors
/// The original split/notification errors or checked identity issuance errors.
pub fn make_vertex_split_edge_with_curve_identity(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    env: &mut edge::NotifyEnv<'_>,
    curve_identity: CurveIdentity<'_>,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_curve_identity_state(
        k,
        b,
        edge_id,
        parameter,
        &mut edge::NotifyState::from_env(env),
        curve_identity,
    )
}

/// Split through the actual kernel context with checked curve identity issuance.
/// # Errors
/// Original split errors or identity issuance failure after the retained prefix.
pub fn make_vertex_split_edge_with_kernel_curve_identity(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    stores: &mut edge::NotificationStores<'_>,
    curve_identity: CurveIdentity<'_>,
) -> Result<SplitEdgeOutput> {
    make_vertex_split_edge_with_curve_identity_state(
        k,
        b,
        edge_id,
        parameter,
        &mut edge::NotifyState::from_kernel_stores(stores),
        curve_identity,
    )
}

/// Where [`make_vertex_split_edge`] puts a split of an edge at a parameter, by its own
/// near-end test ([`split_lands`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitLands {
    /// Strictly inside the edge: the split makes a new vertex there.
    Inside,
    /// Onto the edge's start vertex: the split is refused and returns that vertex.
    AtStart(VertexId),
    /// Onto the edge's end vertex (the start wins where both ends are near).
    AtEnd(VertexId),
}

/// The split's near-end test at a parameter inside the edge's interval: whether it falls on
/// the start, on the end, and the end vertices it reached by arc length and not by parameter
/// (start, end), which the split marks inexact.
#[derive(Debug, Clone, Copy)]
struct NearEnds {
    start: bool,
    end: bool,
    by_length: [Option<VertexId>; 2],
}

/// The near-end test of [`make_vertex_split_edge`] of `edge_id` at `parameter`, a parameter of
/// `interval` (the edge's, widened by `scaled_zero`), with no edit: the scaled parameter gap,
/// then the 2-sample and 10-sample arc lengths to each end against that end vertex's tolerance.
/// It reads `b` and evaluates the edge's curve, which reads no Boolean state of the kernel's
/// context, so the split (under that state) and [`split_lands`] (outside it) agree.
fn near_ends(
    k: &Kernel,
    b: &Brep,
    edge_id: EdgeId,
    parameter: f64,
    interval: Extent1d,
    scaled_zero: f64,
) -> Result<NearEnds> {
    // A split strictly inside the interval (beyond the curve's trim knot-snap floor)
    // may lie within `EFF_ZERO_PARAM` (1e-8) of an end while sitting many tolerances
    // away in 3D on a large edge parameterised on `[0, 1]` (e.g. a 2e-5 split on an
    // R = 38_000 torus seam is at `t = 8.4e-11`). Check 3D arc length against the end
    // vertex's tolerance before collapsing onto the end vertex; keep the parameter-zero
    // snap when the end vertex carries no positive tolerance. Curves whose trim
    // delegates to a 2D curve (such as `CrvOnSurf`) still use the 2D `100 * scaled_zero`
    // snap band, so gate them at that band so both split pieces meet at the new vertex.
    let has_3d_trim_floor = matches!(
        b.edge(edge_id)?.curve.as_ref().map(Curve::kind),
        Some(
            crate::curve::curve::CurveKind::BSpline(_)
                | crate::curve::curve::CurveKind::Ellipse(_)
                | crate::curve::curve::CurveKind::Hyperbola(_)
                | crate::curve::curve::CurveKind::Parabola(_)
                | crate::curve::curve::CurveKind::Line(_)
        )
    );
    let min_param_gap = if has_3d_trim_floor {
        crate::geom::tol::scaled_zero2(&interval.min(), &interval.max())
            .max(crate::math::EFF_ZERO * (1.0 + parameter.abs()))
    } else {
        100.0 * crate::math::EFF_ZERO * (1.0 + parameter.abs())
    };
    let mut near_start = parameter < interval.min() + min_param_gap;
    let mut near_end = parameter > interval.max() - min_param_gap;
    let mut by_length = [None, None];
    if !near_start && !near_end {
        let start_ivl = Extent1d::from_min_max(interval.min(), parameter);
        let end_ivl = Extent1d::from_min_max(parameter, interval.max());
        let curve = required(b.edge(edge_id)?.curve.as_ref(), "split edge has no curve")?;
        let dist_to_start = curve.approximate_length(k, &start_ivl, 2, false)?.0;
        let dist_to_end = curve.approximate_length(k, &end_ivl, 2, false)?.0;
        let start = required(
            edge::start_vertex(b, edge_id)?,
            "split edge has no start vertex",
        )?;
        let end = required(
            edge::other_vertex(b, edge_id, Some(start))?,
            "split edge has no end vertex",
        )?;
        let start_tol = b.vertex(start)?.tolerance;
        let end_tol = b.vertex(end)?.tolerance;
        let param_near_start = parameter < interval.min() + scaled_zero;
        let param_near_end = parameter > interval.max() - scaled_zero;
        if (start_tol <= crate::math::EFF_ZERO && param_near_start)
            || (dist_to_start < start_tol
                && curve.approximate_length(k, &start_ivl, 10, false)?.0 < start_tol)
        {
            near_start = true;
        }
        if (end_tol <= crate::math::EFF_ZERO && param_near_end)
            || (dist_to_end < end_tol
                && curve.approximate_length(k, &end_ivl, 10, false)?.0 < end_tol)
        {
            near_end = true;
        }
        if near_start && !param_near_start {
            by_length[0] = Some(start);
        }
        if near_end && !param_near_end {
            by_length[1] = Some(end);
        }
    }
    Ok(NearEnds {
        start: near_start,
        end: near_end,
        by_length,
    })
}

/// Where a split of `edge_id` at `parameter` falls, by [`make_vertex_split_edge`]'s own
/// near-end test, without splitting: a query that edits and notifies nothing, so it does not
/// mark an end it reaches by arc length inexact, as the split does.
///
/// Not upstream: SMLib has the test only inside `MakeVertexSplitEdge`.
///
/// # Errors
/// [`SolidError::invalid_input`] for a parameter outside the edge's interval (by the split's
/// scaled zero; the split returns no vertex there); an invalid graph; evaluator errors.
pub fn split_lands(k: &Kernel, b: &Brep, edge_id: EdgeId, parameter: f64) -> Result<SplitLands> {
    let scaled_zero = EFF_ZERO_PARAM * (1.0 + parameter.abs());
    let interval = b.edge(edge_id)?.interval;
    if !interval.contains_value(parameter, scaled_zero) {
        return Err(SolidError::invalid_input(
            OP,
            "split parameter outside the edge's interval",
        ));
    }
    let near = near_ends(k, b, edge_id, parameter, interval, scaled_zero)?;
    if near.start {
        return Ok(SplitLands::AtStart(required(
            edge::start_vertex(b, edge_id)?,
            "split edge has no start vertex",
        )?));
    }
    if near.end {
        return Ok(SplitLands::AtEnd(required(
            edge::end_vertex(b, edge_id)?,
            "split edge has no end vertex",
        )?));
    }
    Ok(SplitLands::Inside)
}

pub(crate) fn make_vertex_split_edge_with_curve_identity_state(
    k: &mut Kernel,
    b: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
    state: &mut edge::NotifyState<'_>,
    curve_identity: CurveIdentity<'_>,
) -> Result<SplitEdgeOutput> {
    let out = SplitEdgeOutput::default();
    if !b.editing_enabled() {
        return Ok(out);
    }
    state.with_doing_boolean(k, |k, state| {
        let scaled_zero = EFF_ZERO_PARAM * (1.0 + parameter.abs());
        let interval = b.edge(edge_id)?.interval;
        if !interval.contains_value(parameter, scaled_zero) {
            return Ok(out);
        }
        let near = near_ends(k, b, edge_id, parameter, interval, scaled_zero)?;
        // an end reached by arc length and not by parameter is no longer exact (start first)
        for v in near.by_length.into_iter().flatten() {
            vertex::set_exact(b, v, false)?;
        }
        if near.start {
            return Ok(SplitEdgeOutput {
                vertex: edge::start_vertex(b, edge_id)?,
                ..out
            });
        }
        if near.end {
            return Ok(SplitEdgeOutput {
                vertex: edge::end_vertex(b, edge_id)?,
                ..out
            });
        }

        let edge_ref = (state.key_of)(EntityRef::Edge(edge_id));
        state.with_env(k, |env| {
            ignore_status(edge::notify(
                b,
                edge_id,
                env,
                NotifyOperation::PreEdit,
                [Some(edge_ref), Some(brep_ref(b)), None],
            ))
        })?;
        for face in edge::faces(b, edge_id, None)? {
            state.with_env(k, |env| face_notify(b, face, env, NotifyOperation::PreEdit))?;
            b.face(face)?;
        }
        let start = required(edge::start_vertex(b, edge_id)?, "split edge without start")?;
        let end = required(edge::end_vertex(b, edge_id)?, "split edge without end")?;
        let new_edge = b.add_edge_record(crate::topology::Edge {
            vertices: [start, end],
            edgeuses: Vec::new(),
            interval: Extent1d::new(),
            tolerance: 0.0,
            curve: None,
        })?;
        let new_vertex = b.add_vertex_record(Vertex::default())?;
        register_state_entities(
            state,
            &[EntityRef::Edge(new_edge), EntityRef::Vertex(new_vertex)],
        );
        // `SER(sIvl1.SetMinMax(..))`, `SER(sIvl2.SetMinMax(..))` (fork 60a8a51): a split
        // parameter outside the edge's interval fails here instead of being swapped in
        interval.clone().set_min_max(interval.min(), parameter)?;
        interval.clone().set_min_max(parameter, interval.max())?;
        let mut ivl1 = Extent1d::from_min_max(interval.min(), parameter);
        let mut ivl2 = Extent1d::from_min_max(parameter, interval.max());
        let primary = required(
            edge::primary_edgeuse(b, edge_id)?,
            "split edge without primary use",
        )?;
        let same = b.edgeuse(primary)?.orientation == OrientType::Same;
        let lower = (state.key_of)(EntityRef::Edge(if same { edge_id } else { new_edge }));
        let upper = (state.key_of)(EntityRef::Edge(if same { new_edge } else { edge_id }));
        state.with_env(k, |env| {
            crate::geom::object::report_boundary_edit(
                env.context.as_deref_mut(),
                crate::geom::object::BoundaryEdit::BeginSplit {
                    parent: edge_ref,
                    lower,
                    upper,
                    bounds: [interval.min(), interval.max()],
                    at: parameter,
                },
            );
            Ok(())
        })?;
        edge::set_interval(b, edge_id, if same { &ivl1 } else { &ivl2 })?;
        edge::set_interval(b, new_edge, if same { &ivl2 } else { &ivl1 })?;
        let lower_source;
        let upper_source;
        let record_sources;
        let (mut copied, copy_source) = {
            let source = required(b.edge(edge_id)?.curve.as_ref(), "split edge without curve")?;
            let work = source.source_domain_observation_work();
            record_sources = state.with_env(k, |env| {
                Ok(work.is_some_and(|work| {
                    crate::geom::object::reserve_boundary_source_work(
                        env.context.as_deref_mut(),
                        work,
                    )
                }))
            })?;
            if record_sources {
                source.copy_with_source(k)?
            } else {
                (
                    source.copy(k)?,
                    crate::nurbs::b_spline_curve_n_lib::CopySourceOutcome::Uncertified,
                )
            }
        };
        let old_curve_ref = state.with_env(k, |env| {
            let curve = required(
                b.edge_mut(edge_id)?.curve.as_mut(),
                "split edge without curve",
            )?;
            curve_identity.resolve(edge_id, curve, env)
        })?;
        let new_curve_ref =
            state.with_env(k, |env| curve_identity.resolve(new_edge, &mut copied, env))?;
        state.with_env(k, |env| {
            ignore_status(edge::set_curve(
                b,
                new_edge,
                Some(copied),
                edge::SetCurveOptions {
                    delete_old_curve: false,
                    ..edge::SetCurveOptions::default()
                },
                env,
                [Some(new_curve_ref), None],
            ))
        })?;
        state.with_env(k, |env| set_curve_owner(b, new_edge, env, new_curve_ref))?;
        state.with_env(k, |env| {
            ignore_status(crate::geom::a_object::notify(
                env.attributes,
                env.context.as_deref_mut(),
                NotifyOperation::Split,
                old_curve_ref,
                Some(old_curve_ref),
                Some(new_curve_ref),
                Some(edge_ref),
            ))
        })?;
        let split_parameter;
        if same {
            let curve = required(
                b.edge_mut(edge_id)?.curve.as_mut(),
                "split edge without curve",
            )?;
            lower_source = if record_sources {
                curve.trim_with_source(
                    k,
                    &mut ivl1,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?
            } else {
                curve.trim(
                    k,
                    &mut ivl1,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                crate::nurbs::b_spline_curve_n_lib::TrimSourceOutcome::Uncertified
            };
            split_parameter = ivl1.max();
            let curve = required(
                b.edge_mut(new_edge)?.curve.as_mut(),
                "new split edge without curve",
            )?;
            upper_source = if record_sources {
                curve.trim_with_source(
                    k,
                    &mut ivl2,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?
            } else {
                curve.trim(
                    k,
                    &mut ivl2,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                crate::nurbs::b_spline_curve_n_lib::TrimSourceOutcome::Uncertified
            };
            edge::set_interval(b, edge_id, &ivl1)?;
            edge::set_interval(b, new_edge, &ivl2)?;
        } else {
            let curve = required(
                b.edge_mut(edge_id)?.curve.as_mut(),
                "split edge without curve",
            )?;
            upper_source = if record_sources {
                curve.trim_with_source(
                    k,
                    &mut ivl2,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?
            } else {
                curve.trim(
                    k,
                    &mut ivl2,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                crate::nurbs::b_spline_curve_n_lib::TrimSourceOutcome::Uncertified
            };
            split_parameter = ivl2.min();
            let curve = required(
                b.edge_mut(new_edge)?.curve.as_mut(),
                "new split edge without curve",
            )?;
            lower_source = if record_sources {
                curve.trim_with_source(
                    k,
                    &mut ivl1,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?
            } else {
                curve.trim(
                    k,
                    &mut ivl1,
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                crate::nurbs::b_spline_curve_n_lib::TrimSourceOutcome::Uncertified
            };
            edge::set_interval(b, edge_id, &ivl2)?;
            edge::set_interval(b, new_edge, &ivl1)?;
        }
        let point = required(b.edge(edge_id)?.curve.as_ref(), "split edge without curve")?
            .evaluate_point(k, split_parameter)?;
        state.with_env(k, |env| {
            ignore_status(set_vertex_point(b, new_vertex, point, env))
        })?;
        let original_uses = edge::edgeuses(b, edge_id, None, None)?;
        if original_uses.len() % 2 != 0 {
            return Err(SolidError::invalid_input(
                OP,
                "split edge has an incomplete mated pair",
            ));
        }
        let mut new_uses = Vec::new();
        let mut new_vertexuses = Vec::new();
        for _ in &original_uses {
            let eu = b.add_edgeuse_record(crate::topology::Edgeuse {
                edge: Some(new_edge),
                ..crate::topology::Edgeuse::default()
            })?;
            b.edge_mut(new_edge)?.edgeuses.push(eu);
            new_uses.push(eu);
            let vu = b.add_vertexuse_record(Vertexuse {
                vertex: Some(new_vertex),
                ..Vertexuse::default()
            })?;
            b.vertex_mut(new_vertex)?.vertexuses.push(vu);
            register_state_entities(state, &[EntityRef::Edgeuse(eu), EntityRef::Vertexuse(vu)]);
            new_vertexuses.push(vu);
        }
        for ((old_pair, new_pair), vu_pair) in original_uses
            .chunks_exact(2)
            .zip(new_uses.chunks_exact(2))
            .zip(new_vertexuses.chunks_exact(2))
        {
            let (&old1, &old2) = (
                required(old_pair.first(), "missing original pair")?,
                required(old_pair.get(1), "missing original mate")?,
            );
            let (&new1, &new2) = (
                required(new_pair.first(), "missing new pair")?,
                required(new_pair.get(1), "missing new mate")?,
            );
            let (&vu1, &vu2) = (
                required(vu_pair.first(), "missing split vertexuse")?,
                required(vu_pair.get(1), "missing split mate vertexuse")?,
            );
            let original1 = b.edgeuse(old1)?.clone();
            let original2 = b.edgeuse(old2)?.clone();
            let first = b.edgeuse_mut(new1)?;
            first.owner = original1.owner;
            first.vertexuse = Some(vu1);
            first.orientation = original1.orientation;
            b.vertexuse_mut(vu1)?.owner = VertexuseOwner::Edgeuse(Some(new1));
            if matches!(original1.owner, crate::topology::EdgeuseOwner::Loopuse(_)) {
                b.edgeuse_mut(new1)?.ccw = original1.ccw;
                if let Some(ccw) = original1.ccw {
                    b.edgeuse_mut(ccw)?.cw = Some(new1);
                }
                b.edgeuse_mut(old1)?.ccw = Some(new1);
                b.edgeuse_mut(new1)?.cw = Some(old1);
            }
            let old_vu = required(original2.vertexuse, "original mate without vertexuse")?;
            let second = b.edgeuse_mut(new2)?;
            second.owner = original2.owner;
            second.vertexuse = Some(old_vu);
            second.orientation = original2.orientation;
            b.vertexuse_mut(old_vu)?.owner = VertexuseOwner::Edgeuse(Some(new2));
            b.edgeuse_mut(old2)?.vertexuse = Some(vu2);
            b.vertexuse_mut(vu2)?.owner = VertexuseOwner::Edgeuse(Some(old2));
            if matches!(original2.owner, crate::topology::EdgeuseOwner::Loopuse(_)) {
                // Read the CURRENT CW link: the first insertion can have changed it.
                let cw = b.edgeuse(old2)?.cw;
                b.edgeuse_mut(new2)?.cw = cw;
                if let Some(cw) = cw {
                    b.edgeuse_mut(cw)?.ccw = Some(new2);
                }
                b.edgeuse_mut(old2)?.cw = Some(new2);
                b.edgeuse_mut(new2)?.ccw = Some(old2);
            }
        }
        let for_tessellation = state
            .attributes
            .find_attribute(b.key(), crate::geom::attribute::ids::TESSELLATING)
            .is_some();
        // (the trims above end at a knot within a pole of the edge's own ends)
        let moved_ends = [ivl1.min() - interval.min(), ivl2.max() - interval.max()];
        for (old_pair, new_pair) in original_uses.chunks_exact(2).zip(new_uses.chunks_exact(2)) {
            let old1 = *required(old_pair.first(), "missing original pair")?;
            let orientation = b.edgeuse(old1)?.orientation;
            for (&old, &new) in old_pair.iter().zip(new_pair) {
                split_uv_trim(
                    k,
                    b,
                    SplitUvInput {
                        original: old,
                        new,
                        point,
                        parameter: split_parameter,
                        scaled_zero: 100.0 * crate::math::EFF_ZERO * (1.0 + split_parameter.abs()),
                        orientation,
                        for_tessellation,
                        moved_ends,
                    },
                )?;
            }
        }
        let tolerance = b.edge(edge_id)?.tolerance;
        ignore_status(edge::set_tolerance(b, new_edge, tolerance, true, true))?;
        ignore_status(vertex::set_tolerance(b, new_vertex, tolerance, true, true))?;
        carry_trim_cover_raise(b, edge_id, new_edge, new_vertex)?;
        insert_brep_entity(b, EntityRef::Edge(new_edge))?;
        insert_brep_entity(b, EntityRef::Vertex(new_vertex))?;
        state.with_env(k, |env| {
            brep_notify(
                b,
                env,
                NotifyOperation::AddToBrep,
                EntityRef::Vertex(new_vertex),
                None,
                None,
            )
        })?;
        state.with_env(k, |env| {
            brep_notify(
                b,
                env,
                NotifyOperation::SplitInBrep,
                EntityRef::Edge(edge_id),
                Some(EntityRef::Edge(new_edge)),
                None,
            )
        })?;
        sync_edge_cache(b, edge_id)?;
        sync_edge_cache(b, new_edge)?;
        state.with_env(k, |env| {
            crate::geom::object::report_boundary_edit(
                env.context.as_deref_mut(),
                crate::geom::object::BoundaryEdit::CommitSplit {
                    parent: edge_ref,
                    copy_source,
                    lower_source,
                    upper_source,
                },
            );
            Ok(())
        })?;
        Ok(SplitEdgeOutput {
            split: true,
            edges: Some([edge_id, new_edge]),
            vertex: Some(new_vertex),
        })
    })
}

/// (not upstream) The split `edge`'s cover raise ([`crate::topology::TrimCoverRaises`]) goes to
/// its new piece and vertex while each holds the raised tolerance, so fits along them match.
fn carry_trim_cover_raise(
    b: &mut Brep,
    edge: EdgeId,
    new_edge: EdgeId,
    new_vertex: VertexId,
) -> Result<()> {
    let Some(&(before, after)) = b.trim_cover_raises().edges.get(&edge) else {
        return Ok(());
    };
    if b.edge(edge)?.tolerance.to_bits() != after.to_bits() {
        return Ok(());
    }
    let mut record = b.trim_cover_raises().clone();
    if b.edge(new_edge)?.tolerance.to_bits() == after.to_bits() {
        record.edges.insert(new_edge, (before, after));
    }
    if b.vertex(new_vertex)?.tolerance.to_bits() == after.to_bits() {
        record.vertices.insert(new_vertex, (before, after));
    }
    b.set_trim_cover_raises(record);
    Ok(())
}

/// Inputs for `MakeEdgeInFaceWithVU`. Optional geometry is owned, as the native
/// operation consumes its optional trim and drop-failure record.
#[derive(Debug, Clone)]
pub struct EdgeInFaceInput {
    /// Initial target face; a shared VU face may replace it upstream.
    pub face: Option<FaceId>,
    /// Start and end VUs; null is a defined ordinary error.
    pub vertices: [Option<VertexuseId>; 2],
    /// Required 3D curve.
    pub curve: Option<Curve>,
    /// Optional UV trim curve.
    pub uv_trim: Option<Curve>,
    /// Optional state consumed with the UV trim.
    pub drop_fail:
        Option<Box<crate::surface::surface::p2::DropCurveFail<crate::topology::ObjectHandle>>>,
    /// Parameter interval of the 3D curve.
    pub interval: Extent1d,
    /// Direction of the new edge relative to its curve.
    pub orientation: OrientType,
    /// Converted `SmZoneTol3d` used for the curve.
    pub curve_zone_tol_3d: f64,
}

/// The edge created by `MakeEdgeInFaceWithVU`, and the optional split loop/face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeInFaceOutput {
    /// Newly created manifold edge.
    pub edge: EdgeId,
    /// Newly created loop when both vertices belong to the same loop.
    pub loop_: Option<LoopId>,
    /// Newly created face when insertion splits the original face.
    pub face: Option<FaceId>,
}

/// `MakeEdgeInFaceWithVU`'s defined null/editing/VU-compatibility failures.
///
/// # Errors
/// Null face/curve, disabled editing or incompatible VUs, then dependency errors
/// from curve projection/face editing. No topology success is simulated.
pub fn make_edge_in_face_with_vu(
    k: &Kernel,
    b: &mut Brep,
    input: EdgeInFaceInput,
    env: &mut edge::NotifyEnv<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> crate::geom::object::ObjectRef,
) -> Result<EdgeInFaceOutput> {
    make_edge_in_face_with_vu_with_curve_identity(
        k,
        b,
        input,
        env,
        CurveIdentity::Legacy(curve_ref),
    )
}

/// Install the actual input Curve using checked identity issuance before `SetCurve`.
/// # Errors
/// Original construction/notification errors or checked identity issuance errors.
pub fn make_edge_in_face_with_vu_with_curve_identity(
    k: &Kernel,
    b: &mut Brep,
    input: EdgeInFaceInput,
    env: &mut edge::NotifyEnv<'_>,
    curve_identity: CurveIdentity<'_>,
) -> Result<EdgeInFaceOutput> {
    use crate::topology::{
        face::{p1 as fp1, p2 as fp2},
        loopuse as lu,
    };
    let face = input
        .face
        .ok_or_else(|| failure(TopologyFailure::NoFaceGiven))?;
    let mut curve = input.curve.ok_or_else(|| {
        Failure::new(OP, TopologyFailure::NoCurveGiven)
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
    })?;
    if !b.editing_enabled() {
        return Err(failure(TopologyFailure::EditingDisabled));
    }
    let [Some(start), Some(mut end)] = input.vertices else {
        return Err(failure(TopologyFailure::VertexusesNotGiven));
    };
    for vu in [start, end] {
        if !matches!(
            b.vertexuse(vu)?.owner,
            VertexuseOwner::Edgeuse(_) | VertexuseOwner::Loopuse(_)
        ) {
            return Err(Failure::new(OP, TopologyFailure::VertexUseNotOnFace)
                .with_status(SM_ERR)
                .into_error());
        }
    }
    let start_faceuse = vertexuse::faceuse(b, start)?;
    if start_faceuse != vertexuse::faceuse(b, end)? {
        return Err(failure(TopologyFailure::VertexusesOnDifferentFaces));
    }
    let fu = required(start_faceuse, "VU pair has no faceuse")?;
    let actual_face = required(b.faceuse(fu)?.face, "VU faceuse has no face")?;
    let face = if face == actual_face {
        face
    } else {
        actual_face
    };
    let listened = env
        .context
        .as_deref()
        .is_some_and(crate::geom::context::Context::has_notify_observers);
    let face_synced_before = !listened && b.is_face_cache_synced(face);
    let start_vertex = required(b.vertexuse(start)?.vertex, "start VU without vertex")?;
    let end_vertex = required(b.vertexuse(end)?.vertex, "end VU without vertex")?;
    let domain = required(b.face(face)?.surface.as_ref(), "face without surface")?
        .natural_uv_domain_with_nurb(k)?;
    let (end_orientation, t_start, t_end) = if input.orientation == OrientType::Same {
        (
            OrientType::Opposite,
            input.interval.min(),
            input.interval.max(),
        )
    } else {
        (OrientType::Same, input.interval.max(), input.interval.min())
    };
    // Decide before editing: a full periodic cut can split the boundary without
    // separating the face. A same-vertex/same-loop connection alone is insufficient.
    // Implementation restriction: only SmCrvOnSurf seams, as supplied by
    // SplitAtSeam, are recognized using their defining UV curves. Equivalent
    // SmCircle or SmBSplineCurve seams are not yet recognized and follow the
    // existing same-loop face-splitting path. This curve-type restriction is
    // an implementation limitation, not a requirement of the BRep topology.
    let new_loop_without_new_face = match curve.kind() {
        crate::curve::curve::CurveKind::CrvOnSurf(on_surf) => {
            super::p1::is_first_nonseparating_seam(
                k,
                b,
                face,
                start,
                end,
                on_surf,
                &input.interval,
            )?
        }
        _ => false,
    };

    let edge_id = b.add_edge_record(crate::topology::Edge::new([start_vertex, end_vertex]))?;
    let mut uses = Vec::new();
    let mut vertexuses = Vec::new();
    for _ in 0..4 {
        uses.push(b.add_edgeuse_record(crate::topology::Edgeuse::default())?);
    }
    for _ in 0..4 {
        vertexuses.push(b.add_vertexuse_record(Vertexuse::default())?);
    }
    register_entities(env, &[EntityRef::Edge(edge_id)]);
    // This actual allocation precedes the original first SetCurve notification.
    // An observer may track pending birth; it is not source/coverage evidence.
    if crate::geom::object::reserve_boundary_source_work(env.context.as_deref_mut(), 4) {
        let target = (env.key_of)(EntityRef::Edge(edge_id));
        crate::geom::object::report_boundary_edit(
            env.context.as_deref_mut(),
            crate::geom::object::BoundaryEdit::FreshAllocated { target },
        );
    }
    for &eu in &uses {
        register_entities(env, &[EntityRef::Edgeuse(eu)]);
    }
    for &vu in &vertexuses {
        register_entities(env, &[EntityRef::Vertexuse(vu)]);
    }
    let [eu1, eu2, eu3, eu4] = uses.as_slice() else {
        return Err(SolidError::invalid_input(
            OP,
            "insertion allocation incomplete",
        ));
    };
    let [eu1, eu2, eu3, eu4] = [*eu1, *eu2, *eu3, *eu4];
    let mut uv_trim = input.uv_trim;
    let mut drop_fail = input.drop_fail;
    let mut max_dist = 0.0;
    let mut deviation = 0.0;
    if uv_trim.is_none() {
        drop_fail = None;
        let face_record = b.face(face)?;
        let surface = required(face_record.surface.as_ref(), "face without surface")?
            .clone_for_evaluation()?;
        let uv_domain = face_record.uv_domain;
        let face_tolerance = face_record.tolerance;
        let dropped = drop_edge_curve_in_face(
            k,
            b,
            face,
            &surface,
            &uv_domain,
            &curve,
            &input.interval,
            face_tolerance,
        )?;
        let mut curves = dropped.uv_curves;
        max_dist = dropped.max_drop_to_surf;
        deviation = dropped.max_approx_dev;
        if curves.len() == 1 {
            uv_trim = curves.pop();
            // pThisUVDropCurveFail is NULL and passed by value in the pinned
            // native signature, so projection cannot populate this pointer.
        }
    }
    let curve_identity = curve_identity.resolve(edge_id, &mut curve, env)?;
    // The native excessive-distance SE(SM_ERR) is logging-only.
    ignore_status(edge::set_curve(
        b,
        edge_id,
        Some(curve),
        edge::SetCurveOptions {
            delete_old_curve: false,
            ..edge::SetCurveOptions::default()
        },
        env,
        [Some(curve_identity), None],
    ))?;
    set_curve_owner(b, edge_id, env, curve_identity)?;
    b.edge_mut(edge_id)?.interval = input.interval;
    let start_lu = required(vertexuse::loopuse(b, start)?, "start VU without loopuse")?;
    let end_lu = required(vertexuse::loopuse(b, end)?, "end VU without loopuse")?;
    let start_loop = required(b.loopuse(start_lu)?.loop_, "start loopuse without loop")?;
    let end_loop = required(b.loopuse(end_lu)?.loop_, "end loopuse without loop")?;
    for ((eu, vu), orientation) in uses.into_iter().zip(vertexuses).zip([
        input.orientation,
        end_orientation,
        input.orientation,
        end_orientation,
    ]) {
        b.edge_mut(edge_id)?.edgeuses.push(eu);
        let record = b.edgeuse_mut(eu)?;
        record.edge = Some(edge_id);
        record.vertexuse = Some(vu);
        record.orientation = orientation;
        b.vertexuse_mut(vu)?.owner = VertexuseOwner::Edgeuse(Some(eu));
    }
    let mut seam = SurfParamType::Neither;
    let mut original_trim_owner = None;
    if let Some(mut trim) = uv_trim {
        // The native parameter has static type SmBSplineCurve*, so other kinds
        // cannot be supplied safely through that interface.
        if !matches!(
            trim.kind(),
            crate::curve::curve::CurveKind::BSpline(_)
                | crate::curve::curve::CurveKind::Line(_)
                | crate::curve::curve::CurveKind::Ellipse(_)
                | crate::curve::curve::CurveKind::Hyperbola(_)
                | crate::curve::curve::CurveKind::Parabola(_)
        ) {
            return Err(SolidError::invalid_input(
                OP,
                "UV trim must derive from SmBSplineCurve",
            ));
        }
        // Attach the first curve before copying, matching the native lifecycle.
        let top = if b.edgeuse(eu1)?.orientation == OrientType::Same {
            eu1
        } else {
            eu2
        };
        // SetOwner(pEu): named by the caller's key, recorded as for the edge's curve
        // (`set_curve_owner`) so the B-rep's checks name the edge use alike
        let top_owner = (env.key_of)(EntityRef::Edgeuse(top));
        trim.set_owner(Some(top_owner), None);
        b.set_geometry_owner_key(EntityRef::Edgeuse(top), Some(top_owner));
        b.edgeuse_mut(top)?.uv_trim_curve = Some(trim);
        b.edgeuse_mut(top)?.drop_curve_fail = drop_fail;
        let mut copy =
            required(b.edgeuse(top)?.uv_trim_curve.as_ref(), "trim disappeared")?.copy(k)?;
        let fail_copy = b.edgeuse(top)?.drop_curve_fail.as_ref().map(|fail| {
            let mut copy = Box::new(crate::surface::surface::p2::DropCurveFail::default());
            copy.assign(fail);
            copy
        });
        seam = required(b.edgeuse(top)?.uv_trim_curve.as_ref(), "trim disappeared")?
            .is_domain_boundary(k, &domain, crate::math::EFF_ZERO)?;
        // Not upstream (WR-361): a domain boundary is a seam only where the surface
        // closes across it. Upstream takes every trim on the boundary for a seam, so
        // an edge along an open boundary (a sliver along a plane face's side) got its
        // other edge use's trim moved to the opposite side of the domain, off its edge
        seam = seam_if_closed(k, b, face, &domain, seam)?;
        if seam != SurfParamType::Neither {
            let translation = match seam {
                SurfParamType::UMin => Vec3::new(domain.x_length(), 0.0, 0.0),
                SurfParamType::UMax => Vec3::new(-domain.x_length(), 0.0, 0.0),
                SurfParamType::VMin => Vec3::new(0.0, domain.y_length(), 0.0),
                SurfParamType::VMax => Vec3::new(0.0, -domain.y_length(), 0.0),
                _ => Vec3::ZERO,
            };
            let mut transform = Axis2Placement::default();
            transform.translate(translation);
            copy.transform(k, &transform, None)?;
        }
        let bottom = if b.edgeuse(eu4)?.orientation == OrientType::Same {
            eu4
        } else {
            eu3
        };
        let bottom_owner = (env.key_of)(EntityRef::Edgeuse(bottom));
        copy.set_owner(Some(bottom_owner), None);
        b.set_geometry_owner_key(EntityRef::Edgeuse(bottom), Some(bottom_owner));
        b.edgeuse_mut(bottom)?.uv_trim_curve = Some(copy);
        b.edgeuse_mut(bottom)?.drop_curve_fail = fail_copy;
        original_trim_owner = Some(top);
    }
    b.edge_mut(edge_id)?.tolerance = crate::math::max3(
        (max_dist * max_dist + deviation * deviation).sqrt(),
        input.curve_zone_tol_3d,
        b.tolerance(),
    );
    face_notify(b, face, env, NotifyOperation::PreEdit)?;
    insert_brep_entity(b, EntityRef::Edge(edge_id))?;
    let mut output = EdgeInFaceOutput {
        edge: edge_id,
        loop_: None,
        face: None,
    };
    let cache_delta = if start_loop == end_loop {
        edge::insert_manifold_edge_end(b, edge_id, Some(start), true)?;
        let old_top = required(
            vertexuse::loopuse(b, start)?,
            "inserted start without loopuse",
        )?;
        remove_old_loop_vertices(b, start)?;
        if start_vertex == end_vertex {
            let fu1 = required(fp2::upward_faceuse(b, face)?, "face without upward use")?;
            let fu2 = required(b.faceuse(fu1)?.mate, "faceuse without mate")?;
            let lu1 = *required(b.faceuse(fu1)?.loopuses.first(), "face without top loopuse")?;
            let lu2 = *required(
                b.faceuse(fu2)?.loopuses.first(),
                "face without bottom loopuse",
            )?;
            for (eu, lu) in [(eu1, lu1), (eu4, lu1), (eu2, lu2), (eu3, lu2)] {
                b.edgeuse_mut(eu)?.owner = crate::topology::EdgeuseOwner::Loopuse(Some(lu));
            }
            let curve = required(
                b.edge(edge_id)?.curve.as_ref(),
                "inserted edge without curve",
            )?
            .clone();
            let tolerance = b.tolerance();
            end = find_vertex_sector(
                k,
                b,
                VertexSectorInput {
                    face,
                    vertex: end_vertex,
                    curve: &curve,
                    uv_trim: None,
                    parameter: t_end,
                    other_parameter: t_start,
                    orientation: end_orientation,
                    tolerance,
                    validate_sector: false,
                },
            )?
            .unwrap_or(end);
        }
        edge::insert_manifold_edge_end(b, edge_id, Some(end), false)?;
        let mut off_domain = None;
        let (new_face, new_fu1, new_fu2) = if new_loop_without_new_face {
            let fu1 = required(fp2::upward_faceuse(b, face)?, "face without upward use")?;
            let fu2 = required(b.faceuse(fu1)?.mate, "faceuse without mate")?;
            (None, fu1, fu2)
        } else {
            // separating cut: create one new face, in the split face's shell as `GetShell`
            // reads it, through its primary face use (the port's `Face::shell` is a cache
            // the native shell moves do not maintain)
            let cached_shell = b.face(face)?.shell;
            let shell = match b.face(face)?.faceuse {
                Some(fu) => b.faceuse(fu)?.shell.unwrap_or(cached_shell),
                None => cached_shell,
            };
            let new_face = b.add_face_record(crate::topology::Face::new(shell))?;
            let old_surface =
                required(b.face(face)?.surface.as_ref(), "split face without surface")?;
            // (WR-450: the copy keeps the old surface's parameterisation, so the trims of
            // the edge uses that move onto the new face stay on their edges)
            let mut surface = old_surface.copy_and_add_analytics(k)?;
            // (a copy of another kind is checked against the old surface on its natural
            // domain only: trims that leave it are dropped below)
            if std::mem::discriminant(old_surface.kind()) != std::mem::discriminant(surface.kind())
            {
                off_domain = Some(old_surface.natural_uv_domain_with_nurb(k)?);
            }
            let new_face_owner = (env.key_of)(EntityRef::Face(new_face));
            surface.set_owner(Some(new_face_owner));
            b.face_mut(new_face)?.surface = Some(surface);
            b.set_geometry_owner_key(EntityRef::Face(new_face), Some(new_face_owner));
            set_face_tolerance(b, new_face, b.tolerance(), true, true)?;
            b.face_mut(new_face)?.uv_domain = b.face(face)?.uv_domain;
            let new_fu1 = b.add_faceuse_record(crate::topology::Faceuse::default())?;
            let new_fu2 = b.add_faceuse_record(crate::topology::Faceuse::default())?;
            register_entities(
                env,
                &[
                    EntityRef::Face(new_face),
                    EntityRef::Faceuse(new_fu1),
                    EntityRef::Faceuse(new_fu2),
                ],
            );
            b.face_mut(new_face)?.faceuse = Some(new_fu1);
            for (fu, mate, orientation) in [
                (new_fu1, new_fu2, OrientType::Same),
                (new_fu2, new_fu1, OrientType::Opposite),
            ] {
                let record = b.faceuse_mut(fu)?;
                record.face = Some(new_face);
                record.mate = Some(mate);
                record.orientation = orientation;
            }
            let up = required(fp2::upward_faceuse(b, face)?, "face without upward use")?;
            let down = required(b.faceuse(up)?.mate, "faceuse without mate")?;
            let up_shell = required(b.faceuse(up)?.shell, "upward use without shell")?;
            let down_shell = required(b.faceuse(down)?.shell, "downward use without shell")?;
            shell_post_insert(b, up_shell, new_fu1)?;
            shell_post_insert(b, down_shell, new_fu2)?;
            insert_brep_entity(b, EntityRef::Face(new_face))?;
            (Some(new_face), new_fu1, new_fu2)
        };
        let new_loop = b.add_loop_record(Loop {
            face: new_face.unwrap_or(face),
            edges: Vec::new(),
            loopuse: None,
        })?;
        let new_lu1 = b.add_loopuse_record(Loopuse::default())?;
        let new_lu2 = b.add_loopuse_record(Loopuse::default())?;
        register_entities(
            env,
            &[
                EntityRef::Loop(new_loop),
                EntityRef::Loopuse(new_lu1),
                EntityRef::Loopuse(new_lu2),
            ],
        );
        b.loop_mut(new_loop)?.loopuse = Some(new_lu1);
        for (lu, mate, fu) in [(new_lu1, new_lu2, new_fu1), (new_lu2, new_lu1, new_fu2)] {
            *b.loopuse_mut(lu)? = Loopuse {
                loop_: Some(new_loop),
                mate: Some(mate),
                faceuse: Some(fu),
                orientation: OrientType::Same,
                ..Loopuse::default()
            };
            b.faceuse_mut(fu)?.loopuses.push(lu);
        }
        let old_bottom = required(b.loopuse(old_top)?.mate, "old loopuse without mate")?;
        for (lu, eu) in [
            (old_top, eu1),
            (old_bottom, eu2),
            (new_lu1, eu4),
            (new_lu2, eu3),
        ] {
            lu::collect_edgeuses(b, lu, Some(eu))?;
        }
        redistribute_seam_trims(k, b, edge_id, original_trim_owner, seam, &domain)?;
        ignore_status(edge::set_tolerance(
            b,
            edge_id,
            crate::math::max2(input.curve_zone_tol_3d, b.tolerance()),
            true,
            true,
        ))?;
        let delta = if let Some(new_face) = new_face {
            // separating cut
            // Not upstream: the loops' orientations are read from their UV trims first (the
            // sign of the trims' certified signed area, `face::p3::compute_loop_orientation`),
            // which every edge use here has: the new edge's were just set, the others' made
            // when their edges were. Upstream walks the loops' 3D curves (`TRUE`), dropping
            // each sample onto the surface, a point solve per sample: on a procedural round or
            // a spline wall that walk was a quarter of a cut. Trims that do not form a closed
            // connected loop, or whose area's sign the enclosure cannot decide, still go on to
            // that walk.
            let mut swapped = false;
            if !lu::is_outer_loop(b, start_loop)? {
                if let Some(orientation) = crate::error::ignored(compute_loop_orientation(
                    k, b, new_face, new_loop, None, false,
                ))? {
                    if orientation != OrientType::Same
                        && crate::error::ignored(compute_loop_orientation(
                            k, b, face, start_loop, None, false,
                        ))?
                        .is_some()
                    {
                        // The old-loop orientation is diagnostic only, even if opposite.
                        fp1::remove_loop(b, new_face, new_loop)?;
                        fp1::remove_loop(b, face, start_loop)?;
                        for (loop_, orientation) in [
                            (start_loop, OrientType::Same),
                            (new_loop, OrientType::Opposite),
                        ] {
                            let (a, z) = lu::loop_loopuses(b, loop_)?;
                            let z = required(z, "loop without mate")?;
                            b.loopuse_mut(a)?.orientation = orientation;
                            b.loopuse_mut(z)?.orientation = orientation;
                        }
                        fp1::insert_loop(b, new_face, start_loop)?;
                        fp1::insert_loop(b, face, new_loop)?;
                        swapped = true;
                    }
                }
            }
            // (the loops new_face has now, after the separating cut's swap, and again
            // after redistribute_inner_loops for the inner loops it moves over)
            if let Some(domain) = &off_domain {
                drop_trims_off_domain(k, b, new_face, domain)?;
            }
            let moved_loops =
                redistribute_inner_loops(k, b, face, new_face, start_loop, new_loop, env)?;
            if let Some(domain) = &off_domain {
                drop_trims_off_domain(k, b, new_face, domain)?;
            }
            FaceCacheDelta::SplitFace {
                new_face,
                swapped,
                start_loop,
                new_loop,
                moved_loops,
            }
        } else {
            // Both boundary cycles belong to this face. Put one seam side first;
            // the orthogonal seam will join the two cycles into its outer loop.
            faceuse_remove_loopuse(b, new_fu1, old_top)?;
            faceuse_remove_loopuse(b, new_fu2, old_bottom)?;
            faceuse_pre_insert_loopuse(b, new_fu1, old_top)?;
            faceuse_pre_insert_loopuse(b, new_fu2, old_bottom)?;
            for (i, loop_) in fp2::loops(b, face, false, None)?.into_iter().enumerate() {
                let orientation = if i == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                };
                let (a, z) = lu::loop_loopuses(b, loop_)?;
                let z = required(z, "loop without mate")?;
                b.loopuse_mut(a)?.orientation = orientation;
                b.loopuse_mut(z)?.orientation = orientation;
            }
            FaceCacheDelta::SameFaceNewLoop {
                start_loop,
                new_loop,
            }
        };
        output.loop_ = Some(new_loop);
        output.face = new_face;
        delta
    } else {
        let (mut keep, mut delete) = if lu::is_outer_loop(b, start_loop)? {
            (start_loop, end_loop)
        } else {
            (end_loop, start_loop)
        };
        let keep_lu = required(b.loop_(keep)?.loopuse, "kept loop without loopuse")?;
        let delete_lu = required(b.loop_(delete)?.loopuse, "deleted loop without loopuse")?;
        if lu::is_vertex_loopuse(b, keep_lu)? && !lu::is_vertex_loopuse(b, delete_lu)? {
            core::mem::swap(&mut keep, &mut delete);
        }
        edge::insert_manifold_edge_end(b, edge_id, Some(start), true)?;
        edge::insert_manifold_edge_end(b, edge_id, Some(end), false)?;
        let (mut top, bottom) = lu::loop_loopuses(b, keep)?;
        let mut bottom = required(bottom, "kept loopuse without mate")?;
        let fu = required(b.loopuse(top)?.faceuse, "kept loopuse without faceuse")?;
        if b.faceuse(fu)?.orientation != OrientType::Same {
            core::mem::swap(&mut top, &mut bottom);
        }
        lu::collect_edgeuses(b, top, Some(eu1))?;
        lu::collect_edgeuses(b, bottom, Some(eu2))?;
        remove_old_loop_vertices(b, start)?;
        remove_old_loop_vertices(b, end)?;
        redistribute_seam_trims(k, b, edge_id, original_trim_owner, seam, &domain)?;
        let delete_removed_from_face = b.loop_(delete)?.face == face;
        fp1::remove_loop(b, face, delete)?;
        delete_loop_records(b, delete, env)?;
        FaceCacheDelta::MergedLoops {
            keep,
            delete_removed_from_face,
        }
    };
    brep_notify(
        b,
        env,
        NotifyOperation::AddToBrep,
        EntityRef::Edge(edge_id),
        None,
        Some(curve_identity),
    )?;
    if let Some(new_face) = output.face {
        brep_notify(
            b,
            env,
            NotifyOperation::SplitInBrep,
            EntityRef::Face(face),
            Some(EntityRef::Face(new_face)),
            None,
        )?;
    } else {
        brep_notify(
            b,
            env,
            NotifyOperation::TrimNoSplitInBrep,
            EntityRef::Face(face),
            Some(EntityRef::Edge(edge_id)),
            None,
        )?;
    }
    if original_trim_owner.is_some() {
        ignore_status(edge::set_tolerance(b, edge_id, 2.0 * max_dist, true, true))?;
        ignore_status(edge::set_tolerance(b, edge_id, 2.0 * max_dist, true, true))?;
    }
    vertex::refresh_tolerance(b, start_vertex, false)?;
    vertex::refresh_tolerance(b, end_vertex, false)?;
    // Not upstream (WR-469): each vertex's tolerance grows to twice the farthest edge end
    // at it (the new edge's and every other edge's), so each end lies within half of it
    // (`AssertValid`).
    {
        let record = b.edge(edge_id)?;
        let curve = required(record.curve.as_ref(), "new edge without curve")?;
        let (curve_start, curve_end) = (
            curve.evaluate_point(k, t_start)?,
            curve.evaluate_point(k, t_end)?,
        );
        // the farthest end at the vertex, of the new edge and of every other edge there,
        // so that every end at the vertex lies within half the grown tolerance
        let start_gap = curve_start
            .distance(vertex::point(b, start_vertex)?)
            .max(farthest_end_gap(k, b, start_vertex)?);
        let end_gap = curve_end
            .distance(vertex::point(b, end_vertex)?)
            .max(farthest_end_gap(k, b, end_vertex)?);
        vertex::set_tolerance(b, start_vertex, 2.0 * start_gap, true, true)?;
        vertex::set_tolerance(b, end_vertex, 2.0 * end_gap, true, true)?;
    }
    // These skeleton caches are derived from the authoritative use lists.
    if face_synced_before {
        match cache_delta {
            FaceCacheDelta::SplitFace {
                new_face,
                swapped,
                start_loop,
                new_loop,
                moved_loops,
            } => {
                if swapped || !moved_loops.is_empty() {
                    sync_face_loops_only(b, face)?;
                }
                sync_face_loops_only(b, new_face)?;
                if swapped {
                    sync_loop_cache(b, new_face, start_loop)?;
                    sync_loop_cache(b, face, new_loop)?;
                } else {
                    sync_loop_cache(b, face, start_loop)?;
                    sync_loop_cache(b, new_face, new_loop)?;
                }
                for moved in moved_loops {
                    b.loop_mut(moved)?.face = new_face;
                }
            }
            FaceCacheDelta::SameFaceNewLoop {
                start_loop,
                new_loop,
            } => {
                sync_face_loops_only(b, face)?;
                sync_loop_cache(b, face, start_loop)?;
                sync_loop_cache(b, face, new_loop)?;
            }
            FaceCacheDelta::MergedLoops {
                keep,
                delete_removed_from_face,
            } => {
                if !delete_removed_from_face {
                    sync_face_loops_only(b, face)?;
                }
                sync_loop_cache(b, face, keep)?;
            }
        }
    } else {
        sync_face_cache(b, face)?;
        if let Some(new_face) = output.face {
            sync_face_cache(b, new_face)?;
        }
    }
    sync_edge_cache(b, edge_id)?;
    b.mark_faces_cache_synced(face, output.face);
    Ok(output)
}

/// The farthest any edge's curve end at `v` lies from `v`'s point (0 with none): per
/// edge at `v`, its curve at its interval's start when `v` is its start vertex and at its
/// interval's end when `v` is its end vertex (both for a closed edge). An edge without a
/// curve or without a resolvable start and end vertex has no end to measure.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling `v`; those of evaluating a curve. An edge at
/// `v` whose start and end vertices cannot be resolved is skipped, not an error.
pub fn farthest_end_gap(k: &Kernel, b: &Brep, v: VertexId) -> Result<f64> {
    let p = vertex::point(b, v)?;
    let mut worst: f64 = 0.0;
    for e in vertex::edges(b, v, None)? {
        let Ok((start, end)) = edge::start_end_vertices(b, e) else {
            continue;
        };
        let record = b.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            continue;
        };
        // A tangent field evaluates to a direction, not a position on the edge.
        if matches!(
            curve.kind(),
            crate::curve::curve::CurveKind::TangentField(_)
        ) {
            continue;
        }
        let interval = edge::interval(b, e)?;
        for (at_v, t) in [(start, interval.min()), (end, interval.max())] {
            if at_v == Some(v) {
                let gap = curve.evaluate_point(k, t)?.distance(p);
                if gap > worst {
                    worst = gap;
                }
            }
        }
    }
    Ok(worst)
}

/// How far from `v`'s stored point `b`'s boundary may run there: the zone `v`'s own tolerance
/// covers, or [`farthest_end_gap`] with `zone` on top, whichever is more. In an imported body the
/// point can lie off the curves of its edges, and the ends of those are known only to the body's
/// `zone` (#42103). A gap past the skin of `v`'s own tolerance is a defect, not a tolerance, and
/// adds nothing.
///
/// # Errors
///
/// Those of [`farthest_end_gap`].
pub fn boundary_reach_of_vertex(k: &Kernel, b: &Brep, v: VertexId, zone: f64) -> Result<f64> {
    let tolerance = b.vertex(v)?.tolerance;
    let own = if tolerance.is_finite() && tolerance > 0.0 {
        crate::geom::tol::zone_tol3d(k, tolerance)
    } else {
        zone
    };
    let gap = farthest_end_gap(k, b, v)?;
    let reach = if gap > 0.0 && gap <= crate::geom::tol::skin_reach_3d(own) {
        gap + zone
    } else {
        0.0
    };
    Ok(own.max(zone).max(reach))
}

#[derive(Clone, Copy)]
struct VertexSectorInput<'a> {
    face: FaceId,
    vertex: VertexId,
    curve: &'a Curve,
    uv_trim: Option<&'a Curve>,
    parameter: f64,
    other_parameter: f64,
    orientation: OrientType,
    tolerance: f64,
    validate_sector: bool,
}

/// `pFace->FindVertexSector(pVertex, *pCurve, pUVTrim, dT, dTOther, eOrient, tol,
/// bValidateSector, rpVU, ..)` (unit `topology.face_p4`; `bUVSpaceOkay` at its default
/// `TRUE`; the possible-problem outputs are unused): the vertex use of the sector.
fn find_vertex_sector(
    k: &Kernel,
    b: &mut Brep,
    input: VertexSectorInput<'_>,
) -> Result<Option<VertexuseId>> {
    let VertexSectorInput {
        face,
        vertex,
        curve,
        uv_trim,
        parameter,
        other_parameter,
        orientation,
        tolerance,
        validate_sector,
    } = input;
    let sector = crate::topology::face::p4::find_vertex_sector(
        k,
        b,
        face,
        crate::topology::face::p4::FindVertexSectorArgs {
            vertex,
            curve,
            uv_curve: uv_trim,
            param_at_vertex: parameter,
            param_ivl_end: other_parameter,
            orientation,
            zone_tol_3d: tolerance,
            validate_sector,
            uv_space_okay: true,
        },
    )?;
    Ok(sector.vertexuse)
}

fn remove_old_loop_vertices(b: &mut Brep, vu: VertexuseId) -> Result<()> {
    crate::topology::brep::p1::rm_and_del_old_loop_vertices(b, vu)
}

/// Not upstream (WR-450, #18923): drops the UV trim of every edge use of `face`'s loops
/// whose certified box over its edge's interval ([`crate::curve::curve::Curve::certified_bounding_box`],
/// which holds every point of the trim there) leaves `domain`, the natural domain of the surface
/// `face`'s surface was copied from as an analytic of another kind. The copy keeps that
/// surface's parameterisation on `domain` only (the copy check's grid); outside it the
/// two differ (a cone clamps where a B-spline extrapolates), so such a trim is no longer
/// on its edge. A dropped trim is the lazy cache of the edge's curve on the face, made
/// again when next asked for; a trim with no certified box is dropped as well.
///
/// # Errors
///
/// Those of the topology walk and of dropping a trim.
fn drop_trims_off_domain(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<()> {
    let Some(fu) = crate::topology::face::p2::upward_faceuse(b, face)? else {
        return Ok(());
    };
    let mate = b.faceuse(fu)?.mate;
    for fu in std::iter::once(fu).chain(mate) {
        for eu in crate::topology::edgeuse::p1::faceuse_edgeuses(b, fu, false, None)? {
            let record = b.edgeuse(eu)?;
            let (Some(trim), Some(edge)) = (record.uv_trim_curve.as_ref(), record.edge) else {
                continue;
            };
            let interval = b.edge(edge)?.interval;
            let inside = crate::error::ignored(trim.certified_bounding_box(k, &interval))?
                .flatten()
                .is_some_and(|uv| {
                    uv.is_defined()
                        && uv.min_at(0) >= domain.min().x
                        && uv.max_at(0) <= domain.max().x
                        && uv.min_at(1) >= domain.min().y
                        && uv.max_at(1) <= domain.max().y
                });
            if !inside {
                crate::topology::edgeuse::p1::set_uv_trim_curve(
                    b,
                    eu,
                    crate::topology::edgeuse::p1::UvTrimCurveArg::Null,
                    0.0,
                    true,
                    None,
                )?;
            }
        }
    }
    Ok(())
}

/// `seam` (from `IsDomainBoundary` on `domain`, the face surface's natural domain) where
/// the face's surface is closed across that boundary (`IsClosed` in its direction), else
/// [`SurfParamType::Neither`]: only a closed direction has another side to carry the
/// second edge use's trim to (WR-361; upstream takes any boundary for a seam).
fn seam_if_closed(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    domain: &crate::geom::extent2d::Extent2d,
    seam: SurfParamType,
) -> Result<SurfParamType> {
    let direction = match seam {
        SurfParamType::UMin | SurfParamType::UMax => SurfParamType::U,
        SurfParamType::VMin | SurfParamType::VMax => SurfParamType::V,
        _ => return Ok(seam),
    };
    let surface = required(b.face(face)?.surface.as_ref(), "face without surface")?;
    let (closed, _) = surface.is_closed(k, domain, direction, None, false)?;
    Ok(if closed { seam } else { SurfParamType::Neither })
}

/// `sm_RedistributeSeamUVTrimCurves(pNewE, pUVTrimCurve, ..)`: the supplied trim
/// curve is now owned by `original_trim_owner`; the callee only tests it for null.
/// Its swapped/unswapped result is unused upstream.
fn redistribute_seam_trims(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    original_trim_owner: Option<crate::topology::EdgeuseId>,
    seam: SurfParamType,
    domain: &crate::geom::extent2d::Extent2d,
) -> Result<()> {
    let trim = match original_trim_owner {
        Some(owner) => Some(required(
            b.edgeuse(owner)?.uv_trim_curve.clone(),
            "supplied UV trim curve without owner",
        )?),
        None => None,
    };
    crate::topology::brep::p1::redistribute_seam_uv_trim_curves(
        k,
        b,
        edge,
        trim.as_ref(),
        seam,
        domain,
    )
    .map(|_| ())
}

fn set_face_tolerance(
    b: &mut Brep,
    face: FaceId,
    tolerance: f64,
    update_only_if_larger: bool,
    cascade_to_boundaries: bool,
) -> Result<()> {
    crate::topology::face::p3::set_tolerance(
        b,
        face,
        tolerance,
        update_only_if_larger,
        cascade_to_boundaries,
    )
}

fn compute_loop_orientation(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    loop_: LoopId,
    uv_bounds: Option<&mut crate::geom::extent2d::Extent2d>,
    do_3d_loop_computation: bool,
) -> Result<OrientType> {
    crate::topology::face::p3::compute_loop_orientation(
        k,
        b,
        face,
        loop_,
        uv_bounds,
        do_3d_loop_computation,
    )
}

/// `pFU->Remove(pLU)`: takes the loop use off the face use's list (`SM_ERR` when it is
/// not there).
fn faceuse_remove_loopuse(
    b: &mut Brep,
    fu: crate::topology::FaceuseId,
    lu: crate::topology::LoopuseId,
) -> Result<()> {
    if b.loopuse(lu)?.faceuse != Some(fu) {
        return Err(defect(
            "the loop use to take off is not on the face use, though the split reads each from \
             the face use it splits",
            SM_ERR,
        ));
    }
    let list = &mut b.faceuse_mut(fu)?.loopuses;
    let Some(at) = list.iter().position(|&x| x == lu) else {
        return Err(defect(
            "the loop use is not in its face use's list, though it names that face use",
            SM_ERR,
        ));
    };
    list.remove(at);
    b.loopuse_mut(lu)?.faceuse = None;
    Ok(())
}

/// `pFU->PreInsert(pLU)`: puts the loop use first on the face use's list.
fn faceuse_pre_insert_loopuse(
    b: &mut Brep,
    fu: crate::topology::FaceuseId,
    lu: crate::topology::LoopuseId,
) -> Result<()> {
    b.faceuse_mut(fu)?.loopuses.insert(0, lu);
    b.loopuse_mut(lu)?.faceuse = Some(fu);
    Ok(())
}

fn shell_post_insert(
    b: &mut Brep,
    shell: ShellId,
    faceuse: crate::topology::FaceuseId,
) -> Result<()> {
    use crate::topology::shell::ShellMembers;
    let (len, first, prev) = {
        let members = &mut b.shell_mut(shell)?.members;
        match members {
            ShellMembers::Empty => {
                *members = ShellMembers::Faceuses(vec![faceuse]);
                (1, faceuse, faceuse)
            }
            ShellMembers::Faceuses(list) => {
                let first = list.first().copied().unwrap_or(faceuse);
                let prev = list.last().copied().unwrap_or(faceuse);
                list.push(faceuse);
                (list.len(), first, prev)
            }
            _ => {
                return Err(SolidError::invalid_input(
                    OP,
                    "faceuse insertion into a non-faceuse shell",
                ))
            }
        }
    };
    b.faceuse_mut(faceuse)?.shell = Some(shell);
    if len == 1 {
        b.faceuse_mut(faceuse)?.sibling_links = Some((Some(faceuse), Some(faceuse)));
        return Ok(());
    }
    if let (Some((_, prev_back)), Some((first_next, _))) = (
        b.faceuse(prev)?.sibling_links,
        b.faceuse(first)?.sibling_links,
    ) {
        if prev == first {
            b.faceuse_mut(first)?.sibling_links = Some((Some(faceuse), Some(faceuse)));
            b.faceuse_mut(faceuse)?.sibling_links = Some((Some(first), Some(first)));
        } else {
            b.faceuse_mut(prev)?.sibling_links = Some((Some(faceuse), prev_back));
            b.faceuse_mut(faceuse)?.sibling_links = Some((Some(first), Some(prev)));
            b.faceuse_mut(first)?.sibling_links = Some((first_next, Some(faceuse)));
        }
        return Ok(());
    }
    let members = match &b.shell(shell)?.members {
        ShellMembers::Faceuses(members) => members.clone(),
        _ => {
            return Err(SolidError::invalid_input(
                OP,
                "new faceuse missing from shell list",
            ))
        }
    };
    for (i, &fu) in members.iter().enumerate() {
        let next = members.get((i + 1) % members.len()).copied();
        let previous = members
            .get(if i == 0 { members.len() - 1 } else { i - 1 })
            .copied();
        b.faceuse_mut(fu)?.sibling_links = Some((next, previous));
    }
    Ok(())
}

fn delete_loop_records(b: &mut Brep, loop_: LoopId, env: &mut edge::NotifyEnv<'_>) -> Result<()> {
    let (a, z) = crate::topology::loopuse::loop_loopuses(b, loop_)?;
    let z = required(z, "deleted loopuse without mate")?;
    for entity in [
        EntityRef::Loop(loop_),
        EntityRef::Loopuse(a),
        EntityRef::Loopuse(z),
    ] {
        let object = (env.key_of)(entity);
        ignore_status(crate::topology::topology::notify(
            env.records,
            env.attributes,
            env.context.as_deref_mut(),
            NotifyOperation::Destruction,
            object,
            Some(object),
            None,
            None,
        ))?;
    }
    // `delete` of the loop and both loop uses (RemoveLoop already unlinked both loop
    // uses from their face uses): their records leave the arenas, and the loop leaves
    // its face's cached loop list (`Face::loops`), so no later read of that cache
    // reaches the removed record.
    let face = b.loop_(loop_)?.face;
    b.remove_loopuse_record(a)?;
    b.remove_loopuse_record(z)?;
    b.remove_loop_record(loop_)?;
    if let Ok(record) = b.face_mut(face) {
        record.loops.retain(|&x| x != loop_);
    }
    Ok(())
}

fn sync_edge_cache(b: &mut Brep, edge_id: EdgeId) -> Result<()> {
    // The shared native-graph importer stores primary/mate VU order here,
    // independently of their orientation relative to the 3D curve.
    let primary_vertex = required(
        edge::vertex(b, edge_id)?,
        "edge cache without primary vertex",
    )?;
    let mate_vertex = required(
        edge::other_vertex(b, edge_id, Some(primary_vertex))?,
        "edge cache without mate vertex",
    )?;
    b.edge_mut(edge_id)?.vertices = [primary_vertex, mate_vertex];
    Ok(())
}

enum FaceCacheDelta {
    SplitFace {
        new_face: FaceId,
        swapped: bool,
        start_loop: LoopId,
        new_loop: LoopId,
        moved_loops: Vec<LoopId>,
    },
    SameFaceNewLoop {
        start_loop: LoopId,
        new_loop: LoopId,
    },
    MergedLoops {
        keep: LoopId,
        delete_removed_from_face: bool,
    },
}

fn sync_face_loops_only(b: &mut Brep, face: FaceId) -> Result<()> {
    let loops = crate::topology::face::p2::loops(b, face, false, None)?;
    b.face_mut(face)?.loops = loops;
    Ok(())
}

fn sync_loop_cache(b: &mut Brep, face: FaceId, loop_: LoopId) -> Result<()> {
    sync_loop_cache_with(b, face, loop_, &mut Vec::new())
}

/// [`sync_loop_cache`], with `edges` as the list to collect the loop's edges in.
fn sync_loop_cache_with(
    b: &mut Brep,
    face: FaceId,
    loop_: LoopId,
    edges: &mut Vec<crate::topology::LoopEdge>,
) -> Result<()> {
    use crate::topology::loopuse as lu;
    let (primary, _) = lu::loop_loopuses(b, loop_)?;
    // (not upstream, #35333: a loop whose record is right already is not written, so what is
    // kept for it stays known)
    if b.loop_(loop_)?.face != face {
        b.loop_mut(loop_)?.face = face;
    }
    edges.clear();
    if let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(primary)?.start {
        let limit = b.edgeuses().len();
        let mut eu = Some(start);
        while let Some(cur) = eu {
            if edges.len() > limit {
                return Err(SolidError::invalid_input(
                    "topology::loopuse",
                    "loop use CCW chain does not close",
                ));
            }
            let record = b.edgeuse(cur)?;
            edges.push(crate::topology::LoopEdge {
                edge: required(record.edge, "loop edgeuse without edge")?,
                forward: record.orientation == OrientType::Same,
            });
            eu = record.ccw;
            if eu == Some(start) {
                break;
            }
        }
    }
    if b.loop_(loop_)?.edges != *edges {
        b.loop_mut(loop_)?.edges.clone_from(edges);
    }
    Ok(())
}

fn sync_face_cache(b: &mut Brep, face: FaceId) -> Result<()> {
    let loops = crate::topology::face::p2::loops(b, face, false, None)?;
    if b.face(face)?.loops != loops {
        b.face_mut(face)?.loops.clone_from(&loops);
    }
    let mut edges = Vec::new();
    for loop_ in loops {
        sync_loop_cache_with(b, face, loop_, &mut edges)?;
    }
    Ok(())
}

/// Samples the first edge (or lone vertex) of `loop_` without allocating an edge list. The
/// point of an edge is taken from `samples` where it is known.
fn inner_loop_first_sample(
    k: &Kernel,
    b: &Brep,
    loop_: LoopId,
    samples: &mut LoopSamples,
) -> Result<(Point3, f64)> {
    let primary = required(
        crate::topology::loopuse::loop_loopuse(b, loop_)?,
        "inner loop without loopuse",
    )?;
    match b.loopuse(primary)?.start {
        LoopuseStart::Edgeuse(Some(eu)) => {
            if let Some(sample) = samples.get(b, loop_, eu) {
                return Ok(sample);
            }
            let edge = required(b.edgeuse(eu)?.edge, "inner loop has null edge")?;
            k.work_counters.add_loop_sample();
            let sample = edge_sample(k, b, edge)?;
            samples.keep(b, loop_, (eu, edge), sample);
            Ok(sample)
        }
        LoopuseStart::Vertexuse(Some(vu)) => {
            let v = required(b.vertexuse(vu)?.vertex, "inner loop has null vertex")?;
            Ok((b.vertex(v)?.point, b.vertex(v)?.tolerance))
        }
        LoopuseStart::Edgeuse(None) | LoopuseStart::Vertexuse(None) | LoopuseStart::Unknown => {
            Err(SolidError::invalid_input(OP, "empty inner vertex loop"))
        }
    }
}

fn redistribute_inner_loops(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    new_face: FaceId,
    start_loop: LoopId,
    new_loop: LoopId,
    env: &mut edge::NotifyEnv<'_>,
) -> Result<Vec<LoopId>> {
    use crate::intersect::point_class::{PointClassType, PointClassification};
    use crate::topology::{
        face::{p1 as fp1, p2 as fp2},
        loopuse as lu,
    };
    let outer = |b: &Brep, face| -> Result<crate::topology::LoopuseId> {
        let fu = required(
            fp2::upward_faceuse(b, face)?,
            "split face without upward use",
        )?;
        b.faceuse(fu)?
            .loopuses
            .first()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "split face without outer loopuse"))
    };
    let original_outer = outer(b, face)?;
    let new_outer = outer(b, new_face)?;
    let missing_original = lu::is_missing_seam_at_vertices(k, b, original_outer)?;
    let missing_new = lu::is_missing_seam_at_vertices(k, b, new_outer)?;
    let classify_to_original = !missing_original;
    let loops = fp2::loops(b, face, false, None)?;

    // Not upstream (WR-527, #1526/#1527): on a plane, or on a cone or cylinder whose outer
    // loop lifts to a disk ([`new_face_outer_box`]), the region a loop bounds lies within the
    // loop's box, so an inner loop sampled outside the box of the new face's outer loop
    // is not in the new face and stays: only when every edge has a box. On any other surface
    // the box is that of the surface's patch inside the loop ([`face_patch_box`], #36481).
    // Not upstream (#12063): the same holds for the face that keeps the original record.
    // Each inner loop lies in one of the two faces (the cut runs between the loops, not
    // through them), so a loop sampled outside the box of this face's outer loop is in
    // the new face and moves without being classified. Where the cut takes a small piece
    // off a face holding many loops, the new face is often the large rest: its box holds
    // every loop, and every loop moves, each classified, at every cut.
    // Both boxes are taken at the first inner loop to place: a cut that leaves the face no
    // other loop (each piece a face is built of, its loop closing on the face's natural
    // domain) reads neither. They only read the B-rep, and nothing before the first loop
    // writes it, so they are the boxes the face had here.
    let mut boxes = None;

    // Not upstream: the classifications below are by the two faces' outer loops, which stay
    // as they are while inner loops move, so past the first one each face's outer loop is
    // indexed ([`OuterLoops`]).
    let mut outer_loops = OuterLoops::default();
    // whether the two outer loops share an edge or one has none, and an edge of the other
    // face's: taken once too, for the same reason
    let mut nesting = None;

    // Not upstream (#12063): the C++ starts the scan over after each move. Whether a loop
    // moves is decided from its own sample point against the two faces' outer loops (both
    // classifications are `outer_only`, the boxes are those of the outer loops), which a
    // move of an inner loop does not change: one pass over the loops the face had makes
    // the same moves in the same order, without classifying the loops that stay again.
    let mut moved_loops = Vec::new();
    let mut samples = LoopSamples::take(k, b, loops.len());
    for &loop_ in loops.iter().skip(1) {
        if loop_ == new_loop || loop_ == start_loop {
            continue;
        }
        let (mut point, mut tolerance) = inner_loop_first_sample(k, b, loop_, &mut samples)?;
        let (new_outer_box, kept_outer_box) = if let Some(both) = boxes {
            both
        } else {
            let both = (
                new_face_outer_box(k, b, face, new_face, missing_new)?,
                new_face_outer_box(k, b, new_face, face, missing_original)?,
            );
            boxes = Some(both);
            both
        };
        // (WR-527) no move - the test point is outside the new face's outer loop
        // box, even at the retry tolerance below
        if new_outer_box.is_some_and(|bbox| !bbox.contains_point(point, tolerance * 100.0)) {
            continue;
        }
        // (#12063) a move - the test point is outside the kept face's outer loop box, even
        // at the retry tolerance below
        let need_move =
            if kept_outer_box.is_some_and(|bbox| !bbox.contains_point(point, tolerance * 100.0)) {
                true
            } else {
                // (the SolidCraft fork's work count)
                k.work_counters.add_loop_classified();
                let target = if classify_to_original { face } else { new_face };
                let other = if classify_to_original { new_face } else { face };
                let mut pc = PointClassification::<EntityRef>::new(tolerance);
                if missing_new && missing_original {
                    // Both statuses and the drop's success flag are ignored natively; the
                    // statuses are passed on here (WR-658).
                    computed_uv_domain(k, b, face)?;
                    let new_domain = computed_uv_domain(k, b, new_face)?;
                    let surface =
                        required(b.face(face)?.surface.as_ref(), "split face without surface")?;
                    let uv = surface
                        .drop_point::<crate::topology::ObjectHandle>(
                            k,
                            point,
                            &surface.natural_uv_domain_with_nurb(k)?,
                            &crate::surface::surface::p5::DropPointOptions::default(),
                        )?
                        .result_uv;
                    new_domain.contains_point(uv, 0.0)
                } else {
                    outer_loops.classify_with_retries(
                        k,
                        b,
                        [face, new_face],
                        FacePointInput {
                            face: target,
                            point,
                            tolerance,
                            intersect_boundaries: false,
                            guess: None,
                            outer_only: true,
                        },
                        classify_to_original,
                        &mut pc,
                    )?;
                    if classify_to_original && pc.point_class() == PointClassType::Unknown {
                        true
                    } else if classify_to_original && pc.point_class() != PointClassType::Unknown {
                        let (no_nesting, other_edge) = if let Some(known) = nesting {
                            known
                        } else {
                            let target_edges = face_outer_edges(b, target)?;
                            let other_edges = face_outer_edges(b, other)?;
                            let other: std::collections::BTreeSet<EdgeId> =
                                other_edges.iter().copied().collect();
                            let no_nesting = target_edges.is_empty()
                                || other_edges.is_empty()
                                || target_edges.iter().any(|e| other.contains(e));
                            *nesting.insert((no_nesting, other_edges.first().copied()))
                        };
                        if no_nesting {
                            false
                        } else {
                            outer_loops.classify_with_retries(
                                k,
                                b,
                                [face, new_face],
                                FacePointInput {
                                    face: other,
                                    point,
                                    tolerance,
                                    intersect_boundaries: false,
                                    guess: None,
                                    outer_only: true,
                                },
                                classify_to_original,
                                &mut pc,
                            )?;
                            if pc.point_class() == PointClassType::Unknown {
                                false
                            } else {
                                let edge = required(other_edge, "nested other face without edge")?;
                                (point, tolerance) = edge_sample(k, b, edge)?;
                                outer_loops.classify_with_retries(
                                    k,
                                    b,
                                    [face, new_face],
                                    FacePointInput {
                                        face: target,
                                        point,
                                        tolerance,
                                        intersect_boundaries: false,
                                        guess: None,
                                        outer_only: true,
                                    },
                                    classify_to_original,
                                    &mut pc,
                                )?;
                                pc.point_class() != PointClassType::Unknown
                            }
                        }
                    } else {
                        // With a missing seam, an inside-new-face classification moves
                        // the loop; UNKNOWN keeps it (the rest of that branch is debug).
                        pc.point_class() != PointClassType::Unknown
                    }
                }
            };
        if need_move {
            face_notify(b, face, env, NotifyOperation::PreEdit)?;
            face_notify(b, new_face, env, NotifyOperation::PreEdit)?;
            fp1::remove_loop(b, face, loop_)?;
            fp1::insert_loop(b, new_face, loop_)?;
            moved_loops.push(loop_);
        }
    }
    samples.put_back(k);
    Ok(moved_loops)
}

/// Not upstream (#36481): the box of the patch of `face`'s surface over the UV hull
/// ([`WindingHull`]) of its outer loop, which holds the whole face; `None` where that is not
/// shown.
///
/// A face on a curved surface may bulge out of the box of its edges, so the box is the
/// surface's ([`Surface::certified_bounding_box`]: the control points of the patch alone). The
/// face lies over the hull where the outer loop's trims all lie inside the surface's natural
/// domain, close up in both parameters without a step across a seam, and run with the face on
/// their left ([`cone_outer_loop_lifts_to_disk`] with no period, along each parameter): the
/// loop then bounds a disk of the domain, and a disk lies in the convex hull of its boundary.
///
/// A coil's walls take several hundred holes where its turns touch another body, and each cut
/// classified every hole made before it.
///
/// # Errors
///
/// A cancellation, or an unported call.
///
/// [`WindingHull`]: crate::query::loop::WindingHull
fn face_patch_box(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
) -> Result<Option<crate::geom::extent3d::Extent3d>> {
    let outer = crate::topology::face::p2::outer_loops(b, face)?;
    let (Some(surface), [l]) = (b.face(face)?.surface.as_ref(), outer.as_slice()) else {
        return Ok(None);
    };
    let domain = match surface.natural_uv_domain_with_nurb(k) {
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
        Ok(domain) => domain,
    };
    let Some(patch) =
        crate::query::r#loop::WindingHull::of(k, b, *l).and_then(|hull| hull.within(&domain))
    else {
        return Ok(None);
    };
    for swap_uv in [false, true] {
        if !cone_outer_loop_lifts_to_disk(k, b, face, swap_uv, false)? {
            return Ok(None);
        }
    }
    match surface.certified_bounding_box(k, &patch) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        Ok(patch_box) => Ok(patch_box),
    }
}

/// The box of `new_face`'s outer loop edges, each grown by its tolerance, that holds the
/// whole face (the fork's `sNewFOuterBox`, WR-527), or `None` where that is not shown: an
/// edge without a curve or a box. On a surface of another kind than the two below, the box of
/// the surface's patch over the loop ([`face_patch_box`]).
///
/// - **Planes.** A plane region lies within the convex hull of the loop that bounds it.
/// - **Cones and cylinders** (#14453), when [`cone_outer_loop_lifts_to_disk`] holds and the
///   new face's outer loop is not missing a seam (`missing_new`). The surface's linear
///   parameter is affine in the NURB one (`cone_convert_uv_from_nurbs_to_step`), and the
///   point is affine in the height, so a line of constant sweep parameter is a straight
///   generator segment. Lift the loop to the strip (the sweep parameter unwrapped): it is a
///   closed curve `L` bounding a disk `D`, the face's region, on its left. For any point
///   of the face, the generator line through its lift leaves the bounded `D` through `L` on
///   both sides, at two points of the loop; the face point lies on the straight segment
///   between their images, so in the convex hull of the loop. Each loop point is a trim
///   point, within its edge's tolerance of the edge curve and so in that edge's grown box,
///   or on the straight joint `loop_area_sign` closes between two trims at a vertex, which
///   the vertex's point grown by its tolerance covers to first order in the joint's length
///   (inferred; the caller's test is at 100 times the tolerance). A full turn of the sweep
///   parameter is no obstacle: a one-turn helical strip lifts to a disk. A loop winding
///   round the axis does not, and gets no box.
fn new_face_outer_box(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    new_face: FaceId,
    missing_new: bool,
) -> Result<Option<crate::geom::extent3d::Extent3d>> {
    use crate::nurbs::b_spline_curve::BoundingBoxRequest;
    use crate::surface::surface::SurfaceKind;
    // `Some(None)` on a plane; on a cone or cylinder `Some(Some((swap_uv, full_turn)))`,
    // `full_turn` where its own (STEP) sweep is 360 degrees, the surface's period
    let ruled = |f: FaceId| -> Result<Option<Option<(bool, bool)>>> {
        Ok(match b.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(_)) => Some(None),
            Some(SurfaceKind::Cone(c)) => Some(Some((
                c.canonical().swap_uv,
                c.rev.anal_uv_domain.u_interval().length() == 360.0,
            ))),
            _ => None,
        })
    };
    let kind = ruled(new_face)?;
    let Some(kind) = kind else {
        return if missing_new {
            Ok(None)
        } else {
            face_patch_box(k, b, new_face)
        };
    };
    if ruled(face)? != Some(kind) {
        return Ok(None);
    }
    if let Some((swap_uv, full_turn)) = kind {
        if missing_new || !cone_outer_loop_lifts_to_disk(k, b, new_face, swap_uv, full_turn)? {
            return Ok(None);
        }
    }
    let edges = face_outer_edges(b, new_face)?;
    if edges.is_empty() {
        return Ok(None);
    }
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut outer_box = crate::geom::extent3d::Extent3d::new();
    for edge in edges {
        let record = b.edge(edge)?;
        let Some(curve) = record.curve.as_ref() else {
            return Ok(None);
        };
        let Some(mut edge_box) = curve
            .calculate_bounding_box(k, &record.interval, req, true)
            .ok()
            .and_then(|boxes| boxes.normal)
        else {
            return Ok(None);
        };
        edge_box.expand_absolute(record.tolerance);
        outer_box = outer_box.union(&edge_box);
    }
    if kind.is_some() {
        // the joints between trims, at the loop's vertices
        for l in crate::topology::face::p2::outer_loops(b, new_face)? {
            for v in crate::topology::loopuse::loop_vertices(b, l)? {
                let vertex = b.vertex(required(v, "outer loop has null vertex")?)?;
                let mut vertex_box =
                    crate::geom::extent3d::Extent3d::from_points(vertex.point, vertex.point);
                vertex_box.expand_absolute(vertex.tolerance);
                outer_box = outer_box.union(&vertex_box);
            }
        }
    }
    Ok(Some(outer_box))
}

/// Whether the outer loop of `new_face`, on a cone or cylinder whose NURB sweep (angular)
/// parameter is u (v with `swap_uv`), lifts to a closed curve bounding the face on its
/// left (#14453; the cover argument is at [`new_face_outer_box`]). The loop is its loop
/// use's edge uses in turn, each UV trim (its own or its mate's) taken along the edge use's
/// orientation, as [`crate::topology::face::p3::compute_loop_orientation`] reads them.
///
/// - **Period.** The surface's own: where the cone's STEP sweep is a full turn
///   (`full_turn`, 360 degrees) and the NURB sweep interval's ends convert to the turn's
///   ends exactly, that interval's length is the period; a full turn whose NURB interval
///   does not convert so gets no box. A partial sweep is not periodic, and its trims are
///   not shifted.
/// - **Winding.** Each trim is shifted by a whole number of periods (on a full turn) so it
///   starts nearest the previous one's end; the
///   joints left, the last back to the first included, are the gaps. The loop winds `n`
///   times where the last joint needs `n` periods. Every gap is a vertex's, far below
///   half a period; with their sum below half a period, rounding the closing jump to a
///   whole number of periods is exact (each period counted is one the loop turns). Only
///   `n = 0` passes.
/// - **Side.** The signed area of the lifted loop is positive: counter-clockwise, the face
///   on its left, as `ComputeLoopOrientation` decides an outer loop. The area is an interval
///   enclosure ([`crate::mass::loop_area::lifted_loop_area_sign`]) of the trims translated
///   by their shifts exactly (the shift enclosed, the curves not rewritten), and only its
///   lower bound above 0 passes.
///
/// `false` (no box) for anything else: not one outer loop, a missing trim, a trim with a
/// recorded drop failure, no NURBS form or a parameter range other than its edge's (but for
/// rounding), a
/// period that is not finite and positive, gaps of half a period or more, an undecided
/// area, or any error but a cancellation or an unported call (which are returned).
fn cone_outer_loop_lifts_to_disk(
    k: &Kernel,
    b: &Brep,
    new_face: FaceId,
    swap_uv: bool,
    full_turn: bool,
) -> Result<bool> {
    match cone_outer_loop_lifts_to_disk_or_err(k, b, new_face, swap_uv, full_turn) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        // a failed evaluation, closure test or area shows nothing: no box
        Err(_) => Ok(false),
        Ok(disk) => Ok(disk),
    }
}

/// [`cone_outer_loop_lifts_to_disk`] with every error returned.
fn cone_outer_loop_lifts_to_disk_or_err(
    k: &Kernel,
    b: &Brep,
    new_face: FaceId,
    swap_uv: bool,
    full_turn: bool,
) -> Result<bool> {
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::topology::{edgeuse::p1 as eu1, loopuse as lu};
    let outer = crate::topology::face::p2::outer_loops(b, new_face)?;
    let [l] = outer.as_slice() else {
        return Ok(false);
    };
    let Some(surface) = b.face(new_face)?.surface.as_ref() else {
        return Ok(false);
    };
    let dom = surface.natural_uv_domain_with_nurb(k)?;
    // the sweep's NURB interval: one period where the sweep is a full turn
    let sweep = if swap_uv {
        dom.v_interval()
    } else {
        dom.u_interval()
    };
    let sweep = (sweep.min(), sweep.max());
    // a full turn is periodic over this NURB interval only where its ends map onto the
    // turn's ends (a domain trimmed inside the turn is not one period): else no box
    if full_turn {
        let crate::surface::surface::SurfaceKind::Cone(cone) = surface.kind() else {
            return Ok(false);
        };
        if !nurb_sweep_is_the_turn(k, cone, &dom)? {
            return Ok(false);
        }
    }

    let (primary, _) = lu::loop_loopuses(b, *l)?;
    let mut trims: Vec<LoopTrim> = Vec::new();
    for eu in lu::edgeuses(b, primary, None, None)? {
        let failed = b
            .edgeuse(eu)?
            .drop_curve_fail
            .as_deref()
            .is_some_and(|f| f.outcome != crate::surface::surface::p2::DropOutcome::Dropped);
        let Some(edge) = eu1::edge(b, eu)? else {
            return Ok(false);
        };
        let interval = b.edge(edge)?.interval;
        let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
            return Ok(false);
        };
        let range = trim.natural_interval();
        let Some(bs) = trim.b_spline_base() else {
            return Ok(false);
        };
        // (a split edge's interval may differ from its trim's by rounding, 2e-12 on a coil's
        // walls, #36481; what the trim misses at an end is in the gaps below)
        let rounding = 1e-9 * interval.length();
        let covers = (range.min() - interval.min()).abs() <= rounding
            && (range.max() - interval.max()).abs() <= rounding;
        if failed || !covers {
            return Ok(false);
        }
        let Ok(curve) = NurbsCurve::of(bs) else {
            return Ok(false);
        };
        let forwards = eu1::orientation(b, eu)? == OrientType::Same;
        let (a, z) = (
            trim.evaluate_point(k, range.min())?,
            trim.evaluate_point(k, range.max())?,
        );
        let (start, end) = if forwards { (a, z) } else { (z, a) };
        trims.push(LoopTrim {
            curve,
            forwards,
            start: if swap_uv { start.y } else { start.x },
            end: if swap_uv { end.y } else { end.x },
        });
    }
    lifted_loop_bounds_disk_on_left(k, &trims, usize::from(swap_uv), sweep, full_turn)
}

/// Whether the NURB domain `dom`'s sweep ends convert exactly to the ends of `cone`'s
/// STEP sweep (its turn): then the NURB sweep interval is one period of the surface.
fn nurb_sweep_is_the_turn(
    k: &Kernel,
    cone: &crate::surface::cone::Cone,
    dom: &crate::geom::extent2d::Extent2d,
) -> Result<bool> {
    let turn = cone.rev.anal_uv_domain.u_interval();
    let (lo, hi) = (
        cone.convert_uv_from_nurbs_to_step(k, dom.min())?,
        cone.convert_uv_from_nurbs_to_step(k, dom.max())?,
    );
    Ok(lo.x == turn.min() && hi.x == turn.max())
}

/// One UV trim of a loop: its NURBS form, its sense in the loop, and its start and end in
/// the loop's sense along the sweep coordinate.
struct LoopTrim {
    curve: crate::blend::fillet_section::certificate::NurbsCurve,
    forwards: bool,
    start: f64,
    end: f64,
}

/// Whether the UV loop of `trims` (in turn), each shifted along coordinate `axis` (0 for u,
/// 1 for v) by whole periods of the sweep interval `sweep` (`(min, max)`) where the sweep
/// is a `full_turn` (else not shifted), closes with winding 0 and certified positive
/// signed area: the steps of [`cone_outer_loop_lifts_to_disk`]. Each shift is enclosed as
/// `n (max - min)` in interval arithmetic for the area, so the area holds the exact lift
/// whatever the domain. `false` for no trims, an empty or unbounded sweep, or gaps summing
/// to half a period or more.
fn lifted_loop_bounds_disk_on_left(
    k: &Kernel,
    trims: &[LoopTrim],
    axis: usize,
    sweep: (f64, f64),
    full_turn: bool,
) -> Result<bool> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::mass::loop_area::{lifted_loop_area_sign, LoopAreaSign};
    let period = sweep.1 - sweep.0;
    if !(period.is_finite() && period > 0.0) {
        return Ok(false);
    }
    // the whole periods to add to `gap` to bring it nearest 0
    let periods = |gap: f64| {
        if full_turn {
            -(gap / period).round()
        } else {
            0.0
        }
    };
    // `n` periods, enclosed
    let zero = Ivl::from(0.0);
    let enclosed = |n: f64| {
        if n == 0.0 {
            zero
        } else {
            Ivl::from(n) * (Ivl::from(sweep.1) - Ivl::from(sweep.0))
        }
    };
    let Some(first_start) = trims.first().map(|t| t.start) else {
        return Ok(false);
    };
    let mut gaps = 0.0_f64;
    let mut previous_end: Option<f64> = None;
    let mut shifts: Vec<(Ivl, Ivl)> = Vec::new();
    for trim in trims {
        let n = match previous_end {
            None => 0.0,
            Some(end) => {
                let n = periods(trim.start - end);
                gaps += (trim.start + n * period - end).abs();
                n
            }
        };
        previous_end = Some(trim.end + n * period);
        let shift = enclosed(n);
        shifts.push(if axis == 0 {
            (shift, zero)
        } else {
            (zero, shift)
        });
    }
    let previous_end = previous_end.unwrap_or(first_start);
    // the closing joint: the periods it needs are the loop's winding
    let winding = periods(first_start - previous_end);
    gaps += (first_start + winding * period - previous_end).abs();
    if !(gaps.is_finite() && gaps < 0.5 * period) || winding != 0.0 {
        return Ok(false);
    }
    let pairs: Vec<(&crate::blend::fillet_section::certificate::NurbsCurve, bool)> =
        trims.iter().map(|t| (&t.curve, t.forwards)).collect();
    Ok(matches!(
        lifted_loop_area_sign(k, &pairs, &shifts)?,
        LoopAreaSign::Positive(_)
    ))
}

fn edge_sample(k: &Kernel, b: &Brep, edge: EdgeId) -> Result<(Point3, f64)> {
    let record = b.edge(edge)?;
    let point = required(record.curve.as_ref(), "sample edge without curve")?
        .evaluate_point(k, record.interval.evaluate(0.34567))?;
    Ok((point, record.tolerance))
}

fn face_outer_edges(b: &Brep, face: FaceId) -> Result<Vec<EdgeId>> {
    // SmFace::GetEdges(..., NULL, TRUE): only the upward outer loop, unique edges.
    let mut result = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for loop_ in crate::topology::face::p2::outer_loops(b, face)? {
        for edge in crate::topology::loopuse::loop_edges(b, loop_)? {
            let edge = required(edge, "outer loop without edge")?;
            if seen.insert(edge) {
                result.push(edge);
            }
        }
    }
    Ok(result)
}

fn computed_uv_domain(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
) -> Result<crate::geom::extent2d::Extent2d> {
    Ok(
        crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves(
            k, b, face, true, false, false,
        )?
        .domain,
    )
}

#[derive(Clone, Copy)]
struct FacePointInput {
    face: FaceId,
    point: Point3,
    tolerance: f64,
    intersect_boundaries: bool,
    guess: Option<crate::geom::vector2d::Point2>,
    outer_only: bool,
}

/// Not upstream: the outer loops of the two faces of a split, for the classifications of the
/// inner loops [`redistribute_inner_loops`] places. Each classification checks the
/// coordinates of its whole face and walks the outer loop; a face cut out of a detailed
/// outline holds many inner loops at many splits. Past the first one, the check is made once
/// for both faces (their loops only move from one to the other, so none comes in unchecked)
/// and the outer loop is indexed.
#[derive(Default)]
struct OuterLoops {
    asked: bool,
    /// Whether both faces' coordinates pass the check.
    checked: Option<bool>,
    indices: [Option<(FaceId, Option<FaceClassifyIndex>)>; 2],
}

impl OuterLoops {
    fn classify_with_retries(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: [FaceId; 2],
        mut input: FacePointInput,
        classify_to_original: bool,
        pc: &mut crate::intersect::point_class::PointClassification<EntityRef>,
    ) -> Result<()> {
        if !ray_success(&self.classify_or_foot(k, b, faces, input, pc))? {
            input.tolerance *= 100.0;
            if !ray_success(&self.classify_or_foot(k, b, faces, input, pc))? {
                pc.set_class_object(
                    if classify_to_original {
                        crate::intersect::point_class::PointClassType::Unknown
                    } else {
                        crate::intersect::point_class::PointClassType::Face
                    },
                    None,
                );
            }
        }
        Ok(())
    }

    /// [`Self::classify`], of the point's foot on the surface where the point is farther from the
    /// surface than its tolerance and the operation's readings ask for that
    /// ([`crate::kernel::ContactReadings::points_by_tolerance`], #42578). Such a point is on no
    /// face to the classifier, which answers as for one outside this face, so its loop can
    /// go to the wrong half. A vertex imprinted from another body can stand off the surface
    /// by just its tolerance, or by a rounding more.
    fn classify_or_foot(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: [FaceId; 2],
        mut input: FacePointInput,
        pc: &mut crate::intersect::point_class::PointClassification<EntityRef>,
    ) -> Result<()> {
        if self.classify(k, b, faces, &input, pc)?
            || !k.contact_readings().reads_points_by_tolerance()
        {
            return Ok(());
        }
        let Some(foot) = foot_past_tolerance(k, b, &input)? else {
            return Ok(());
        };
        input.point = foot;
        self.classify(k, b, faces, &input, pc).map(|_| ())
    }

    /// [`point_3d_classify`] of an `outer_only` input on one of `faces`. Whether the point was
    /// found on the face's surface.
    fn classify(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        faces: [FaceId; 2],
        input: &FacePointInput,
        pc: &mut crate::intersect::point_class::PointClassification<EntityRef>,
    ) -> Result<bool> {
        if !self.asked {
            self.asked = true;
            return point_3d_classify(k, b, input, pc);
        }
        let check = |f| crate::query::face::p3::check_face_coordinates(k, b, f, OP).is_ok();
        let checked = *self
            .checked
            .get_or_insert_with(|| faces.into_iter().all(check));
        let slot = self
            .indices
            .iter_mut()
            .find(|slot| slot.as_ref().is_none_or(|(f, _)| *f == input.face));
        let (true, true, Some(slot)) = (checked, input.outer_only, slot) else {
            return point_3d_classify(k, b, input, pc);
        };
        let (_, index) = slot.get_or_insert_with(|| {
            let index = FaceClassifyIndex::new(k, b, input.face, true);
            (input.face, index)
        });
        crate::query::face::p1::point_3d_classify_checked(
            k,
            b.into(),
            input.face,
            input.point,
            input.tolerance,
            input.intersect_boundaries,
            pc,
            input.options(),
            index.as_ref(),
        )
        .map(|uv| uv.is_some())
    }
}

impl FacePointInput {
    fn options(&self) -> crate::query::face::p1::Point3dClassifyOptions<'static> {
        crate::query::face::p1::Point3dClassifyOptions {
            guess_uv: self.guess,
            tgt_loops_only: self.outer_only,
            ..crate::query::face::p1::Point3dClassifyOptions::default()
        }
    }
}

/// `pTgtFace->Point3DClassify(point, tol, bDoBoundaryIntersections, sPointClass,
/// pOptGuessUV, bTgtLoopsOnly)` ([`crate::query::face::p1::point_3d_classify`]), with
/// no target loop list (the outer loop when `outer_only`).
fn point_3d_classify(
    k: &Kernel,
    b: &mut Brep,
    input: &FacePointInput,
    pc: &mut crate::intersect::point_class::PointClassification<EntityRef>,
) -> Result<bool> {
    let FacePointInput {
        face,
        point,
        tolerance,
        intersect_boundaries,
        ..
    } = *input;
    crate::query::face::p1::point_3d_classify_at(
        k,
        b,
        face,
        point,
        tolerance,
        intersect_boundaries,
        pc,
        input.options(),
    )
    .map(|uv| uv.is_some())
}

/// The point of the surface of `input`'s face nearest its point, where that is farther away than
/// its tolerance; `None` where it is not, or where the surface answers none.
///
/// # Errors
///
/// A cancellation, or an unported call.
fn foot_past_tolerance(k: &Kernel, b: &Brep, input: &FacePointInput) -> Result<Option<Point3>> {
    let Some(surface) = b.face(input.face)?.surface.as_ref() else {
        return Ok(None);
    };
    let foot = || -> Result<Option<Point3>> {
        let drop = surface.drop_point::<crate::topology::ObjectHandle>(
            k,
            input.point,
            &surface.natural_uv_domain_with_nurb(k)?,
            &crate::surface::surface::p5::DropPointOptions::default(),
        )?;
        if !drop.success {
            return Ok(None);
        }
        surface.evaluate_point(k, drop.result_uv).map(Some)
    };
    match foot() {
        Ok(foot) => Ok(foot.filter(|foot| foot.distance(input.point) > input.tolerance)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Geometry-only projection sequence used by `MakeEdgeInFaceWithVU`.
///
/// Tries face tolerance, then 10 and 300 times that tolerance, followed by
/// `DropAndTrimCurve` with 100 times the tolerance and both flags true. This
/// prefix is exposed independently so it can be compared before topology editing
/// dependencies become available. It does not create or insert an edge.
///
/// # Errors
/// Propagates projection errors and the actual missing callee's deferral.
pub fn drop_edge_curve(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    face_tolerance: f64,
) -> Result<EdgeCurveDrop> {
    for factor in [1.0, 10.0, 300.0] {
        let (uv_curves, max_drop_to_surf, max_approx_dev) =
            drop_curve(k, surface, domain, curve, interval, face_tolerance * factor)?;
        if !uv_curves.is_empty() {
            return Ok(EdgeCurveDrop {
                uv_curves,
                max_drop_to_surf,
                max_approx_dev,
            });
        }
    }
    let dropped = surface.drop_and_trim_curve::<crate::topology::ObjectHandle>(
        k,
        domain,
        curve,
        interval,
        face_tolerance * 100.0,
        true,
        true,
        None,
    )?;
    Ok(EdgeCurveDrop {
        uv_curves: dropped.uv_curves,
        max_drop_to_surf: dropped.max_drop_to_surf,
        max_approx_dev: dropped.max_approx_dev,
    })
}

/// Projection prefix outputs, without any topology mutation.
#[derive(Debug)]
pub struct EdgeCurveDrop {
    /// Projected UV curves; only a single result is adopted by the insertion body.
    pub uv_curves: Vec<Curve>,
    /// Largest distance of a dropped point from the curve.
    pub max_drop_to_surf: f64,
    /// Largest approximation deviation from the surface normal line.
    pub max_approx_dev: f64,
}

/// [`drop_edge_curve`] onto the surface of face `face` of `b` with the face's own
/// UV domain and tolerance: the projection prefix of `MakeEdgeInFaceWithVU` for a
/// face-owned surface, which classifies and builds its caches through the face.
///
/// # Errors
/// As [`drop_edge_curve`], and those of the face classification.
pub fn drop_edge_curve_on_face(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    curve: &Curve,
    interval: &Extent1d,
) -> Result<EdgeCurveDrop> {
    let record = b.face(face)?;
    let surface =
        required(record.surface.as_ref(), "face without surface")?.clone_for_evaluation()?;
    let (uv_domain, tolerance) = (record.uv_domain, record.tolerance);
    drop_edge_curve_in_face(k, b, face, &surface, &uv_domain, curve, interval, tolerance)
}

/// [`drop_edge_curve`] onto face `face` of `b`, whose surface `surface` is (a copy for
/// evaluation): upstream's surface is owned by the face, so `DropCurve` fetches the
/// face's cache (made here when its start point drop first asks) but, with that cache's
/// point testing off for the whole call, never classifies a drop on the face.
#[allow(clippy::too_many_arguments)]
fn drop_edge_curve_in_face(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    face_tolerance: f64,
) -> Result<EdgeCurveDrop> {
    let mut cache_made = false;
    for factor in [1.0, 10.0, 300.0] {
        // SmSurface::DropCurve turns the face cache's point testing off for its whole call
        // (`sChange1`, SmSurfaceDropLib.cpp:4315), so its start point drop keeps every
        // fast-drop solution without classifying it on the face; the face's cache is
        // still made there (`smsurf_GetSurfaceCache`, which may create its UV trims)
        let mut classify = |k: &Kernel, _: crate::math::Point2, _: f64| -> Result<bool> {
            if !cache_made {
                cache_made = true;
                // (`GetOwner()` is NULL while `CreateUVTrimCurve(s)` clears it: no face)
                if !b.is_surface_owner_cleared(face) {
                    crate::query::face::p2::face_surface_cache(k, b, face)?.release();
                }
            }
            Ok(true)
        };
        // the virtual SmSurface::DropCurve with the defaults bKeepAllDropCurves = TRUE,
        // no failure record, bCreatingUVTrimCurve = TRUE
        let dropped = surface.drop_curve_face_tested::<crate::surface::surface::p4::NoObject>(
            k,
            domain,
            curve,
            interval,
            face_tolerance * factor,
            true,
            None,
            true,
            Some(&mut classify),
        )?;
        if !dropped.uv_curves.is_empty() {
            return Ok(EdgeCurveDrop {
                uv_curves: dropped.uv_curves,
                max_drop_to_surf: dropped.max_drop_to_surf,
                max_approx_dev: dropped.max_approx_dev,
            });
        }
    }
    // the face's surface cache (upstream's tracer fetches it for the face-owned surface)
    let mut cache = crate::surface::surface::p1::SurfaceSolveContext::build_surface_cache(
        &mut crate::query::brep::BrepFaceServices::new(&mut *b),
        k,
        surface,
        Some(crate::topology::brep_cache::CacheObject::Surface(face)),
    )?;
    let dropped = surface.drop_and_trim_curve_in::<
        crate::topology::ObjectHandle,
        crate::topology::brep_cache::CacheObject,
    >(
        k,
        Some(&mut cache),
        domain,
        curve,
        interval,
        face_tolerance * 100.0,
        true,
        true,
        None,
    )?;
    Ok(EdgeCurveDrop {
        uv_curves: dropped.uv_curves,
        max_drop_to_surf: dropped.max_drop_to_surf,
        max_approx_dev: dropped.max_approx_dev,
    })
}

fn drop_curve(
    k: &Kernel,
    surface: &Surface,
    domain: &crate::geom::extent2d::Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    tolerance: f64,
) -> Result<(Vec<Curve>, f64, f64)> {
    // the virtual SmSurface::DropCurve with the defaults bKeepAllDropCurves = TRUE,
    // no failure record, bCreatingUVTrimCurve = TRUE
    let dropped = surface.drop_curve::<crate::surface::surface::p4::NoObject>(
        k, domain, curve, interval, tolerance, true, None, true,
    )?;
    Ok((
        dropped.uv_curves,
        dropped.max_drop_to_surf,
        dropped.max_approx_dev,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// A split edge's kept-trim cover raise goes to the new edge and vertex (#22002), so the
    /// new piece fits at `before` as the edge did, not at the raised tolerance it was given.
    #[test]
    fn a_split_cover_raised_edge_gives_its_raise_to_the_new_edge_and_vertex() {
        use crate::topology::edgeuse::p3::fit_tolerance;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        b.set_editing_enabled(true);
        let e = b.edge_list()[0];
        let before = b.edge(e).unwrap().tolerance;
        let after = 1e-3;
        assert!(before < after, "{before:e}");
        edge::set_tolerance(&mut b, e, after, true, true).unwrap();
        let mut raises = crate::topology::TrimCoverRaises::default();
        raises.edges.insert(e, (before, after));
        b.set_trim_cover_raises(raises);
        let fit = fit_tolerance(&k, &mut b, e).unwrap();
        assert_eq!(fit, before);

        let interval = b.edge(e).unwrap().interval;
        let (first, second, vertex) = crate::heal::stitch::p1::make_vertex_split_edge(
            &mut k,
            &mut b,
            e,
            (interval.min() + interval.max()) * 0.5,
        )
        .unwrap();
        let new_edge = [first, second]
            .into_iter()
            .flatten()
            .find(|&c| c != e)
            .unwrap();
        let vertex = vertex.unwrap();
        assert_eq!(b.edge(new_edge).unwrap().tolerance, after);

        let raises = b.trim_cover_raises();
        assert_eq!(raises.edges.get(&e), Some(&(before, after)));
        assert_eq!(
            raises.edges.get(&new_edge),
            Some(&(before, after)),
            "{raises:?}"
        );
        assert_eq!(
            raises.vertices.get(&vertex),
            Some(&(before, after)),
            "{raises:?}"
        );
        assert_eq!(fit_tolerance(&k, &mut b, new_edge).unwrap(), fit);
    }

    #[test]
    fn short_planar_ray_classifies_the_exterior_of_a_box() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        let outside = b.infinite_region();
        assert!(outside.is_some());
        let query = BrepQuery::of_brep(&b);
        let bounds =
            qbrep::calculate_bounding_box(&k, &mut b, BoundingBoxOptions::default()).unwrap();
        let regions = brep_regions(&b).unwrap();
        assert_eq!(
            exterior_from_planar_face(&k, &mut b, &query, &bounds, &regions).unwrap(),
            outside
        );
    }

    /// A cone is farthest along its axis on its edges where it ends in a circle there, and not known
    /// to be where it ends in its tip: a face may reach the tip without an edge or a vertex at it.
    /// The same for a sloping flat net, from `base` wide to `top` wide, in either direction.
    #[test]
    fn a_cone_is_not_farthest_on_its_edges_at_its_tip() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::primitive::api_primitives::create_cone_surface;
        let k = Kernel::default();
        for (base, top, down, up) in [
            (5.0, 2.0, true, true),
            (5.0, 0.0, true, false),
            (0.0, 5.0, false, true),
        ] {
            let cone = create_cone_surface(&k, Point3::ZERO, base, top, 10.0).unwrap();
            let cone = Surface::from(cone);
            let found = [-Vec3::Z, Vec3::Z].map(|out| is_farthest_on_its_edges(&cone, out));
            assert_eq!(found, [down, up], "{base} to {top}");
            let at = |x: f64, z: f64| Point3::new(x, z, z);
            let net = BSplineSurface::create_bilinear_surface(
                at(0.0, 0.0),
                at(base, 0.0),
                at(0.0, 10.0),
                at(top, 10.0),
            );
            let net = Surface::from(net.unwrap());
            let found = [-Vec3::Z, Vec3::Z].map(|out| is_farthest_on_its_edges(&net, out));
            assert_eq!(found, [down && up; 2], "the net, {base} to {top}");
        }
    }

    /// The flat ends of a box, a cylinder and a cone, blunt or pointed, name the region the rays do; a
    /// sphere has none.
    #[test]
    fn a_flat_end_names_the_region_outside() {
        use crate::primitive::api_primitives::{
            create_box, create_cone, create_cylinder, create_sphere,
        };
        let mut k = Kernel::default();
        for b in [
            create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap(),
            create_cylinder(&mut k, Point3::ZERO, 10.0, 200.0).unwrap(),
            create_cone(&mut k, Point3::ZERO, 10.0, 4.0, 20.0).unwrap(),
            create_cone(&mut k, Point3::ZERO, 10.0, 0.0, 20.0).unwrap(),
            create_cone(&mut k, Point3::ZERO, 0.0, 10.0, 20.0).unwrap(),
        ] {
            assert!(b.infinite_region().is_some());
            assert_eq!(
                infinite_region_by_flat_end(&k, &b).unwrap(),
                b.infinite_region()
            );
        }
        let ball = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        assert_eq!(infinite_region_by_flat_end(&k, &ball).unwrap(), None);
    }

    /// Where another wall lies on an end's plane or within the tolerance of it, or the body has no
    /// inside, a flat end names the region the rays do or none: none on a box with a hollow behind
    /// a wall two tolerances thick, whose far side is an end too and names the hollow, so the rays
    /// decide; theirs on two boxes that touch in a face, as one body and with the face between them
    /// kept, and on an open sheet.
    #[test]
    fn a_flat_end_beside_another_wall_names_the_region_the_rays_do() {
        use crate::boolean::api_brep::{boolean_difference, boolean_merge, boolean_union};
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut block = |corner: [f64; 3], [x, y, z]: [f64; 3]| {
            create_box(&mut k, Point3::from_array(corner), x, y, z).unwrap()
        };
        let whole = block([0.0; 3], [20.0; 3]);
        let wall = 2.0 * whole.tolerance();
        let hollow = block([5.0, 5.0, wall], [10.0, 10.0, 10.0]);
        let [a, c] = [0; 2].map(|_| block([0.0; 3], [10.0; 3]));
        let [beside, on_it] = [0; 2].map(|_| block([10.0, 2.0, 2.0], [10.0, 6.0, 6.0]));
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]]
            .map(|[x, y]| Point3::new(x, y, 0.0));
        let sides: Vec<Curve> = (0..4)
            .map(|i| {
                Curve::from(
                    crate::curve::line::Line::create_line_segment(
                        3,
                        square[i],
                        square[(i + 1) % 4],
                        None,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let bodies = [
            ("hollow", boolean_difference(&mut k, whole, hollow).unwrap()),
            ("joined", boolean_union(&mut k, a, beside).unwrap()),
            ("touching", boolean_merge(&mut k, c, on_it).unwrap()),
            (
                "sheet",
                crate::primitive::api_trim_ops::create_planar_faces(&mut k, &sides).unwrap(),
            ),
        ];
        for (name, mut b) in bodies {
            let query = BrepQuery::of_brep(&b);
            let rays = find_infinite_region(&mut k, &mut b, &query, None, None).unwrap();
            assert!(rays.is_some(), "{name}");
            let shown = infinite_region_by_flat_end(&k, &b).unwrap();
            println!(
                "{name}: rays {rays:?}, flat end {shown:?}, regions {}",
                brep_regions(&b).unwrap().len()
            );
            let expected = if name == "hollow" { None } else { rays };
            assert_eq!(shown, expected, "{name}");
        }
    }

    #[test]
    fn curved_solid_uses_the_general_exterior_ray() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let outside = b.infinite_region();
        assert!(outside.is_some());
        let query = BrepQuery::of_brep(&b);
        let bounds =
            qbrep::calculate_bounding_box(&k, &mut b, BoundingBoxOptions::default()).unwrap();
        let regions = brep_regions(&b).unwrap();
        assert_eq!(
            exterior_from_planar_face(&k, &mut b, &query, &bounds, &regions).unwrap(),
            None
        );
        assert_eq!(
            find_infinite_region(&mut k, &mut b, &query, None, None).unwrap(),
            outside
        );
    }

    /// A ray that meets a cylinder's wall 8 degrees from its tangent does not meet it clearly; one
    /// straight at the wall does, and so does one that runs almost along the flat end
    /// (tangency-labs/solidcraft#38764). The clear rays find the outside of the cylinder from a
    /// point beside it.
    #[test]
    fn a_ray_almost_along_a_curved_wall_is_not_a_clear_one() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0)
                .unwrap();
        let outside = b.infinite_region();
        assert!(outside.is_some());
        let query = BrepQuery::of_brep(&b);
        let along = 10.0 * det::cos(8.0 * std::f64::consts::PI / 180.0);
        for (start, direction, clear) in [
            ([-30.0, along, 9.0], [1.0, 0.0, 0.0], false),
            ([-30.0, 1.0, 9.0], [1.0, 0.0, 0.0], true),
            ([-30.0, 1.0, 22.0], [1.0, 0.0, -2.0 / 31.0], true),
        ] {
            let ([x, y, z], [dx, dy, dz]) = (start, direction);
            let (start, ray) = (Point3::new(x, y, z), Vec3::new(dx, dy, dz));
            let ray = ray.unitize().unwrap();
            let tolerance = b.tolerance();
            let hit = query
                .ray_fire_live(&k, &mut b, start, ray, tolerance, None)
                .unwrap();
            assert_eq!(hit.region, outside, "{start:?}");
            assert_eq!(
                meets_clearly(&k, &b, &hit, ray).unwrap(),
                Some(clear),
                "{start:?}"
            );
        }
        let edges = brep_edges(&b).unwrap();
        let start = Point3::new(30.0, 30.0, 40.0);
        assert_eq!(
            region_by_clear_rays(&k, &query, &b, &edges, &[0.12345, 0.56789], start).unwrap(),
            outside
        );
    }

    /// One ray straight at a flat end reads the outside of a rod of any length, standing on an axis
    /// or leaning. A ball has no flat face to ask.
    #[test]
    fn a_ray_straight_at_a_flat_end_finds_the_outside_of_a_rod() {
        let far = Vec3::new(812.7, -340.2, 95.1);
        for (axis, x) in [
            (Vec3::Z, Vec3::X),
            (Vec3::Z, Vec3::new(-0.6, 0.8, 0.0)),
            (Vec3::X, Vec3::new(0.0, 0.28, 0.96)),
            (-Vec3::Y, Vec3::X),
            (Vec3::new(0.0, 0.6, 0.8), Vec3::X),
            (Vec3::new(0.05, 0.02, 1.0), Vec3::new(1.0, 0.0, -0.05)),
            (Vec3::new(1.0, 1.0, 1.0), Vec3::new(1.0, -1.0, 0.0)),
        ] {
            for ratio in [0.1, 2.0, 20.0, 60.0, 2000.0] {
                let mut k = Kernel::default();
                let (axis, x) = (axis.unitize().unwrap(), x.unitize().unwrap());
                let frame = Axis2Placement::new(far, x, axis.cross(x));
                let mut b = crate::primitive::api_primitives::create_cylinder_on(
                    &mut k,
                    &frame,
                    3.0,
                    3.0 * ratio,
                )
                .unwrap();
                let outside = b.infinite_region();
                assert!(outside.is_some());
                let query = BrepQuery::of_brep(&b);
                let bounds =
                    qbrep::calculate_bounding_box(&k, &mut b, BoundingBoxOptions::default())
                        .unwrap();
                let read = region_before_a_flat_face(&k, &query, &b, &bounds).unwrap();
                assert_eq!(read, outside, "axis {axis:?}, {ratio} long");
                let found = find_infinite_region(&mut k, &mut b, &query, None, None).unwrap();
                assert_eq!(found, outside, "axis {axis:?}, {ratio} long");
            }
        }
        let mut k = Kernel::default();
        let mut ball =
            crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let query = BrepQuery::of_brep(&ball);
        let bounds =
            qbrep::calculate_bounding_box(&k, &mut ball, BoundingBoxOptions::default()).unwrap();
        let read = region_before_a_flat_face(&k, &query, &ball, &bounds).unwrap();
        assert_eq!(read, None);
    }

    /// A box thinner than the tolerance is refused wherever it lies and whichever way it is thin, as
    /// its two ends lie on each other and enclose nothing. One twice as thick as the tolerance is a
    /// box, and neither it nor a flat sheet is taken for a body pressed flat. The first is the box of
    /// the golden case gen0179, which came out as two faces on the same four edges.
    #[test]
    fn a_box_thinner_than_the_tolerance_is_refused_not_pressed_flat() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let far = Point3::new(
            -35.220_659_334_439_15,
            98.527_143_252_172_3,
            79.151_566_265_085_96,
        );
        let (long, wide) = (39.223_312_263_493_18, 25.637_482_019_697_56);
        for at in [far, Point3::ZERO] {
            for thin in [1.483_033e-7, 2e-6, 5e-6, 9e-6, 2e-5] {
                for [x, y, z] in [[thin, long, wide], [long, thin, wide], [long, wide, thin]] {
                    let made = create_box(&mut k, at, x, y, z);
                    if thin < 1e-5 {
                        assert!(made.is_err(), "{x} by {y} by {z} at {at:?}");
                        continue;
                    }
                    let b = made.unwrap();
                    assert_eq!(b.face_list().len(), 6, "{x} by {y} by {z} at {at:?}");
                    assert!(!encloses_nothing(&k, &b, &brep_edges(&b).unwrap()).unwrap());
                }
            }
        }
    }

    /// A UV trim curve that cannot be split does not leave the edge split half done
    /// (review of #16956): the split of a box edge whose uses carry trim curves on a
    /// face without surface (the trim split's `NER` on the surface) completes, with the new
    /// edge and vertex in the B-rep, the uses rewired to it, and the trim curves of the
    /// uses dropped. A box edge has four uses (each of its two faces is used from both
    /// sides), split in mate pairs; every face they reach loses its surface, so every
    /// trim split fails. Before, the trim split's error was returned after the uses had been
    /// rewired to an edge the B-rep never took in.
    #[test]
    fn a_failed_uv_trim_split_still_completes_the_edge_split() {
        use crate::topology::edgeuse::p1 as eu1;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        b.set_editing_enabled(true);
        let edge = b.edge_list()[0];
        let interval = b.edge(edge).unwrap().interval;
        let parameter = (interval.min() + interval.max()) * 0.5;
        let uses = b.edge(edge).unwrap().edgeuses.clone();
        assert_eq!(uses.len(), 4);
        for &eu in &uses {
            // the edge's own curve stands in as the trim curve: the split only needs its
            // interval to hold the split parameter well inside
            let trim = b.edge(edge).unwrap().curve.clone().unwrap();
            eu1::set_uv_trim_curve(
                &mut b,
                eu,
                eu1::UvTrimCurveArg::New(Box::new(trim)),
                0.0,
                false,
                None,
            )
            .unwrap();
            // `SetUVTrimCurve` keeps the curve on the same-oriented use of the mate pair
            assert!(eu1::uv_trim_curve(&b, eu).unwrap().0.is_some());
        }
        for &eu in &uses {
            let face = eu1::face(&b, eu).unwrap().unwrap();
            b.face_mut(face).unwrap().surface = None;
        }
        let (edges, vertices) = (b.edge_list().len(), b.vertex_list().len());

        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let curve_ref =
            |e: EdgeId, _type_code: i64| crate::topology::loopuse::notify_ref(EntityRef::Edge(e));
        let out =
            make_vertex_split_edge(&mut k, &mut b, edge, parameter, &mut env, &curve_ref).unwrap();

        assert!(out.split);
        let [first, second] = out.edges.unwrap();
        let new_edge = if first == edge { second } else { first };
        assert_ne!(new_edge, edge);
        assert_eq!(b.edge_list().len(), edges + 1);
        assert_eq!(b.vertex_list().len(), vertices + 1);
        assert!(b.edge_list().contains(&new_edge));
        assert!(b.vertex_list().contains(&out.vertex.unwrap()));
        let new_uses = b.edge(new_edge).unwrap().edgeuses.clone();
        assert_eq!(new_uses.len(), uses.len());
        for &eu in uses.iter().chain(&new_uses) {
            assert!(eu1::uv_trim_curve(&b, eu).unwrap().0.is_none(), "{eu:?}");
        }
        for &eu in &new_uses {
            assert_eq!(b.edgeuse(eu).unwrap().edge, Some(new_edge));
        }
    }

    mod notifications {
        use super::*;
        use crate::geom::attribute::{ids, Attribute, AttributeStore, Behavior, ObjectKey};
        use crate::geom::context::{Context, MarkLock, ALL_MARKS};
        use crate::geom::object::ObjectRef;
        use crate::topology::edge::notification_test_support as callbacks;
        use crate::topology::topology::Topology;
        use std::collections::BTreeMap;

        fn split_key(entity: EntityRef) -> ObjectRef {
            let (base, index, type_code) = match entity {
                EntityRef::Edge(id) => (100, id.index(), edge::TYPE),
                EntityRef::Vertex(id) => (200, id.index(), vertex::TYPE),
                EntityRef::Edgeuse(id) => (300, id.index(), crate::topology::edgeuse::p1::TYPE),
                EntityRef::Vertexuse(id) => (400, id.index(), vertexuse::TYPE),
                EntityRef::Shell(id) => (
                    500,
                    id.index(),
                    crate::topology::loopuse::notify_ref(entity).type_code,
                ),
                _ => panic!("unexpected split entity"),
            };
            ObjectRef {
                key: ObjectKey(base + u64::from(index)),
                type_code,
            }
        }

        fn split_curve_ref(edge: EdgeId, type_code: i64) -> ObjectRef {
            ObjectRef {
                key: ObjectKey(1000 + u64::from(edge.index())),
                type_code,
            }
        }

        fn split_wire() -> (Brep, EdgeId) {
            let mut b = Brep::new();
            b.set_key(ObjectKey(77));
            b.set_editing_enabled(true);
            let start = b.add_vertex(Point3::ZERO).unwrap();
            let end = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
            let edge = b.add_edge(start, end).unwrap();
            b.edge_mut(edge).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
            b.edge_mut(edge).unwrap().curve = Some(Curve::from(
                crate::curve::line::Line::from_points(Point3::ZERO, Point3::new(1.0, 0.0, 0.0), 3),
            ));
            for (vertex, orientation) in [(start, OrientType::Same), (end, OrientType::Opposite)] {
                let vu = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(vertex),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                let eu = b
                    .add_edgeuse_record(crate::topology::Edgeuse {
                        edge: Some(edge),
                        owner: crate::topology::EdgeuseOwner::Shell(None),
                        vertexuse: Some(vu),
                        orientation,
                        ..crate::topology::Edgeuse::default()
                    })
                    .unwrap();
                b.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
                b.vertex_mut(vertex).unwrap().vertexuses.push(vu);
                b.edge_mut(edge).unwrap().edgeuses.push(eu);
            }
            (b, edge)
        }

        #[test]
        fn actual_split_issues_copied_curve_identity_and_retains_refusal_prefix() {
            use std::cell::RefCell;

            for refuse_copy in [false, true] {
                let mut k = Kernel::default();
                let mut b = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::ZERO,
                    10.0,
                    20.0,
                    30.0,
                )
                .unwrap();
                b.set_editing_enabled(true);
                let edge = b.edge_list()[0];
                let serial = b.notify_serial().unwrap();
                let key_of = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
                let interval = b.edge(edge).unwrap().interval;
                let parameter = (interval.min() + interval.max()) * 0.5;
                let primary = edge::primary_edgeuse(&b, edge).unwrap().unwrap();
                let same = b.edgeuse(primary).unwrap().orientation == OrientType::Same;
                let expected_interval = if same {
                    Extent1d::from_min_max(interval.min(), parameter)
                } else {
                    Extent1d::from_min_max(parameter, interval.max())
                };
                let original = b.edge_mut(edge).unwrap().curve.as_mut().unwrap();
                let original_key = k
                    .context
                    .geometry_key(original.notify_identity_slot())
                    .unwrap();
                let original_ref = ObjectRef {
                    key: original_key,
                    type_code: original.type_code(),
                };
                let before = (b.edge_list().len(), b.vertex_list().len());
                let mut records = crate::topology::topology::NotifyRecords::new();
                crate::topology::brep::p3::seed_records(&mut records, &b, &key_of);
                let mut attributes = AttributeStore::default();
                let label = attributes
                    .insert(Attribute::long(ids::USER_1, 73, Behavior::Copy))
                    .unwrap();
                attributes.add_attribute(original_key, label).unwrap();
                let events = callbacks::install(&mut k.context);
                let issued = RefCell::new(Vec::new());
                let issuer = |id: EdgeId, curve: &mut Curve, env: &mut edge::NotifyEnv<'_>| {
                    let before = curve.notify_key();
                    assert!(env.context.as_deref().unwrap().doing_boolean());
                    if refuse_copy && id != edge {
                        assert_eq!(before, None);
                        return Err(SolidError::invalid_input(
                            "test curve issuer",
                            "refused copied curve",
                        ));
                    }
                    let reference = issue_curve_identity(id, curve, env)?;
                    issued.borrow_mut().push((id, before, reference));
                    Ok(reference)
                };
                let result = make_vertex_split_edge_with_kernel_curve_identity(
                    &mut k,
                    &mut b,
                    edge,
                    parameter,
                    &mut edge::NotificationStores {
                        records: &mut records,
                        attributes: &mut attributes,
                        key_of: &key_of,
                    },
                    CurveIdentity::Actual(&issuer),
                );
                assert!(!k.context.doing_boolean());
                callbacks::assert_installed(&k.context, &events);
                assert_eq!(
                    (b.edge_list().len(), b.vertex_list().len()),
                    (before.0 + 1, before.1 + 1)
                );
                assert_eq!(b.edge(edge).unwrap().interval, expected_interval);
                assert_eq!(issued.borrow()[0], (edge, Some(original_key), original_ref));
                let new_edge = *b.edge_list().last().unwrap();
                let events = events.lock().unwrap();
                if refuse_copy {
                    assert!(result.is_err());
                    assert_eq!(issued.borrow().len(), 1);
                    assert!(b.edge(new_edge).unwrap().curve.is_none());
                    assert!(events
                        .iter()
                        .any(|event| event.operation == NotifyOperation::PreEdit));
                    assert!(!events
                        .iter()
                        .any(|event| event.operation == NotifyOperation::Split));
                } else {
                    let output = result.unwrap();
                    assert!(output.split);
                    assert_eq!(issued.borrow().len(), 2);
                    let (id, before, new_ref) = issued.borrow()[1];
                    assert_eq!((id, before), (new_edge, None));
                    assert_ne!(new_ref.key, original_key);
                    assert_ne!(new_ref.key, key_of(EntityRef::Edge(new_edge)).key);
                    let installed = b.edge(new_edge).unwrap().curve.as_ref().unwrap();
                    assert_eq!(installed.notify_key(), Some(new_ref.key));
                    assert_eq!(installed.owner(), Some(key_of(EntityRef::Edge(new_edge))));
                    let copied = attributes.find_attribute(new_ref.key, ids::USER_1).unwrap();
                    assert_ne!(copied, label);
                    assert_eq!(attributes.get(copied).unwrap().long_value(), Some(73));
                    let split: Vec<_> = events
                        .iter()
                        .filter(|event| event.operation == NotifyOperation::Split)
                        .collect();
                    assert_eq!(split.len(), 2);
                    assert_eq!((split[0].callback, split[1].callback), ("user", "system"));
                    for event in split {
                        assert_eq!(event.caller, original_ref);
                        assert_eq!(
                            event.data,
                            [
                                Some(original_ref),
                                Some(new_ref),
                                Some(key_of(EntityRef::Edge(edge)))
                            ]
                        );
                    }
                }
                assert_eq!(
                    b.edge(edge).unwrap().curve.as_ref().unwrap().notify_key(),
                    Some(original_key)
                );
            }
        }

        #[test]
        fn split_uses_real_stores_callbacks_and_restores_each_context_on_success() {
            #[derive(Clone, Copy)]
            enum Binding {
                Kernel,
                External(bool),
                Null,
            }

            for previous in [false, true] {
                for binding in [
                    Binding::Kernel,
                    Binding::External(false),
                    Binding::External(true),
                    Binding::Null,
                ] {
                    let mut k = Kernel::default();
                    k.context.set_doing_boolean(previous);
                    let kernel_events = callbacks::install(&mut k.context);
                    let mut external = Context::default();
                    let external_events = callbacks::install(&mut external);
                    if let Binding::External(previous) = binding {
                        external.set_doing_boolean(previous);
                    }
                    let mut outer =
                        MarkLock::new(core::slice::from_mut(&mut k.context), 0, ALL_MARKS).unwrap();
                    let mark = outer.mark_type();
                    let mark_value = k.context.current_mark(mark);
                    let (mut b, edge) = split_wire();
                    let edge_ref = split_key(EntityRef::Edge(edge));
                    let curve_type = b.edge(edge).unwrap().curve.as_ref().unwrap().type_code();
                    let original_curve = split_curve_ref(edge, curve_type);
                    let mut record = Topology::default();
                    record.set_user_index1(912);
                    record.mark(Some(&k.context), mark);
                    let mut records = crate::topology::topology::NotifyRecords::from(
                        BTreeMap::from([(edge_ref.key, record)]),
                    );
                    for (id, _) in b.vertices().iter() {
                        records.insert(split_key(EntityRef::Vertex(id)).key, Topology::default());
                    }
                    for (id, _) in b.edgeuses().iter() {
                        records.insert(split_key(EntityRef::Edgeuse(id)).key, Topology::default());
                    }
                    for (id, _) in b.vertexuses().iter() {
                        records
                            .insert(split_key(EntityRef::Vertexuse(id)).key, Topology::default());
                    }
                    let mut attributes = AttributeStore::default();
                    let label = attributes
                        .insert(Attribute::long(ids::USER_1, 73, Behavior::Copy))
                        .unwrap();
                    attributes.add_attribute(original_curve.key, label).unwrap();
                    let tessellating = attributes
                        .insert(Attribute::new(ids::TESSELLATING, Behavior::Reference))
                        .unwrap();
                    attributes.add_attribute(b.key(), tessellating).unwrap();
                    let result = match binding {
                        Binding::Kernel => make_vertex_split_edge_with_kernel_context(
                            &mut k,
                            &mut b,
                            edge,
                            0.5,
                            &mut edge::NotificationStores {
                                records: &mut records,
                                attributes: &mut attributes,
                                key_of: &split_key,
                            },
                            &split_curve_ref,
                        ),
                        Binding::External(_) | Binding::Null => make_vertex_split_edge(
                            &mut k,
                            &mut b,
                            edge,
                            0.5,
                            &mut edge::NotifyEnv {
                                records: &mut records,
                                attributes: &mut attributes,
                                context: if matches!(binding, Binding::External(_)) {
                                    Some(&mut external)
                                } else {
                                    None
                                },
                                key_of: &split_key,
                            },
                            &split_curve_ref,
                        ),
                    };
                    let output = result.unwrap();
                    assert!(output.split);
                    assert_eq!(output.edges, Some([edge, EdgeId::from_index(1)]));
                    assert_eq!(output.vertex, Some(VertexId::from_index(2)));
                    assert_eq!(
                        b.vertex(VertexId::from_index(2)).unwrap().point,
                        Point3::new(0.5, 0.0, 0.0)
                    );
                    assert_eq!((b.edge_list().len(), b.vertex_list().len()), (2, 3));
                    assert_eq!(k.context.doing_boolean(), previous);
                    assert!(k.context.is_mark_locked(mark));
                    assert_eq!(k.context.current_mark(mark), mark_value);
                    assert!(records
                        .get(&edge_ref.key)
                        .unwrap()
                        .is_marked(&k.context, mark));
                    assert_eq!(records.get(&edge_ref.key).unwrap().user_index1(), 912);
                    assert_eq!(
                        records
                            .get(&split_key(EntityRef::Edge(EdgeId::from_index(1))).key)
                            .unwrap()
                            .user_index1(),
                        912
                    );
                    if let Binding::External(previous) = binding {
                        assert_eq!(external.doing_boolean(), previous);
                    }
                    callbacks::assert_installed(&k.context, &kernel_events);
                    callbacks::assert_installed(&external, &external_events);
                    let new_edge = EdgeId::from_index(1);
                    let new_curve = split_curve_ref(new_edge, curve_type);
                    assert_eq!(
                        b.edge(new_edge).unwrap().curve.as_ref().unwrap().owner(),
                        Some(split_key(EntityRef::Edge(new_edge)))
                    );
                    let copied_label = attributes
                        .find_attribute(new_curve.key, ids::USER_1)
                        .unwrap();
                    assert_ne!(copied_label, label);
                    assert_eq!(attributes.get(copied_label).unwrap().long_value(), Some(73));
                    assert_eq!(
                        attributes.find_attribute(original_curve.key, ids::USER_1),
                        Some(label)
                    );
                    assert_eq!(
                        attributes.find_attribute(b.key(), ids::TESSELLATING),
                        Some(tessellating)
                    );
                    let kernel_log = kernel_events.lock().unwrap();
                    let external_log = external_events.lock().unwrap();
                    let events = match binding {
                        Binding::Kernel => {
                            assert!(external_log.is_empty());
                            &*kernel_log
                        }
                        Binding::External(_) => {
                            assert!(kernel_log.is_empty());
                            &*external_log
                        }
                        Binding::Null => {
                            assert!(kernel_log.is_empty());
                            assert!(external_log.is_empty());
                            outer
                                .release(core::slice::from_mut(&mut k.context))
                                .unwrap();
                            continue;
                        }
                    };
                    let expected = [
                        (NotifyOperation::PreEdit, edge_ref),
                        (
                            NotifyOperation::ChangeGeometry,
                            split_key(EntityRef::Edge(new_edge)),
                        ),
                        (NotifyOperation::ChangeOwner, new_curve),
                        (NotifyOperation::Split, original_curve),
                        (
                            NotifyOperation::ChangeGeometry,
                            split_key(EntityRef::Vertex(VertexId::from_index(2))),
                        ),
                        (NotifyOperation::AddToBrep, brep_ref(&b)),
                        (NotifyOperation::SplitInBrep, brep_ref(&b)),
                    ];
                    assert_eq!(events.len(), expected.len() * 2);
                    for (pair, (operation, caller)) in events.chunks_exact(2).zip(expected) {
                        assert_eq!((pair[0].callback, pair[1].callback), ("user", "system"));
                        for event in pair {
                            assert_eq!((event.operation, event.caller), (operation, caller));
                            assert_eq!(event.data, pair[0].data);
                        }
                    }
                    assert_eq!(events[0].data, [Some(edge_ref), Some(brep_ref(&b)), None]);
                    assert_eq!(
                        events[6].data,
                        [Some(original_curve), Some(new_curve), Some(edge_ref)]
                    );
                    assert_eq!(
                        events[10].data,
                        [
                            Some(split_key(EntityRef::Vertex(VertexId::from_index(2)))),
                            Some(brep_ref(&b)),
                            None
                        ]
                    );
                    assert_eq!(
                        events[12].data,
                        [
                            Some(edge_ref),
                            Some(edge_ref),
                            Some(split_key(EntityRef::Edge(new_edge)))
                        ]
                    );
                    outer
                        .release(core::slice::from_mut(&mut k.context))
                        .unwrap();
                }
            }
        }

        #[test]
        fn kernel_shell_vertex_registers_real_topology_and_notifies_in_order() {
            let mut k = Kernel::default();
            let events = callbacks::install(&mut k.context);
            let mut b = Brep::new();
            let region = b
                .add_region_record(crate::topology::Region::default())
                .unwrap();
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let result = make_shell_vertex_with_kernel_context(
                &mut k,
                &mut b,
                Some(region),
                Point3::ZERO,
                &mut edge::NotificationStores {
                    records: &mut records,
                    attributes: &mut attributes,
                    key_of: &split_key,
                },
            );
            let (shell, vertex) = result.unwrap();
            assert_eq!(b.vertices().len(), 1);
            assert_eq!(b.shells().len(), 1);
            assert_eq!(b.vertexuses().len(), 1);
            assert_eq!(b.region(region).unwrap().shells, vec![shell]);
            assert_eq!(b.shell(shell).unwrap().region, Some(region));
            assert_eq!(b.vertex(vertex).unwrap().point, Point3::ZERO);
            assert_eq!(b.vertex(vertex).unwrap().tolerance, b.tolerance());
            let vu = b.vertex(vertex).unwrap().vertexuses[0];
            assert_eq!(records.len(), 3);
            for entity in [
                EntityRef::Shell(shell),
                EntityRef::Vertex(vertex),
                EntityRef::Vertexuse(vu),
            ] {
                assert!(records.contains_key(&split_key(entity).key));
            }
            callbacks::assert_installed(&k.context, &events);
            let events = events.lock().unwrap();
            let vertex_ref = split_key(EntityRef::Vertex(vertex));
            let shell_ref = split_key(EntityRef::Shell(shell));
            let expected = [
                (
                    NotifyOperation::ChangeGeometry,
                    split_key(EntityRef::Vertexuse(vu)),
                ),
                (NotifyOperation::ChangeGeometry, vertex_ref),
                (NotifyOperation::AddToBrep, brep_ref(&b)),
                (NotifyOperation::AddToBrep, brep_ref(&b)),
            ];
            assert_eq!(events.len(), expected.len() * 2, "{events:?}");
            for (pair, (operation, caller)) in events.chunks_exact(2).zip(expected) {
                assert_eq!((pair[0].callback, pair[1].callback), ("user", "system"));
                for event in pair {
                    assert_eq!((event.operation, event.caller), (operation, caller));
                    assert_eq!(event.data, pair[0].data);
                }
            }
            assert_eq!(events[0].data, [None; 3]);
            assert_eq!(events[2].data, [None; 3]);
            assert_eq!(events[4].data, [Some(vertex_ref), Some(brep_ref(&b)), None]);
            assert_eq!(events[6].data, [Some(shell_ref), Some(brep_ref(&b)), None]);
        }

        #[test]
        fn kernel_split_refusals_restore_state_without_notifying() {
            for previous in [false, true] {
                let mut k = Kernel::default();
                k.context.set_doing_boolean(previous);
                let events = callbacks::install(&mut k.context);
                let (mut b, edge) = split_wire();
                let mut records =
                    crate::topology::topology::NotifyRecords::from(BTreeMap::from([(
                        split_key(EntityRef::Edge(edge)).key,
                        Topology::default(),
                    )]));
                let mut attributes = AttributeStore::default();
                let mut stores = edge::NotificationStores {
                    records: &mut records,
                    attributes: &mut attributes,
                    key_of: &split_key,
                };
                for parameter in [0.0, 1.0, -1.0, 2.0, f64::MAX] {
                    let output = make_vertex_split_edge_with_kernel_context(
                        &mut k,
                        &mut b,
                        edge,
                        parameter,
                        &mut stores,
                        &|_, _| panic!("refusal must precede curve identity lookup"),
                    )
                    .unwrap();
                    assert!(!output.split);
                    assert_eq!(k.context.doing_boolean(), previous);
                }
                b.set_editing_enabled(false);
                let output = make_vertex_split_edge_with_kernel_context(
                    &mut k,
                    &mut b,
                    EdgeId::from_index(999),
                    0.5,
                    &mut stores,
                    &split_curve_ref,
                )
                .unwrap();
                assert!(!output.split);
                assert_eq!(k.context.doing_boolean(), previous);
                assert!(events.lock().unwrap().is_empty());
                callbacks::assert_installed(&k.context, &events);
                assert_eq!((b.edge_list().len(), b.vertex_list().len()), (1, 2));
            }
        }
    }

    #[test]
    fn ray_errors_without_an_upstream_status_propagate() {
        assert!(ray_success(&Ok(())).unwrap());
        assert!(!ray_success(&Err(SolidError::sm_err(OP))).unwrap());
        assert!(!ray_success(&Err(SolidError::invalid_input(OP, "native"))).unwrap());
        let internal = [
            SolidError::Unported {
                upstream: "SmShell::RayFire",
                unit: "topology.shell",
            },
            SolidError::NotFound {
                operation: OP,
                entity: EntityRef::Edge(EdgeId::from_index(7)),
            },
            SolidError::PreparationRequired { operation: OP },
            SolidError::port_invariant("topology::brep_cache", "edge owner is not in source B-rep"),
            // A port invariant from any operation, not only the B-rep cache's own
            // identity errors (these used to pass for a missed ray).
            SolidError::port_invariant("topology::shell", "faceuse without face"),
            SolidError::port_invariant("query::brep", "solver owner is not a cache owner"),
        ];
        for e in internal {
            assert_eq!(ray_success(&Err(e.clone())), Err(e));
        }
    }

    #[test]
    fn zero_ray_direction_retains_the_defined_native_status() {
        let e = ray_direction(Vec3::ZERO).unwrap_err();
        assert_eq!(e.upstream_status(), Some(1007));
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::ZeroLengthVector)
        );
        assert_eq!(ray_direction(Vec3::Z).unwrap(), Vec3::Z);
    }

    /// WR-469: a box face's diagonal, given with its UV trim, overshooting its far corner
    /// by 0.7 of that corner's tolerance along the face. Returns the far corner's
    /// tolerance before and after and the end gap, or `None` when a dependency the
    /// success path needs is still unported.
    fn diagonal_overshooting_its_corner() -> Option<(f64, f64, f64)> {
        use crate::topology::edgeuse::p1 as eu1;
        let k = &mut Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        b.set_editing_enabled(true);
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| eu1::face(&b, e).is_ok_and(|f| f.is_some()))
            .unwrap();
        let face = eu1::face(&b, eu).unwrap().unwrap();
        let opposite = eu1::cw_edgeuse(&b, eu1::cw_edgeuse(&b, eu).unwrap().unwrap())
            .unwrap()
            .unwrap();
        let (near, far) = (
            eu1::vertexuse(&b, eu).unwrap().unwrap(),
            eu1::vertexuse(&b, opposite).unwrap().unwrap(),
        );
        let vertex_of = |b: &Brep, vu: VertexuseId| b.vertexuse(vu).unwrap().vertex.unwrap();
        let (p, q) = (
            vertex::point(&b, vertex_of(&b, near)).unwrap(),
            vertex::point(&b, vertex_of(&b, far)).unwrap(),
        );
        let tolerance = vertex::tolerance(&b, vertex_of(&b, far)).unwrap();
        let gap = 0.7 * tolerance;
        let end = q + (q - p) * (gap / q.distance(p));
        // The UV trim given, as an intersection gives it: no curve drop, whose edge
        // tolerance would cover the gap.
        let crate::surface::surface::SurfaceKind::Plane(plane) =
            b.face(face).unwrap().surface.as_ref().unwrap().kind()
        else {
            panic!("box face is not a plane");
        };
        let (uv_p, uv_end) = (
            plane.project_point_to_uv_domain(p),
            plane.project_point_to_uv_domain(end),
        );
        let uv_trim = Curve::from(crate::curve::line::Line::from_points(
            Point3::new(uv_p.x, uv_p.y, 0.0),
            Point3::new(uv_end.x, uv_end.y, 0.0),
            3,
        ));
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let key_of = |e: EntityRef| crate::topology::loopuse::notify_ref(e);
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        let curve_ref = |e: EdgeId, type_code: i64| crate::geom::object::ObjectRef {
            key: crate::geom::attribute::ObjectKey(1000 + u64::from(e.index())),
            type_code,
        };
        let made = make_edge_in_face_with_vu(
            k,
            &mut b,
            EdgeInFaceInput {
                face: Some(face),
                vertices: [Some(near), Some(far)],
                curve: Some(Curve::from(crate::curve::line::Line::from_points(
                    p, end, 3,
                ))),
                uv_trim: Some(uv_trim),
                drop_fail: None,
                interval: Extent1d::from_min_max(0.0, 1.0),
                orientation: OrientType::Same,
                curve_zone_tol_3d: crate::geom::tol::zone_tol3d(k, 1e-7),
            },
            &mut env,
            &curve_ref,
        );
        if let Err(e) = made {
            // A dependency the success path needs may still be unported.
            assert!(matches!(e, SolidError::Unported { .. }), "{e:?}");
            return None;
        }
        Some((
            tolerance,
            vertex::tolerance(&b, vertex_of(&b, far)).unwrap(),
            gap,
        ))
    }

    /// WR-469: a new edge that ends `gap` from its vertex, above half the vertex's
    /// tolerance (steel-026: 5.44e-6 against 5.42e-6), leaves the vertex a tolerance of
    /// at least twice the gap. The tolerance it had (which `RefreshTolerance(FALSE)` keeps,
    /// as the pinned C++ leaves it) is under twice the gap: 0.7 of it doubled is 1.4 of it.
    #[test]
    fn new_edge_grows_its_vertices_tolerance_to_twice_the_end_gap() {
        let Some((before, grown, gap)) = diagonal_overshooting_its_corner() else {
            return;
        };
        assert!(
            before < 2.0 * gap,
            "tolerance {before} before, end gap {gap}"
        );
        assert!(
            grown >= 2.0 * gap * (1.0 - 1e-12),
            "tolerance {grown} for an end gap {gap}"
        );
    }

    /// An off-face line drop on a box face: the line lies twice the summed certificates
    /// above the face (within the drop's own tolerance), so the drop grows the edge to
    /// cover its measured distance. Returns the output, the bound the two inputs certify
    /// and the edge's tolerance after the drop.
    fn off_face_drop() -> Result<(EdgeInFaceOutput, f64, f64)> {
        use crate::topology::edgeuse::p1 as eu1;
        let k = &mut Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
            .unwrap();
        b.set_editing_enabled(true);
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| eu1::face(&b, e).is_ok_and(|f| f.is_some()))
            .unwrap();
        let Some(face) = eu1::face(&b, eu).unwrap() else {
            return Err(SolidError::invalid_input(OP, "box edgeuse without a face"));
        };
        let Some(opposite) =
            eu1::cw_edgeuse(&b, eu1::cw_edgeuse(&b, eu).unwrap().unwrap()).unwrap()
        else {
            return Err(SolidError::invalid_input(
                OP,
                "box edgeuse without an opposite",
            ));
        };
        let (near, far) = (
            eu1::vertexuse(&b, eu).unwrap().unwrap(),
            eu1::vertexuse(&b, opposite).unwrap().unwrap(),
        );
        let vertex_of = |b: &Brep, vu: VertexuseId| b.vertexuse(vu).unwrap().vertex.unwrap();
        let (p, q) = (
            vertex::point(&b, vertex_of(&b, near)).unwrap(),
            vertex::point(&b, vertex_of(&b, far)).unwrap(),
        );
        let crate::surface::surface::SurfaceKind::Plane(plane) =
            b.face(face).unwrap().surface.as_ref().unwrap().kind()
        else {
            return Err(SolidError::invalid_input(OP, "box face is not a plane"));
        };
        // The bound the drop certifies is the curve's and the face's tolerances summed;
        // lift the line twice that, still within the drop's largest tolerance (300 times
        // the face's), so the drop measures it rather than giving up.
        let curve_zone_tol_3d = crate::geom::tol::zone_tol3d(k, 1e-7);
        let bound = crate::geom::tol::constructed_gap_bound(
            k,
            curve_zone_tol_3d,
            b.face(face).unwrap().tolerance,
        );
        let lift = plane.evaluate_normal() * (2.0 * bound);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let key_of = |e: EntityRef| crate::topology::loopuse::notify_ref(e);
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        let curve_ref = |e: EdgeId, type_code: i64| crate::geom::object::ObjectRef {
            key: crate::geom::attribute::ObjectKey(1000 + u64::from(e.index())),
            type_code,
        };
        // no UV trim: the insertion drops the curve onto the face
        let made = make_edge_in_face_with_vu(
            k,
            &mut b,
            EdgeInFaceInput {
                face: Some(face),
                vertices: [Some(near), Some(far)],
                curve: Some(Curve::from(crate::curve::line::Line::from_points(
                    p + lift,
                    q + lift,
                    3,
                ))),
                uv_trim: None,
                drop_fail: None,
                interval: Extent1d::from_min_max(0.0, 1.0),
                orientation: OrientType::Same,
                curve_zone_tol_3d,
            },
            &mut env,
            &curve_ref,
        );
        let made = made?;
        let tolerance = b.edge(made.edge)?.tolerance;
        Ok((made, bound, tolerance))
    }

    #[test]
    fn an_off_face_curve_grows_the_edge_to_cover_the_drop() {
        match off_face_drop() {
            Ok((_, bound, tolerance)) => assert!(
                tolerance >= 2.0 * bound * (1.0 - 1e-9),
                "edge tolerance {tolerance} does not cover the {:.3e} gap",
                2.0 * bound
            ),
            Err(e) if e.is_unported_or_cancelled() => {}
            Err(e) => panic!("a drop was refused: {e:?}"),
        }
    }

    #[test]
    fn extreme_parameters_do_not_panic_and_editing_refusal_clears_outputs() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let v0 = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let e = b.add_edge(v0, v1).unwrap();
        b.edge_mut(e).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
        // Endpoint outputs walk the primary/mate edge uses, as native does.
        for (vertex, orientation) in [(v0, OrientType::Same), (v1, OrientType::Opposite)] {
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vertex),
                    ..Vertexuse::default()
                })
                .unwrap();
            let eu = b
                .add_edgeuse_record(crate::topology::Edgeuse {
                    edge: Some(e),
                    owner: crate::topology::EdgeuseOwner::Shell(None),
                    vertexuse: Some(vu),
                    orientation,
                    ..crate::topology::Edgeuse::default()
                })
                .unwrap();
            b.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(eu));
            b.vertex_mut(vertex).unwrap().vertexuses.push(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
        }
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &|_| crate::geom::object::ObjectRef {
                key: crate::geom::attribute::ObjectKey(1),
                type_code: 16016,
            },
        };
        for (p, vertex) in [
            (f64::NAN, None),
            (f64::INFINITY, Some(v1)),
            (f64::NEG_INFINITY, Some(v0)),
        ] {
            b.set_editing_enabled(true);
            let result = make_vertex_split_edge(&mut k, &mut b, e, p, &mut env, &|_, kind| {
                crate::geom::object::ObjectRef {
                    key: crate::geom::attribute::ObjectKey(999),
                    type_code: kind,
                }
            })
            .unwrap();
            assert_eq!(
                (result.split, result.edges, result.vertex),
                (false, None, vertex)
            );
            b.set_editing_enabled(false);
            let disabled = make_vertex_split_edge(&mut k, &mut b, e, p, &mut env, &|_, kind| {
                crate::geom::object::ObjectRef {
                    key: crate::geom::attribute::ObjectKey(999),
                    type_code: kind,
                }
            })
            .unwrap();
            assert!(!disabled.split);
            assert_eq!((disabled.edges, disabled.vertex), (None, None));
        }
        assert!(!k.context.doing_boolean());
        k.context.set_doing_boolean(true);
        for p in [f64::MAX, -f64::MAX] {
            b.set_editing_enabled(true);
            let outside = make_vertex_split_edge(&mut k, &mut b, e, p, &mut env, &|_, kind| {
                crate::geom::object::ObjectRef {
                    key: crate::geom::attribute::ObjectKey(999),
                    type_code: kind,
                }
            })
            .unwrap();
            assert_eq!(
                (outside.split, outside.edges, outside.vertex),
                (false, None, None)
            );
            assert!(k.context.doing_boolean());
        }
        k.context.set_doing_boolean(false);
        b.edge_mut(e).unwrap().curve = Some(Curve::from(crate::curve::line::Line::from_points(
            Point3::ZERO,
            Point3::new(1.0, 0.0, 0.0),
            3,
        )));
        b.set_editing_enabled(true);
        let result = make_vertex_split_edge(&mut k, &mut b, e, 0.5, &mut env, &|edge, kind| {
            crate::geom::object::ObjectRef {
                key: crate::geom::attribute::ObjectKey(999 + u64::from(edge.index())),
                type_code: kind,
            }
        });
        // With parts 1 and 2 wired, a wire split completes, its final B-rep ADD
        // notification included.
        let out = result.unwrap();
        assert!(out.split);
        let edges = out.edges.unwrap();
        assert!(edges.contains(&e));
        assert!(out.vertex.is_some());
        assert_eq!(b.edge_list().len(), 2);
        assert_eq!(b.vertex_list().len(), 3);
        assert!(!k.context.doing_boolean());
    }

    /// A UV line trim from `a` to `b`, taken forwards, with its ends along u.
    fn line_trim(a: (f64, f64), b: (f64, f64)) -> LoopTrim {
        LoopTrim {
            curve: crate::blend::fillet_section::certificate::NurbsCurve {
                p: 1,
                n: 2,
                u: vec![0.0, 0.0, 1.0, 1.0],
                pw: vec![a.0, a.1, 0.0, 1.0, b.0, b.1, 0.0, 1.0],
            },
            forwards: true,
            start: a.0,
            end: b.0,
        }
    }

    /// The outer loop of a one-turn helical strip on a cylinder of u period 1 (#14453):
    /// helix `(0, 0)` to `(1, 1)`, the generator up at the seam, written at its other copy
    /// `u = 0`, helix back to `(0, 0.2)` and down. Its u span is the whole turn, but lifted
    /// (the generator shifted by one period) it closes with winding 0 round the
    /// parallelogram `(0,0), (1,1), (1,1.2), (0,0.2)`, of area +0.2: the face on its left.
    fn helical_strip() -> Vec<LoopTrim> {
        vec![
            line_trim((0.0, 0.0), (1.0, 1.0)),
            line_trim((0.0, 1.0), (0.0, 1.2)),
            line_trim((1.0, 1.2), (0.0, 0.2)),
            line_trim((0.0, 0.2), (0.0, 0.0)),
        ]
    }

    #[test]
    fn a_helical_strip_lifts_to_a_disk() {
        let k = Kernel::default();
        assert!(
            lifted_loop_bounds_disk_on_left(&k, &helical_strip(), 0, (0.0, 1.0), true).unwrap()
        );
    }

    #[test]
    fn a_strip_run_clockwise_bounds_its_complement_and_gets_no_box() {
        // the same loop the other way round: area -0.2, the face is the rest of the
        // cylinder, which the loop's box does not hold
        let k = Kernel::default();
        let mut trims = helical_strip();
        trims.reverse();
        for t in &mut trims {
            t.forwards = false;
            core::mem::swap(&mut t.start, &mut t.end);
        }
        assert!(!lifted_loop_bounds_disk_on_left(&k, &trims, 0, (0.0, 1.0), true).unwrap());
    }

    #[test]
    fn a_band_winding_once_gets_no_box() {
        // a seamless band's circle, u 0 to 1 back to its start: winding 1
        let k = Kernel::default();
        let band = [line_trim((0.0, 0.0), (1.0, 0.0))];
        assert!(!lifted_loop_bounds_disk_on_left(&k, &band, 0, (0.0, 1.0), true).unwrap());
        // on a surface not closed in u its unshifted closing joint is a whole period
        let band = [line_trim((0.0, 0.0), (1.0, 0.0))];
        assert!(!lifted_loop_bounds_disk_on_left(&k, &band, 0, (0.0, 1.0), false).unwrap());
    }

    #[test]
    fn gaps_of_half_a_period_get_no_box() {
        // a counter-clockwise loop whose two joints leave 0.3 each in u: 0.6 of the
        // period, past the half where rounding to whole periods is certain
        let k = Kernel::default();
        let gapped = [
            line_trim((0.0, 0.0), (0.2, 0.0)),
            line_trim((0.5, 0.0), (0.5, 1.0)),
            line_trim((0.2, 1.0), (0.0, 1.0)),
            line_trim((0.0, 1.0), (0.0, 0.0)),
        ];
        assert!(!lifted_loop_bounds_disk_on_left(&k, &gapped, 0, (0.0, 1.0), true).unwrap());
        // with one joint of 0.3 (under half) it passes
        let one_gap = [
            line_trim((0.0, 0.0), (0.2, 0.0)),
            line_trim((0.5, 0.0), (0.5, 1.0)),
            line_trim((0.5, 1.0), (0.0, 1.0)),
            line_trim((0.0, 1.0), (0.0, 0.0)),
        ];
        assert!(lifted_loop_bounds_disk_on_left(&k, &one_gap, 0, (0.0, 1.0), true).unwrap());
    }

    #[test]
    fn a_band_with_its_seam_lifts_to_a_rectangle_along_v() {
        // swept along v (axis 1, `swap_uv`): bottom circle v 0 to 1 at u = 0, the seam
        // across, top circle back, the seam's other copy back: winding 0, area +1
        let k = Kernel::default();
        let along_v = |a: (f64, f64), b: (f64, f64)| {
            let mut t = line_trim(a, b);
            t.start = a.1;
            t.end = b.1;
            t
        };
        let band = [
            along_v((1.0, 0.0), (1.0, 1.0)),
            along_v((1.0, 0.0), (0.0, 0.0)),
            along_v((0.0, 1.0), (0.0, 0.0)),
            along_v((0.0, 0.0), (1.0, 0.0)),
        ];
        assert!(lifted_loop_bounds_disk_on_left(&k, &band, 1, (0.0, 1.0), true).unwrap());
    }

    #[test]
    fn a_band_winding_once_with_area_gets_no_box_by_its_winding() {
        // a seamless band's bottom circle in two trims dipping in v, u 0 to 1: winding 1.
        // Closed straight back from (1, 0) to (0, 0) it has area +0.05, so only the
        // winding test refuses it (dropping that test makes this fail: the step's mutation)
        let k = Kernel::default();
        let band = [
            line_trim((0.0, 0.0), (0.5, -0.1)),
            line_trim((0.5, -0.1), (1.0, 0.0)),
        ];
        assert!(!lifted_loop_bounds_disk_on_left(&k, &band, 0, (0.0, 1.0), true).unwrap());
    }

    /// The side face of the primitive `b` on a cone kind (a cone or cylinder), its outer
    /// loop's UV trims made as `ComputeLoopOrientation` makes them, and its box from
    /// [`new_face_outer_box`] (the face standing for both faces of a split).
    fn side_face_box(k: &Kernel, b: &mut Brep) -> crate::geom::extent3d::Extent3d {
        use crate::surface::surface::SurfaceKind;
        let side = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let outer = crate::topology::face::p2::outer_loops(b, side).unwrap();
        assert_eq!(outer.len(), 1);
        let orientation =
            crate::topology::face::p3::compute_loop_orientation(k, b, side, outer[0], None, false)
                .unwrap();
        assert_eq!(orientation, OrientType::Same);
        new_face_outer_box(k, b, side, side, false)
            .unwrap()
            .expect("the side face's outer loop lifts to a disk")
    }

    /// Asserts that `bx` holds the frustum's end circles and its mid-height circle (at 360
    /// points each) and is grown once, not twice: it lies within `[-r_max, r_max]^2 x [0, h]`
    /// grown by twice the largest edge or vertex tolerance `t` of `b`. The box is the union of
    /// the edges' curve boxes and the vertices' points, each grown by its own tolerance (at
    /// most `t`), so it reaches `t` past the frustum plus the curve boxes' rounding, a few
    /// ulps of the coordinates (measured: 1 ulp past 4 on the drum, 3 past 3 on the cone),
    /// which the second `t` (1e-5 here, ~10^10 ulps) holds; a box grown twice reaches `2t`
    /// plus that rounding and fails.
    fn holds_frustum(b: &Brep, bx: &crate::geom::extent3d::Extent3d, rs: (f64, f64), h: f64) {
        let mut slack = 0.0_f64;
        for &e in b.edge_list() {
            slack = slack.max(b.edge(e).unwrap().tolerance);
        }
        for &v in b.vertex_list() {
            slack = slack.max(b.vertex(v).unwrap().tolerance);
        }
        let r_max = rs.0.max(rs.1);
        for i in 0..360 {
            let a = f64::from(i).to_radians();
            for (r, z) in [(rs.0, 0.0), (0.5 * (rs.0 + rs.1), 0.5 * h), (rs.1, h)] {
                let p = Point3::new(r * det::cos(a), r * det::sin(a), z);
                assert!(bx.contains_point(p, 0.0), "{p:?} outside {bx:?}");
            }
        }
        assert!(slack > 0.0, "the primitive's edges carry a tolerance");
        let (lo, hi, g) = (bx.min(), bx.max(), 2.0 * slack);
        assert!(
            lo.x >= -r_max - g && lo.y >= -r_max - g && lo.z >= -g,
            "{bx:?}"
        );
        assert!(
            hi.x <= r_max + g && hi.y <= r_max + g && hi.z <= h + g,
            "{bx:?}"
        );
    }

    #[test]
    fn a_cone_side_face_gets_the_box_of_its_frustum() {
        // radius 2 at z 0 to radius 1 at z 3: the side lies in [-2, 2]^2 x [0, 3], and its
        // circles and mid-height circle (radius 1.5) lie in the box
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cone(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            1.0,
            3.0,
        )
        .unwrap();
        let bx = side_face_box(&k, &mut b);
        holds_frustum(&b, &bx, (2.0, 1.0), 3.0);
    }

    #[test]
    fn a_cylinder_side_face_gets_the_box_of_its_drum() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            4.0,
            7.5,
        )
        .unwrap();
        let bx = side_face_box(&k, &mut b);
        holds_frustum(&b, &bx, (4.0, 4.0), 7.5);
    }

    #[test]
    fn a_cone_whose_nurb_sweep_is_not_its_turn_gets_no_box() {
        // the cone of the frustum test, its own STEP sweep moved to [90, 450] degrees: still
        // 360 long (a full turn), but its NURB sweep converts to [0, 360], so that interval is
        // not shown to be one period, and the face gets no box (it had one before)
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cone(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            1.0,
            3.0,
        )
        .unwrap();
        let _ = side_face_box(&k, &mut b);
        let side = b
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let surface = b.face_mut(side).unwrap().surface.as_mut().unwrap();
        let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let SurfaceKind::Cone(cone) = surface.kind_mut() else {
            panic!("the side is a cone");
        };
        assert!(nurb_sweep_is_the_turn(&k, cone, &dom).unwrap());
        let turn = cone.rev.anal_uv_domain.u_interval();
        assert_eq!((turn.min(), turn.max()), (0.0, 360.0));
        let mut moved = cone.rev.anal_uv_domain;
        moved.set_u_min(90.0).unwrap();
        moved.set_u_max(450.0).unwrap();
        cone.rev.anal_uv_domain = moved;
        assert!(!nurb_sweep_is_the_turn(&k, cone, &dom).unwrap());
        assert!(new_face_outer_box(&k, &b, side, side, false)
            .unwrap()
            .is_none());
    }

    /// A face the caller gives without face uses is the caller's input, not a kernel
    /// defect, and is refused before any record is made (review of #21110).
    #[test]
    fn a_vertex_loop_on_a_face_without_face_uses_is_invalid_input() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        b.set_editing_enabled(true);
        let shell = b.shells().ids().next().unwrap();
        let face = b
            .add_face_record(crate::topology::Face::new(shell))
            .unwrap();
        let counts = |b: &Brep| {
            [
                b.loops().len(),
                b.loopuses().len(),
                b.vertices().len(),
                b.vertexuses().len(),
            ]
        };
        let before = counts(&b);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let e = make_vertex_loop(&mut b, face, Point3::ZERO, OrientType::Opposite, &mut env)
            .unwrap_err();
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::FaceWithoutUses)
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.operation(), OP);
        assert_eq!(counts(&b), before);
    }

    /// A near-end split inside `BSplineCurve::trim`'s `EFF_ZERO` floor (`t = 5e-13`)
    /// collapses cleanly onto the existing start vertex; a split above `EFF_ZERO` where
    /// the 3D distance exceeds vertex tolerance (`t = 5e-11`, 3D dist `0.005`, inside 2D
    /// `BSplineCurve::trim`'s `100 * EFF_ZERO` band) splits the 3D edge cleanly at
    /// `(0.005, 0, 0)` and drops its UV trim curves rather than leaving an untrimmed UV
    /// segment; and a split above `100 * EFF_ZERO` (`t = 5e-9`, 3D dist `0.5`) splits both
    /// the 3D edge and its UV trim curves cleanly at `(0.5, 0, 0)`.
    #[test]
    fn split_near_end_respects_bspline_trim_snap_floor() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::topology::edgeuse::p1::{self as eu1, UvTrimCurveArg};

        let make_box_with_steep_bottom_edge = |k: &mut Kernel| -> (Brep, EdgeId, VertexId) {
            let mut b =
                crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
                    .unwrap();
            b.set_editing_enabled(true);
            // Find the edge from (0, 0, 0) to (10, 0, 0).
            let edge_id = b
                .edges()
                .ids()
                .find(|&e| {
                    let sv = edge::start_vertex(&b, e).unwrap().unwrap();
                    let ev = edge::other_vertex(&b, e, Some(sv)).unwrap().unwrap();
                    let sp = b.vertex(sv).unwrap().point;
                    let ep = b.vertex(ev).unwrap().point;
                    sp.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9
                        && ep.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9
                })
                .unwrap();
            let start_vtx = edge::start_vertex(&b, edge_id).unwrap().unwrap();
            // Degree-1 B-spline with x = [0, 1, 10] and knots [0, 0, 1e-8, 1, 1].
            let nl3 = NlCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(1.0, 0.0, 0.0, 1.0),
                    CPoint::new(10.0, 0.0, 0.0, 1.0),
                ],
                1,
                vec![0.0, 0.0, 1e-8, 1.0, 1.0],
            )
            .unwrap();
            let crv3 = Curve::from(BSplineCurve::from_nurb(nl3, 3, false));
            b.edge_mut(edge_id).unwrap().curve = Some(crv3);
            b.edge_mut(edge_id).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
            b.vertex_mut(start_vtx).unwrap().tolerance = 1e-5;
            // Attach matching UV trim curves on all edgeuses so the UV split path executes.
            let eus = b.edge(edge_id).unwrap().edgeuses.clone();
            for eu in eus {
                let Some(f) = eu1::face(&b, eu).unwrap() else {
                    continue;
                };
                let surf = b.face(f).unwrap().surface.as_ref().unwrap().clone();
                let dom = crate::topology::face::p2::uv_domain(&b, f).unwrap();
                let drop = |p: Point3| {
                    surf.drop_point::<crate::surface::surface::p4::NoObject>(
                        k,
                        p,
                        &dom,
                        &crate::surface::surface::p5::DropPointOptions::default(),
                    )
                    .unwrap()
                    .result_uv
                };
                let uv0 = drop(Point3::new(0.0, 0.0, 0.0));
                let uv1 = drop(Point3::new(1.0, 0.0, 0.0));
                let uv2 = drop(Point3::new(10.0, 0.0, 0.0));
                let nl2 = NlCurve::new(
                    vec![
                        CPoint::new(uv0.x, uv0.y, 0.0, 1.0),
                        CPoint::new(uv1.x, uv1.y, 0.0, 1.0),
                        CPoint::new(uv2.x, uv2.y, 0.0, 1.0),
                    ],
                    1,
                    vec![0.0, 0.0, 1e-8, 1.0, 1.0],
                )
                .unwrap();
                let crv2 = Curve::from(BSplineCurve::from_nurb(nl2, 2, false));
                eu1::set_uv_trim_curve(
                    &mut b,
                    eu,
                    UvTrimCurveArg::New(Box::new(crv2)),
                    0.0,
                    true,
                    None,
                )
                .unwrap();
            }
            (b, edge_id, start_vtx)
        };

        let curve_ref = |e: EdgeId, kind: i64| crate::geom::object::ObjectRef {
            type_code: kind,
            key: crate::geom::attribute::ObjectKey(u64::from(e.index())),
        };

        // 1) Split at t = 5e-13 (inside BSplineCurve::trim's 1e-12 scaled_zero floor):
        // collapses cleanly onto the existing start vertex without producing a half-trimmed edge.
        let mut k = Kernel::default();
        let (mut b, edge_id, start_vtx) = make_box_with_steep_bottom_edge(&mut k);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let out =
            make_vertex_split_edge(&mut k, &mut b, edge_id, 5e-13, &mut env, &curve_ref).unwrap();
        assert!(!out.split);
        assert_eq!(out.edges, None);
        assert_eq!(out.vertex, Some(start_vtx));

        // 2) Split at t = 5e-11 (above 1e-12 3D floor, inside 2D 1e-10 UV trim band,
        // 3D dist = 0.005 >> tol): splits the 3D edge cleanly at (0.005, 0, 0) and drops
        // the old UV trim curves so no mismatched half-trimmed UV curve remains.
        let (mut b, edge_id, _start_vtx) = make_box_with_steep_bottom_edge(&mut k);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let out =
            make_vertex_split_edge(&mut k, &mut b, edge_id, 5e-11, &mut env, &curve_ref).unwrap();
        assert!(out.split, "split at t = 5e-11 should succeed");
        let split_edges = out
            .edges
            .expect("split at t = 5e-11 should return two edges");
        let split_vtx = out
            .vertex
            .expect("split at t = 5e-11 should create a new vertex");
        let split_pt = b.vertex(split_vtx).unwrap().point;
        assert!(
            split_pt.distance(Point3::new(0.005, 0.0, 0.0)) < 1e-9,
            "{split_pt:?}"
        );
        for e in split_edges {
            for &eu in &b.edge(e).unwrap().edgeuses {
                let (uv, _) = eu1::uv_trim_curve(&b, eu).unwrap();
                assert!(
                    uv.is_none(),
                    "UV trim curve on {e:?} should be dropped when split is inside 2D snap band"
                );
            }
        }

        // 3) Split at t = 5e-9 (above 1e-10 band, below EFF_ZERO_PARAM = 1e-8, 3D dist = 0.5):
        // splits cleanly and every resulting UV trim curve ends at the split point (0.5, 0, 0).
        let (mut b, edge_id, _start_vtx) = make_box_with_steep_bottom_edge(&mut k);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let out =
            make_vertex_split_edge(&mut k, &mut b, edge_id, 5e-9, &mut env, &curve_ref).unwrap();
        assert!(out.split, "split at t = 5e-9 should succeed");
        let split_edges = out
            .edges
            .expect("split at t = 5e-9 should return two edges");
        let split_vtx = out
            .vertex
            .expect("split at t = 5e-9 should create a new vertex");
        let split_pt = b.vertex(split_vtx).unwrap().point;
        assert!(
            split_pt.distance(Point3::new(0.5, 0.0, 0.0)) < 1e-9,
            "{split_pt:?}"
        );
        for e in split_edges {
            for &eu in &b.edge(e).unwrap().edgeuses {
                let Some(f) = eu1::face(&b, eu).unwrap() else {
                    continue;
                };
                let (Some(uv), _) = eu1::uv_trim_curve(&b, eu).unwrap() else {
                    continue;
                };
                let surf = b.face(f).unwrap().surface.as_ref().unwrap();
                let ivl = uv.natural_interval();
                let lo = uv.evaluate_point(&k, ivl.min()).unwrap();
                let hi = uv.evaluate_point(&k, ivl.max()).unwrap();
                let p_lo = surf
                    .evaluate_point(&k, crate::Point2::new(lo.x, lo.y))
                    .unwrap();
                let p_hi = surf
                    .evaluate_point(&k, crate::Point2::new(hi.x, hi.y))
                    .unwrap();
                let touches_split =
                    p_lo.distance(split_pt) < 1e-6 || p_hi.distance(split_pt) < 1e-6;
                assert!(
                    touches_split,
                    "UV trim curve on {e:?} missed split point {split_pt:?}: ends {p_lo:?}, {p_hi:?}"
                );
            }
        }
    }

    /// [`split_lands`] answers where [`make_vertex_split_edge`] puts a cut, by the split's own
    /// near-end test: a box's line from (0, 0, 0) to (10, 0, 0) whose end vertices carry a
    /// tolerance of 1e-3 (far above the edge's and the body's), cut inside and at multiples of
    /// that tolerance from each end. The line's 2- and 10-sample lengths are its length, so a
    /// cut less than the tolerance along it from an end falls on that end (by arc length: the
    /// parameter gap is at least 2.5e-5, far outside the parameter band), and one at 1.01
    /// tolerances or more splits; the query, on the body as it is, and the split, each on a
    /// fresh body, always agree.
    #[test]
    fn split_lands_answers_where_the_split_puts_a_cut() {
        let tol = 1e-3;
        let fresh = |k: &mut Kernel| -> (Brep, EdgeId, VertexId, VertexId) {
            let mut b =
                crate::primitive::api_primitives::create_box(k, Point3::ZERO, 10.0, 10.0, 10.0)
                    .unwrap();
            b.set_editing_enabled(true);
            let e = b
                .edges()
                .ids()
                .find(|&e| {
                    let sv = edge::start_vertex(&b, e).unwrap().unwrap();
                    let ev = edge::other_vertex(&b, e, Some(sv)).unwrap().unwrap();
                    let sp = b.vertex(sv).unwrap().point;
                    let ep = b.vertex(ev).unwrap().point;
                    sp.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9
                        && ep.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9
                })
                .unwrap();
            let s = edge::start_vertex(&b, e).unwrap().unwrap();
            let z = edge::other_vertex(&b, e, Some(s)).unwrap().unwrap();
            for v in [s, z] {
                b.vertex_mut(v).unwrap().tolerance = tol;
            }
            (b, e, s, z)
        };
        let curve_ref = |e: EdgeId, kind: i64| crate::geom::object::ObjectRef {
            type_code: kind,
            key: crate::geom::attribute::ObjectKey(u64::from(e.index())),
        };
        let mut k = Kernel::default();
        let (b, e, s, z) = fresh(&mut k);
        let ivl = b.edge(e).unwrap().interval;
        // the line is straight: its parameter per unit of length
        let per = (ivl.max() - ivl.min()) / 10.0;
        let mut cuts = vec![(ivl.min() + 5.0 * per, SplitLands::Inside)];
        for (f, near) in [
            (0.25, true),
            (0.5, true),
            (0.99, true),
            (1.01, false),
            (2.0, false),
        ] {
            let d = f * tol * per;
            let (start, end) = if near {
                (SplitLands::AtStart(s), SplitLands::AtEnd(z))
            } else {
                (SplitLands::Inside, SplitLands::Inside)
            };
            cuts.extend([(ivl.min() + d, start), (ivl.max() - d, end)]);
        }
        for (t, want) in cuts {
            assert_eq!(split_lands(&k, &b, e, t).unwrap(), want, "{t}");
            let (mut c, ce, cs, cz) = fresh(&mut k);
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attributes = crate::geom::attribute::AttributeStore::default();
            let mut env = edge::NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &crate::topology::loopuse::notify_ref,
            };
            let out = make_vertex_split_edge(&mut k, &mut c, ce, t, &mut env, &curve_ref).unwrap();
            match want {
                SplitLands::Inside => assert!(out.split, "{t}"),
                SplitLands::AtStart(_) => assert_eq!((out.split, out.vertex), (false, Some(cs))),
                SplitLands::AtEnd(_) => assert_eq!((out.split, out.vertex), (false, Some(cz))),
            }
        }
    }

    /// A `CrvOnSurf` edge trims its underlying 2D curve with the 2D `100 * scaled_zero`
    /// end-knot snap band. Near-end splits inside that band (`t = 5e-11`) must collapse
    /// cleanly onto the existing end vertex for both primary edgeuse orientations (`Same`
    /// and `Opposite`) so the edge never splits with a mismatched half-trimmed curve.
    #[test]
    fn split_near_end_on_crv_on_surf_preserves_boundary_for_both_orientations() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;

        let curve_ref = |e: EdgeId, kind: i64| crate::geom::object::ObjectRef {
            type_code: kind,
            key: crate::geom::attribute::ObjectKey(u64::from(e.index())),
        };

        for flip_primary in [false, true] {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                10.0,
                10.0,
                10.0,
            )
            .unwrap();
            b.set_editing_enabled(true);
            let edge_id = b
                .edges()
                .ids()
                .find(|&e| {
                    let sv = edge::start_vertex(&b, e).unwrap().unwrap();
                    let ev = edge::other_vertex(&b, e, Some(sv)).unwrap().unwrap();
                    let sp = b.vertex(sv).unwrap().point;
                    let ep = b.vertex(ev).unwrap().point;
                    sp.distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9
                        && ep.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9
                })
                .unwrap();
            let primary = edge::primary_edgeuse(&b, edge_id).unwrap().unwrap();
            let face_id = crate::topology::edgeuse::p1::face(&b, primary)
                .unwrap()
                .unwrap();
            let surf = b
                .face(face_id)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .clone_for_evaluation()
                .unwrap();
            let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
            let drop = |p: Point3| {
                surf.drop_point::<crate::surface::surface::p4::NoObject>(
                    &k,
                    p,
                    &dom,
                    &crate::surface::surface::p5::DropPointOptions::default(),
                )
                .unwrap()
                .result_uv
            };
            let uv0 = drop(Point3::new(0.0, 0.0, 0.0));
            let uv1 = drop(Point3::new(1.0, 0.0, 0.0));
            let uv2 = drop(Point3::new(10.0, 0.0, 0.0));
            let nl2 = NlCurve::new(
                vec![
                    CPoint::new(uv0.x, uv0.y, 0.0, 1.0),
                    CPoint::new(uv1.x, uv1.y, 0.0, 1.0),
                    CPoint::new(uv2.x, uv2.y, 0.0, 1.0),
                ],
                1,
                vec![0.0, 0.0, 1e-8, 1.0, 1.0],
            )
            .unwrap();
            let cos = CrvOnSurf::new(
                &k,
                Curve::from(BSplineCurve::from_nurb(nl2, 2, false)),
                surf,
                Some(dom),
                0,
            )
            .unwrap();
            b.edge_mut(edge_id).unwrap().curve = Some(Curve::from(cos));
            b.edge_mut(edge_id).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
            if flip_primary {
                let eu_orient = b.edgeuse(primary).unwrap().orientation;
                b.edgeuse_mut(primary).unwrap().orientation = match eu_orient {
                    OrientType::Same => OrientType::Opposite,
                    OrientType::Opposite => OrientType::Same,
                    OrientType::Unknown => OrientType::Unknown,
                };
            }
            let expected_start = edge::start_vertex(&b, edge_id).unwrap().unwrap();
            let expected_end = edge::end_vertex(&b, edge_id).unwrap().unwrap();

            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attributes = crate::geom::attribute::AttributeStore::default();
            let mut env = edge::NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &crate::topology::loopuse::notify_ref,
            };
            let out = make_vertex_split_edge(&mut k, &mut b, edge_id, 5e-11, &mut env, &curve_ref)
                .unwrap();
            assert!(!out.split, "flip_primary={flip_primary}: expected collapse");
            assert_eq!(out.edges, None);
            assert_eq!(out.vertex, Some(expected_start));
            let out_end =
                make_vertex_split_edge(&mut k, &mut b, edge_id, 1.0 - 5e-11, &mut env, &curve_ref)
                    .unwrap();
            assert!(
                !out_end.split,
                "flip_primary={flip_primary}: expected end collapse"
            );
            assert_eq!(out_end.edges, None);
            assert_eq!(out_end.vertex, Some(expected_end));
        }
    }

    #[test]
    fn incremental_sync_face_cache_matches_full_sync() {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| -> Vec<Curve> {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            pts.windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
                .collect()
        };
        // Outer square + 4 inner holes + 1 nested island inside hole (x in [2,12], y in [2,12])
        // exercises make_vertex_loop, MergedLoops, SplitFace (swapped & unswapped), and
        // redistribute_inner_loops moving inner loops across faces.
        let mut curves = rect(0.0, 0.0, 40.0, 40.0);
        curves.extend(rect(2.0, 2.0, 12.0, 12.0));
        curves.extend(rect(4.0, 4.0, 8.0, 8.0));
        curves.extend(rect(20.0, 2.0, 28.0, 10.0));
        curves.extend(rect(2.0, 20.0, 10.0, 28.0));
        curves.extend(rect(20.0, 20.0, 28.0, 28.0));
        let mut b = create_planar_faces(&mut k, &curves).unwrap();

        // Also split the outer perforated face with a chord between two holes so
        // redistribute_inner_loops actively moves holes to the new face.
        let plate_face = b
            .face_list()
            .iter()
            .copied()
            .max_by_key(|&f| b.face(f).unwrap().loops.len())
            .unwrap();
        b.set_editing_enabled(true);
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        // Add a fresh vertex loop + 3-edge triangle inside the plate face to hit both
        // make_vertex_loop and make_edge_in_face incremental paths directly.
        let (l0, v0) = make_vertex_loop(
            &mut b,
            plate_face,
            Point3::new(32.0, 32.0, 0.0),
            OrientType::Opposite,
            &mut env,
        )
        .unwrap();
        let _ = l0;
        let (_l1, v1) = make_vertex_loop(
            &mut b,
            plate_face,
            Point3::new(36.0, 32.0, 0.0),
            OrientType::Opposite,
            &mut env,
        )
        .unwrap();
        let (_l2, v2) = make_vertex_loop(
            &mut b,
            plate_face,
            Point3::new(34.0, 36.0, 0.0),
            OrientType::Opposite,
            &mut env,
        )
        .unwrap();
        for (a, z, p0, p1) in [
            (
                v0,
                v1,
                Point3::new(32.0, 32.0, 0.0),
                Point3::new(36.0, 32.0, 0.0),
            ),
            (
                v1,
                v2,
                Point3::new(36.0, 32.0, 0.0),
                Point3::new(34.0, 36.0, 0.0),
            ),
            (
                v2,
                v0,
                Point3::new(34.0, 36.0, 0.0),
                Point3::new(32.0, 32.0, 0.0),
            ),
        ] {
            let seg = Curve::from(create_line_segment(p0, p1).unwrap());
            let ivl = seg.natural_interval();
            let mut made = crate::topology::brep::p5::EdgeInFace::default();
            crate::topology::brep::p5::make_edge_in_face(
                &mut k,
                &mut b,
                true,
                Some(plate_face),
                Some(a),
                Some(z),
                seg,
                None::<crate::nurbs::b_spline_curve::BSplineCurve>,
                ivl,
                OrientType::Same,
                1e-5,
                &mut made,
                Some(&mut env),
            )
            .unwrap();
        }

        let snapshot = |b: &Brep| {
            let faces: Vec<(FaceId, Vec<LoopId>)> = b
                .face_list()
                .iter()
                .map(|&f| (f, b.face(f).unwrap().loops.clone()))
                .collect();
            let loops: Vec<(LoopId, FaceId, Vec<crate::topology::LoopEdge>)> = b
                .loops()
                .iter()
                .map(|(id, lp)| (id, lp.face, lp.edges.clone()))
                .collect();
            (faces, loops)
        };
        let incremental = snapshot(&b);
        let all_faces = b.face_list().to_vec();
        for f in all_faces {
            sync_face_cache(&mut b, f).unwrap();
        }
        let full = snapshot(&b);
        assert_eq!(incremental, full);

        // Verify shell sibling_links ring matches the shell's faceuse list.
        for (_, sh) in b.shells().iter() {
            if let crate::topology::shell::ShellMembers::Faceuses(list) = &sh.members {
                for (i, &fu) in list.iter().enumerate() {
                    let expected_next = list.get((i + 1) % list.len()).copied();
                    let expected_prev = list
                        .get(if i == 0 { list.len() - 1 } else { i - 1 })
                        .copied();
                    assert_eq!(
                        b.faceuse(fu).unwrap().sibling_links,
                        Some((expected_next, expected_prev))
                    );
                }
            }
        }

        // Splitting a boundary edge invalidates the stamp tracker so the next
        // make_vertex_loop falls back to full sync_face_cache and repairs Loop.edges.
        let target_f = b.face_list()[0];
        let target_l = b.face(target_f).unwrap().loops[0];
        let boundary_e = b.loop_(target_l).unwrap().edges[0].edge;
        let split_t = b.edge(boundary_e).unwrap().interval.mid();
        let curve_ref = |e: EdgeId, kind: i64| crate::geom::object::ObjectRef {
            type_code: kind,
            key: crate::geom::attribute::ObjectKey(u64::from(e.index())),
        };
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut env = edge::NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &crate::topology::loopuse::notify_ref,
        };
        let split_out =
            make_vertex_split_edge(&mut k, &mut b, boundary_e, split_t, &mut env, &curve_ref)
                .unwrap();
        assert!(split_out.split);
        let [_, new_edge] = split_out.edges.unwrap();
        assert!(!b.is_face_cache_synced(target_f));
        let _ = make_vertex_loop(
            &mut b,
            target_f,
            Point3::new(0.25, 0.25, 0.0),
            OrientType::Opposite,
            &mut env,
        )
        .unwrap();
        assert!(b.is_face_cache_synced(target_f));
        let after_split = snapshot(&b);
        assert!(
            b.loop_(target_l)
                .unwrap()
                .edges
                .iter()
                .any(|le| le.edge == new_edge),
            "expected split edge in repaired Loop.edges cache"
        );
        sync_face_cache(&mut b, target_f).unwrap();
        assert_eq!(after_split, snapshot(&b));
    }
}
