//! Which finite regions of an inset's merged offset are cavity (fork, not upstream).
//!
//! Upstream: none at the pinned commit; ported from the SMLib fork (tangency-labs/smlib@37af643,
//! "offset: an inset keeps the regions that are cavity, not every finite region",
//! `source/SMLib/src/SmOffsetExecutive.cpp`), WR-667.
//!
//! | Rust                        | Fork                  |
//! |-----------------------------|-----------------------|
//! | `is_cavity_region` (crate)  | `sm_IsCavityRegion`   |
//!
//! Deviations: `do_extended_offset` asks only when the merge left two or more finite
//! regions (with one there is nothing to select). The body's `BrepPointSolve` runs on
//! one point-solve cache of the body made by the caller (`p1`'s original-body solve, as
//! `RemoveExcessFaces` uses it);
//! a failed internal point, point solve or normal skips the face as the fork does, but an
//! unported dependency still propagates. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use super::consumed::plane;
use super::p1::{solve_original_brep_point, OriginalKeys};
use crate::error::offset::OffsetFailure;
use crate::error::{ignored, Failure, Result, SM_ERR_NULL_POINTER};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::live_owned_surface_global_point_solve;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::api_queries::face_normal_at_point;
use crate::topology::brep::p1 as brep;
use crate::topology::brep_cache::BrepCache;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::{p2 as face, p4 as face4};
use crate::topology::{edge, vertex, Brep, FaceId, RegionId, VertexId};

const OP: &str = "offset::offset_executive::cavity::is_cavity_region";

/// Whether the body's boundary lies within `hit` of `point` (`sOnBody`): the body's
/// nearest point (`BrepPointSolve`, minimize, a single answer, at the body's tolerance).
fn on_body(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    point: Point3,
    hit: f64,
) -> Result<bool> {
    let solutions = solve_original_brep_point(kernel, body, &cache.0, &cache.1, point)?;
    Ok(solutions
        .as_slice()
        .first()
        .is_some_and(|s| s.start.solution_value <= hit))
}

/// How far beside a face [`leaves_out_a_wall`] looks, in the body's tolerances: clear of the
/// zone in which a point reads as on the face's own inset.
const BESIDE: f64 = 250.0;

/// The planar walls (faces the shell does not leave open) that meet along the edges
/// and at the vertices of a body, by their unit normals into the material.
struct Corners {
    /// Each edge between two such walls, a straight one: its ends and the walls' normals.
    edges: Vec<([Point3; 2], [Vec3; 2])>,
    /// Each vertex where only such walls meet, and their normals.
    vertices: Vec<(Point3, Vec<Vec3>)>,
}

impl Corners {
    fn of(body: &Brep, open: &[FaceId]) -> Result<Self> {
        let mut edges = Vec::new();
        // a vertex that a face other than a planar wall reaches is `None`
        let mut around: BTreeMap<VertexId, Option<Vec<Vec3>>> = BTreeMap::new();
        for f in brep::faces(body, None)? {
            let inward = if open.contains(&f) {
                None
            } else {
                plane(body, f)?.map(|p| p.normal * -1.0)
            };
            for v in face4::vertices(body, f, None, false, None)? {
                let walls = around.entry(v).or_insert_with(|| Some(Vec::new()));
                match (inward, walls.as_mut()) {
                    (Some(n), Some(walls)) => walls.push(n),
                    _ => *walls = None,
                }
            }
        }
        for e in brep::edges(body, None)? {
            let mut inward = Vec::new();
            for f in edge::faces(body, e, None)? {
                if !open.contains(&f) {
                    inward.extend(plane(body, f)?.map(|p| p.normal * -1.0));
                }
            }
            // (two planes meet in a straight line)
            if let (&[a, b], &[Some(from), Some(to)]) =
                (inward.as_slice(), edge::vertices(body, e, None)?.as_slice())
            {
                let ends = [vertex::point(body, from)?, vertex::point(body, to)?];
                edges.push((ends, [a, b]));
            }
        }
        let mut vertices = Vec::new();
        for (v, walls) in around {
            if let Some(walls) = walls {
                vertices.push((vertex::point(body, v)?, walls));
            }
        }
        Ok(Self { edges, vertices })
    }

    /// Whether `point`, in the material, lies in the sharp corner that the insets by `wall` of
    /// the walls meeting at an edge or a vertex keep solid: nearer than `wall` to the plane of
    /// each, though it can be farther than that from the edge.
    fn keep_solid(&self, point: Point3, wall: f64) -> bool {
        let within = |from: Point3, walls: &[Vec3]| {
            walls.iter().all(|&n| {
                let depth = (point - from).dot(n);
                depth > 0.0 && depth < wall
            })
        };
        self.edges.iter().any(|([from, to], walls)| {
            let along = (point - *from).dot(*to - *from);
            (0.0..=(*to - *from).dot(*to - *from)).contains(&along) && within(*from, walls)
        }) || self.vertices.iter().any(|(at, walls)| within(*at, walls))
    }
}

/// Not the fork's (solidcraft#36836): whether the inset `result` of `body` by `wall` (> 0, the
/// faces `open` left open) has a wall of a cavity that bounds none of the regions `kept`
/// (`None`: of its finite regions): a pocket the merge did not close, whose faces would be
/// dropped and the pocket left solid.
///
/// The merge has cut every inset where it meets another, so a face of `result` is a wall of the
/// cavity as a whole or not at all. One that bounds no kept region is such a wall where a point
/// a hair beside it is in the cavity: no nearer than `wall` to the body, open faces aside, and in
/// no corner the mitred insets keep solid ([`Corners`]). Corners between curved walls are not
/// known here, so a piece in one counts as a wall: the answer is for a caller that can do
/// without the cavity.
///
/// # Errors
///
/// Those of the body's point-solve cache and solves, and of the topology and point-on-face
/// queries.
pub(super) fn leaves_out_a_wall(
    kernel: &mut Kernel,
    body: &mut Brep,
    open: &[FaceId],
    result: &mut Brep,
    kept: Option<&[RegionId]>,
    wall: f64,
) -> Result<bool> {
    let infinite = result.infinite_region();
    let mut bounding = BTreeSet::new();
    for region in brep::regions(result, None)? {
        if Some(region) == infinite || kept.is_some_and(|k| !k.contains(&region)) {
            continue;
        }
        for shell in result.region(region)?.get_shells(None, |_, _| Ok(false))? {
            for fu in result.shell(shell)?.get_faceuses()? {
                bounding.extend(result.faceuse(fu)?.face);
            }
        }
    }
    let left: Vec<FaceId> = brep::faces(result, None)?
        .into_iter()
        .filter(|f| !bounding.contains(f))
        .collect();
    if left.is_empty() {
        return Ok(false);
    }
    let corners = Corners::of(body, open)?;
    let walls: Vec<FaceId> = brep::faces(body, None)?
        .into_iter()
        .filter(|f| !open.contains(f))
        .collect();
    let cache = super::p1::make_original_brep_cache(kernel, body)?;
    let previous = body.editing_enabled();
    body.set_editing_enabled(false);
    let found = (|| {
        for f in left {
            kernel.check_cancelled(OP)?;
            // a face with no point or normal to test is taken as a wall
            let Some(point) = ignored(face::calculate_an_internal_point(kernel, result, f))? else {
                return Ok(true);
            };
            let Some(outer) = face::outer_faceuse(result, f)? else {
                return Ok(true);
            };
            let hit = 10.0 * result.tolerance();
            let normal = ignored(face_normal_at_point(kernel, result, f, point, hit, outer))?;
            let Some(normal) = normal.flatten() else {
                return Ok(true);
            };
            for side in [BESIDE, -BESIDE] {
                let beside = point + normal.value * (side * body.tolerance());
                if in_cavity(kernel, body, &cache, &corners, [open, &walls], beside, wall)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    })();
    body.set_editing_enabled(previous);
    found
}

/// Whether `point` is in the cavity that the sharp inset of `body` by `wall` leaves (see
/// [`leaves_out_a_wall`]); `faces` are the body's open ones and its walls.
fn in_cavity(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    corners: &Corners,
    [open, walls]: [&[FaceId]; 2],
    point: Point3,
    wall: f64,
) -> Result<bool> {
    let near = wall - 10.0 * body.tolerance();
    if on_body(kernel, body, cache, point, near)? {
        // nearer than the wall: to a wall, or only to an open face, which has none
        if !on_one_of(kernel, body, open, point, near)?
            || on_one_of(kernel, body, walls, point, near)?
        {
            return Ok(false);
        }
    }
    Ok(!corners.keep_solid(point, wall))
}

/// Whether `point` lies within `hit` of one of the body's faces `faces`.
fn on_one_of(
    kernel: &Kernel,
    body: &mut Brep,
    faces: &[FaceId],
    point: Point3,
    hit: f64,
) -> Result<bool> {
    for &f in faces {
        if crate::query::face::p1::point_on_face(kernel, body, f, point, hit)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `sm_IsCavityRegion` (fork): whether finite region `region` of the merged offset
/// `result` is cavity. A face of the cavity is the offset of a face of `body`, `wall`
/// from it, and the body's face lies behind it: from a point inside the face, `wall`
/// back along the normal of the face use that bounds the region (which points into it)
/// reaches the body's boundary. A region the merge closes where two faces' offsets cross
/// has no such face: its faces lie on the body's own faces, or with nothing `wall`
/// behind them, or with the body's face on the region's side.
///
/// `cache` is the body's point-solve cache; the body's editing is disabled for the
/// solves (`SmTemporaryChangeValue`) and restored after. A body's face in `open`, one the
/// shell leaves open, is not counted ahead.
///
/// # Errors
///
/// Those of the body's point solve (SER), a face's surface point solve and normal (SER),
/// and unported dependencies of the internal point.
pub(super) fn is_cavity_region(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    result: &mut Brep,
    region: RegionId,
    wall: f64,
    open: &[FaceId],
) -> Result<bool> {
    let previous = body.editing_enabled();
    body.set_editing_enabled(false);
    let status = count_behind_ahead(kernel, body, cache, result, region, wall, open);
    body.set_editing_enabled(previous);
    let (behind, ahead) = status?;
    Ok(behind > 0 && ahead == 0)
}

/// The counts of the region's faces with the body's face `wall` behind them and ahead
/// of them (`lBehind`, `lAhead`).
fn count_behind_ahead(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    result: &mut Brep,
    region: RegionId,
    wall: f64,
    open: &[FaceId],
) -> Result<(usize, usize)> {
    let hit = 10.0 * body.tolerance();
    let mut behind = 0_usize;
    let mut ahead = 0_usize;
    let shells = result.region(region)?.get_shells(None, |_, _| Ok(false))?;
    for shell in shells {
        let faceuses = result.shell(shell)?.get_faceuses()?;
        for fu in faceuses {
            let Some(f) = result.faceuse(fu)?.face else {
                continue;
            };
            // CalculateAnInternalPoint: a failure skips the face
            let Some(point) = ignored(face::calculate_an_internal_point(kernel, result, f))? else {
                continue;
            };
            let (surface, uv_domain) = {
                let face_data = result.face(f)?;
                let Some(surface) = face_data.surface.as_ref() else {
                    // (NER on GetSurface: the null pointer's status, kept)
                    return Err(Failure::new(
                        OP,
                        OffsetFailure::Defect {
                            why: "a face of the merged offset has no surface, though the \
                                  offset and the merge give every face they make one",
                        },
                    )
                    .with_status(SM_ERR_NULL_POINTER)
                    .into_error());
                };
                (surface.clone_for_evaluation()?, face_data.uv_domain)
            };
            let solutions = live_owned_surface_global_point_solve(
                kernel,
                &surface,
                result,
                f,
                &uv_domain,
                SolverOperation::Minimize,
                point,
                hit,
                SolutionRequested::Single,
            )?;
            let Some(first) = solutions.first() else {
                continue;
            };
            let uv = Point2::new(first.param(0)?, first.param(1)?);
            let normal = surface.evaluate_normal(kernel, uv, Side::Left, Side::Left)?;
            let Ok(mut normal) = normal.unitize() else {
                continue;
            };
            if eu::faceuse_orientation(result, fu)? != OrientType::Same {
                normal *= -1.0;
            }
            if on_body(kernel, body, cache, point, hit)? {
                // an open face's copy, or a face on the body's own
                continue;
            }
            let is_behind = on_body(kernel, body, cache, point - normal * wall, hit)?;
            let ahead_at = point + normal * wall;
            // (not the fork's, solidcraft#36836) a face the shell leaves open has no wall: the
            // cavity runs up to it, so it can lie the wall ahead of the cavity's floor
            let is_ahead = on_body(kernel, body, cache, ahead_at, hit)?
                && !on_one_of(kernel, body, open, ahead_at, hit)?;
            if is_behind {
                behind += 1;
            }
            if is_ahead {
                ahead += 1;
            }
        }
    }
    Ok((behind, ahead))
}
