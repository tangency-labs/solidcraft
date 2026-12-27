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
//!
//! Not in the fork (solidcraft#32440): `solid_where_hollow`, points that every correct shell
//! hollows, tried against the regions an inset keeps.

use std::collections::{BTreeMap, BTreeSet};

use super::consumed::plane;
use super::p1::{solve_original_brep_point, OriginalKeys};
use crate::error::offset::OffsetFailure;
use crate::error::{ignored, EntityRef, Failure, Result, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::{live_owned_surface_global_point_solve, PointClassType};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::api_queries::{
    closest_to_members, closest_to_points, face_classify_uv, face_normal_at_point,
    face_normal_at_uv, face_parameters_at_point, Probe,
};
use crate::query::brep::{evaluate_surface_normal, BrepClassifier};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep_cache::BrepCache;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::{p2 as face, p4 as face4};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, EdgeuseId, FaceId, RegionId, VertexId};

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
        for f in bp1::faces(body, None)? {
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
        for e in bp1::edges(body, None)? {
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
    for region in bp1::regions(result, None)? {
        if Some(region) == infinite || kept.is_some_and(|k| !k.contains(&region)) {
            continue;
        }
        for shell in result.region(region)?.get_shells(None, |_, _| Ok(false))? {
            for fu in result.shell(shell)?.get_faceuses()? {
                bounding.extend(result.faceuse(fu)?.face);
            }
        }
    }
    let left: Vec<FaceId> = bp1::faces(result, None)?
        .into_iter()
        .filter(|f| !bounding.contains(f))
        .collect();
    if left.is_empty() {
        return Ok(false);
    }
    let corners = Corners::of(body, open)?;
    let walls: Vec<FaceId> = bp1::faces(body, None)?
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
/// solves (`SmTemporaryChangeValue`) and restored after. Where the kernel keeps such regions
/// ([`Kernel::open_ahead`]), a body's face in `open`, one the shell leaves open, is not counted
/// ahead; a region kept for that is noted there.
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
    let (behind, ahead, open_ahead) = status?;
    // (not the fork's, solidcraft#36836) a face the shell leaves open has no wall: the cavity
    // runs up to it, so it can lie the wall ahead of the cavity's floor
    let cavity = behind > 0 && ahead == 0 && (open_ahead == 0 || kernel.open_ahead.kept());
    if cavity && open_ahead > 0 {
        kernel.open_ahead.note();
    }
    Ok(cavity)
}

/// The counts of the region's faces with the body's face `wall` behind them and ahead
/// of them (`lBehind`, `lAhead`), those with only one of `open` ahead apart.
fn count_behind_ahead(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    result: &mut Brep,
    region: RegionId,
    wall: f64,
    open: &[FaceId],
) -> Result<(usize, usize, usize)> {
    let hit = 10.0 * body.tolerance();
    let mut behind = 0_usize;
    let mut ahead = 0_usize;
    let mut open_ahead = 0_usize;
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
            let is_ahead = on_body(kernel, body, cache, ahead_at, hit)?;
            if is_behind {
                behind += 1;
            }
            if is_ahead && on_one_of(kernel, body, open, ahead_at, hit)? {
                open_ahead += 1;
            } else if is_ahead {
                ahead += 1;
            }
        }
    }
    Ok((behind, ahead, open_ahead))
}

/// (not upstream, solidcraft#32440) The grid each wall gives points from in
/// [`solid_where_hollow`]: `GRID` by `GRID` points over the face's UV box, of which those inside
/// the face are taken.
const GRID: u32 = 3;

/// (not upstream, solidcraft#32440) The most walls that give points in [`solid_where_hollow`],
/// spread evenly over the walls: each point is solved against every wall, so the work stays
/// linear in the walls.
const SAMPLED_WALLS: usize = 32;

/// (not upstream, solidcraft#32440) How many times the largest tolerance at stake a point of
/// [`solid_where_hollow`] keeps clear of every correct cavity's boundary: the factor the offset
/// takes already to call two points one (`count_behind_ahead`'s `hit`,
/// `merge::leaves_doubled_edge`), so that a face within its tolerance of the exact one, an
/// edge's gap and a solve's slack together stay well inside it.
const CLEAR: f64 = 10.0;

/// (not upstream, solidcraft#37404) The grid each open face gives points from in
/// [`points_under_openings`].
const OPEN_GRID: u32 = 9;

/// (not upstream, solidcraft#37404) How far, in walls, the points of [`points_under_openings`] lie
/// from the edges of an open face.
const FROM_EDGE: [f64; 5] = [1.0, 1.02, 1.08, 1.25, 1.6];

/// (not upstream, solidcraft#37404) How far, in walls, the points of [`points_under_openings`] lie
/// under their face: just under it, and clear of a boundary there made loosely.
const UNDER: [f64; 2] = [0.002, 0.25];

/// (not upstream, solidcraft#36836) Where [`points_along_rounds`] takes its points across a face's
/// UV box, each way.
const ALONG_ROUND: [f64; 11] = [
    0.02, 0.04, 0.08, 0.15, 0.3, 0.5, 0.7, 0.85, 0.92, 0.96, 0.98,
];

const OP_SOLID: &str = "offset::offset_executive::cavity::solid_where_hollow";

/// (not upstream, solidcraft#32440) A point that `cavity`, the regions an inset of `body` by
/// `wall` keeps with the faces `open` left open, leaves solid though every correct shell
/// hollows it: a pocket of the cavity lost by a merge that still closed a sound body.
///
/// Why a hit is never a correct cavity's: a correct shell's material lies within `wall` of a
/// wall (a face of `body` not in `open`), or, where two walls meet at a concave edge or vertex,
/// in the mitre the cavity's sharp corner leaves there beyond the arc a ball would roll. A
/// point in such a mitre has its nearest point on each of the two walls on that edge or vertex,
/// so the two nearest points are one, and between two planes it lies less than `wall` behind
/// both. A point of `body` farther than `wall` from every wall, that is in no such mitre, is
/// therefore hollow in every correct shell. The points kept here pass both rules by a margin of [`CLEAR`] times the largest
/// tolerance at stake (`fit`, to which the offsets are made, and the tolerances of both bodies),
/// and they count only where the classification puts them in material of `body` and in a void
/// region of `cavity`, never on a boundary. A correct cavity has none, so it is never refused;
/// the sampling only limits what is found.
///
/// The second rule is asked of two walls that meet along a concave edge ([`concave_pairs`]) and of
/// no others (solidcraft#36213). A mitre is left only there, and a point in one has its nearest
/// points on that edge's own two walls at one place, so that pair drops it whatever walls stand
/// around. Two walls that go on smoothly or meet along a convex edge leave none, yet their nearest
/// points fall together as well: a ball's zone a few hundredths wide lies between the two pieces of
/// a round, and dropped every point of the body.
///
/// The points: each wall (at most [`SAMPLED_WALLS`], spread evenly) gives its internal point and
/// the points of a [`GRID`] by [`GRID`] grid over its UV box that classify inside it, each
/// stepped `wall` and two margins into `body` along the face's normal. Every wall's nearest
/// point to each is solved on the exact trimmed face (`closest_to_points`), and a point within
/// `wall` and a margin of a wall, or whose nearest points on two walls lie within a margin of
/// each other in what can be a mitre, is dropped. The queries run on a copy of `body`, so the
/// trims they make lazily stay off the input.
///
/// `tried`, where the caller knows the places to look at, takes the place of the points of the
/// walls; they pass the same rules.
///
/// # Errors
///
/// Those of the copy, the topology queries and the cancel token. A face query, normal, solve
/// or classification that fails drops its point.
pub(super) fn solid_where_hollow(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    fit: f64,
    cavity: &Brep,
    tried: Option<Vec<Point3>>,
) -> Result<Option<Point3>> {
    solid_point(kernel, body, open, wall, fit, cavity, tried, true)
}

/// [`solid_where_hollow`] of the points `tried` without its second look: beside a round's end the
/// hollow can be a wedge a few hundredths wide, and [`in_sharp_corner`] takes a point in one for a
/// point in the corner at the far end of the wall next to the round. For
/// [`points_along_rounds`], which lie the wall behind a round and in no corner of it.
///
/// # Errors
///
/// Those of [`solid_where_hollow`].
pub(super) fn solid_along_rounds(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    fit: f64,
    cavity: &Brep,
    tried: Vec<Point3>,
) -> Result<Option<Point3>> {
    solid_point(kernel, body, open, wall, fit, cavity, Some(tried), false)
}

/// [`solid_where_hollow`], with its second look at a point (`twice`) or without.
#[allow(clippy::too_many_arguments)]
fn solid_point(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    fit: f64,
    cavity: &Brep,
    tried: Option<Vec<Point3>>,
    twice: bool,
) -> Result<Option<Point3>> {
    let mut body = body.clone_standing_for_self()?;
    let margin = CLEAR
        * fit
            .max(largest_tolerance(&body)?)
            .max(largest_tolerance(cavity)?);
    let Some(hollowed) = hollowed_points(kernel, &mut body, open, wall, margin, tried)? else {
        return Ok(None);
    };
    // copies the second look at a point runs on, as the classifiers hold these
    let mut asked = body.clone_standing_for_self()?;
    let mut apart_from_cavity: Option<Brep> = None;
    let mut in_body = BrepClassifier::of_brep(&body);
    let mut in_cavity = BrepClassifier::of_brep(cavity);
    let body_zone = brep_zone_tol_3d(kernel, &body, SmallTopoType::NormalSize);
    let cavity_zone = brep_zone_tol_3d(kernel, cavity, SmallTopoType::NormalSize);
    for &p in &hollowed.points {
        kernel.check_cancelled(OP_SOLID)?;
        if material_at(kernel, &mut in_cavity, cavity_zone, p)? == Some(false)
            && material_at(kernel, &mut in_body, body_zone, p)? == Some(true)
        {
            if !twice {
                return Ok(Some(p));
            }
            let copy = match apart_from_cavity.as_mut() {
                Some(copy) => copy,
                None => apart_from_cavity.insert(cavity.clone_standing_for_self()?),
            };
            let explained = beside_nearest(kernel, copy, p, margin)? == Some(true)
                || hollowed.in_sharp_corner(kernel, &mut asked, p)?;
            if !explained {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// (not upstream, solidcraft#37404) Whether `p` lies on the material side of the face of `b`
/// nearest to it: `None` where its nearest point is on an edge or cannot be read, or where the
/// nearest faces disagree.
///
/// It is asked beside the classification, whose rays run along the axes: one that grazes a long
/// curved wall can come out on the wrong side of it.
fn beside_nearest(
    kernel: &mut Kernel,
    b: &mut Brep,
    p: Point3,
    within: f64,
) -> Result<Option<bool>> {
    let mut near = Vec::new();
    for f in bp1::faces(b, None)? {
        kernel.check_cancelled(OP_SOLID)?;
        near.extend(nearest(kernel, b, f, p)?.map(|(distance, foot)| (f, distance, foot)));
    }
    let least = near.iter().map(|n| n.1).fold(f64::INFINITY, f64::min);
    let mut inside = None;
    for (f, distance, foot) in near.into_iter().filter(|n| n.1 <= least + within) {
        let Some((uv, normal)) = normal_at(kernel, b, f, foot, within)? else {
            return Ok(None);
        };
        if ignored(face_classify_uv(kernel, b, f, uv))? != Some(PointClassType::Face) {
            return Ok(None);
        }
        let depth = (foot - p).dot(normal);
        // the nearest point of a face away from its edges lies along its normal
        if depth.abs() < 0.5 * distance {
            return Ok(None);
        }
        let here = depth > 0.0;
        if inside.is_some_and(|there| there != here) {
            return Ok(None);
        }
        inside = Some(here);
    }
    Ok(inside)
}

/// The distance from `p` to face `f` of `b` as it is trimmed, and its nearest point there; `None`
/// where the solve fails.
fn nearest(
    kernel: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    p: Point3,
) -> Result<Option<(f64, Point3)>> {
    let id = BrepId::from_index(0);
    let found = ignored(closest_to_points(kernel, b, id, &[f], &[p]))?.unwrap_or_default();
    for one in found {
        if let Some(near) = ignored(one)? {
            return Ok(Some((near.distance, near.on_members)));
        }
    }
    Ok(None)
}

/// The parameters of `foot`, a point of face `f` of `b` to `within`, and the normal out of the
/// body there; `None` where either cannot be read.
///
/// The normal is the surface's as it evaluates, not the enclosed one of [`face_normal_at_uv`]:
/// that has none on the knot lines of an offset surface, and the walls of a cavity in a curved
/// body are such surfaces.
fn normal_at(
    kernel: &Kernel,
    b: &mut Brep,
    f: FaceId,
    foot: Point3,
    within: f64,
) -> Result<Option<(Point2, Vec3)>> {
    let Some(uv) = ignored(face_parameters_at_point(kernel, b, f, foot, within))?.flatten() else {
        return Ok(None);
    };
    let Some(out) = face::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let sign = match b.faceuse(out)?.orientation {
        OrientType::Same => 1.0,
        OrientType::Opposite => -1.0,
        OrientType::Unknown => return Ok(None),
    };
    let found = ignored(evaluate_surface_normal(
        kernel,
        b.face(f)?.surface.as_ref(),
        uv,
    ))?;
    let Some(normal) = found.map(Vec3::unitize).transpose().ok().flatten() else {
        return Ok(None);
    };
    Ok(Some((uv, normal * sign)))
}

/// The edges the walls share with the faces `open`, each with its wall and that wall's use of it
/// on the outer side of `body`.
fn open_rims(
    body: &Brep,
    walls: &[FaceId],
    open: &[FaceId],
) -> Result<Vec<(FaceId, EdgeId, EdgeuseId)>> {
    let mut rims = Vec::new();
    for e in bp1::edges(body, None)? {
        let mut opens = false;
        let mut uses = Vec::new();
        for u in edge::edgeuses(body, e, None, None)? {
            let (Some(f), on) = (eu::face(body, u)?, eu::faceuse(body, u)?) else {
                continue;
            };
            opens |= open.contains(&f);
            if walls.contains(&f) && on.is_some() && on == face::outer_faceuse(body, f)? {
                uses.push((f, e, u));
            }
        }
        if opens {
            rims.extend(uses);
        }
    }
    Ok(rims)
}

/// Whether `p` lies past the edge `e` of a wall, which uses it as `u`: `foot`, the wall's nearest
/// point to `p`, is on the edge, and at an end of the edge `p` lies on the side of it the wall is
/// not on.
fn past_edge(
    kernel: &mut Kernel,
    body: &mut Brep,
    (e, u): (EdgeId, EdgeuseId),
    foot: Point3,
    p: Point3,
    within: f64,
) -> Result<bool> {
    let id = BrepId::from_index(0);
    let probe = Probe::Point(foot);
    let on = ignored(closest_to_members(kernel, body, id, &[], &[e], probe))?;
    if on.is_none_or(|on| on.distance > within) {
        return Ok(false);
    }
    let span = edge::interval(body, e)?;
    for part in [0.0, 1.0] {
        let t = span.evaluate(part);
        let options = BinormalOptions::default();
        let Some(end) = ignored(evaluate_binormal(kernel, body, u, t, false, &options))? else {
            continue;
        };
        if end.point.distance(foot) <= within {
            return Ok((p - foot).dot(end.binormal) < 0.0);
        }
    }
    Ok(true)
}

/// (not upstream, solidcraft#37404) Whether a correct shell of `body` can leave `p` solid though
/// it lies farther than `wall` from every one of `walls`. The offset of a wall runs on past the
/// wall's edges, so there are two such places:
///
/// - where two walls of `pairs` meet at a concave edge, all that lies less than `wall` behind
///   both of them. Where they cross at a small angle this corner reaches many walls past the edge,
///   and the edge can end before it does: then only one of the two nearest points is on both;
/// - past the edge of a wall with an open face, one of `rims`, all that lies less than `wall`
///   behind the wall, up to the open face.
///
/// How far `p` lies behind a wall is read along the normal at the wall's nearest point. A curved
/// wall bends away from that plane, so there what the depth lacks of the distance must fit in
/// once more. A wall whose normal cannot be read counts as one `p` is not deep behind, and where a
/// nearest point cannot be solved, nothing is said against the shell.
#[allow(clippy::too_many_arguments)]
fn in_sharp_corner(
    kernel: &mut Kernel,
    body: &mut Brep,
    walls: &[FaceId],
    rims: &[(FaceId, EdgeId, EdgeuseId)],
    pairs: &[(FaceId, FaceId)],
    p: Point3,
    wall: f64,
    margin: f64,
) -> Result<bool> {
    let clear = wall + margin;
    // the walls `p` is not a full wall behind, their nearest points, and whether `p` lies in
    // front of their plane
    let mut shallow: Vec<(FaceId, Point3, bool)> = Vec::new();
    for &f in walls {
        kernel.check_cancelled(OP_SOLID)?;
        let Some((distance, foot)) = nearest(kernel, body, f, p)? else {
            return Ok(true);
        };
        let flat = plane_normal(kernel, body, f)?;
        let normal = match flat {
            Some(normal) => Some(normal),
            None => normal_at(kernel, body, f, foot, margin)?.map(|(_, normal)| normal),
        };
        let depth = normal.map(|n| (foot - p).dot(n));
        let deep = depth.is_some_and(|depth| {
            depth >= clear && (flat.is_some() || 2.0 * depth >= clear + distance)
        });
        if deep {
            continue;
        }
        let in_front = flat.is_some() && depth.is_some_and(|depth| depth <= 0.0);
        if !in_front {
            for &(_, e, u) in rims.iter().filter(|rim| rim.0 == f) {
                if past_edge(kernel, body, (e, u), foot, p, margin)? {
                    return Ok(true);
                }
            }
        }
        for &(g, other, before) in &shallow {
            if !pairs.contains(&(f, g)) || in_front && before {
                continue;
            }
            for (on, point) in [(g, foot), (f, other)] {
                if nearest(kernel, body, on, point)?.is_some_and(|(gap, _)| gap <= margin) {
                    return Ok(true);
                }
            }
        }
        shallow.push((f, foot, in_front));
    }
    Ok(false)
}

/// What [`hollowed_points`] finds, with what the second look at a point needs.
struct Hollowed {
    /// The faces of the body that are not left open.
    walls: Vec<FaceId>,
    /// Their edges with the open faces ([`open_rims`]).
    rims: Vec<(FaceId, EdgeId, EdgeuseId)>,
    /// Those of them that can leave a mitre ([`concave_pairs`]).
    pairs: Vec<(FaceId, FaceId)>,
    wall: f64,
    margin: f64,
    points: Vec<Point3>,
}

impl Hollowed {
    /// [`in_sharp_corner`] of `body`, the body the points were taken from or a copy of it.
    fn in_sharp_corner(&self, kernel: &mut Kernel, body: &mut Brep, p: Point3) -> Result<bool> {
        let (walls, rims, pairs) = (&self.walls, &self.rims, &self.pairs);
        in_sharp_corner(kernel, body, walls, rims, pairs, p, self.wall, self.margin)
    }
}

/// Those of `tried`, or of the points of the walls ([`stepped_points`]), that every correct shell of
/// `body` by `wall` with the faces `open` left open hollows, by `margin` ([`solid_where_hollow`]).
/// `None` for a wall or margin that is no length.
fn hollowed_points(
    kernel: &mut Kernel,
    body: &mut Brep,
    open: &[FaceId],
    wall: f64,
    margin: f64,
    tried: Option<Vec<Point3>>,
) -> Result<Option<Hollowed>> {
    if !(wall.is_finite() && wall > 0.0 && margin.is_finite()) {
        return Ok(None);
    }
    let walls: Vec<FaceId> = bp1::faces(body, None)?
        .into_iter()
        .filter(|f| !open.contains(f))
        .collect();
    let points = match tried {
        Some(points) => points,
        None => stepped_points(kernel, body, &walls, wall + 2.0 * margin)?,
    };
    let pairs = concave_pairs(kernel, body, &walls)?;
    let clear = wall + margin;
    let points = clear_of_walls(kernel, body, &walls, &pairs, points, clear, margin)?;
    let rims = open_rims(body, &walls, open)?;
    Ok(Some(Hollowed {
        walls,
        rims,
        pairs,
        wall,
        margin,
        points,
    }))
}

/// (not upstream, solidcraft#38713) Whether the inward shell `made` of `body` by `wall` (> 0, the
/// faces `open` left open) left a part of its hollow solid: one of the points
/// [`solid_where_hollow`] tries is in its material, and the second look made there agrees. Asked of a
/// shell itself, once its cavity is gone.
///
/// # Errors
///
/// Those of [`solid_where_hollow`].
pub(super) fn left_solid(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    made: &Brep,
) -> Result<bool> {
    let mut body = body.clone_standing_for_self()?;
    let margin = CLEAR * largest_tolerance(&body)?.max(largest_tolerance(made)?);
    let Some(hollowed) = hollowed_points(kernel, &mut body, open, wall, margin, None)? else {
        return Ok(false);
    };
    let mut asked: Option<Brep> = None;
    let mut in_made = BrepClassifier::of_brep(made);
    let zone = brep_zone_tol_3d(kernel, made, SmallTopoType::NormalSize);
    for &p in &hollowed.points {
        kernel.check_cancelled(OP_SOLID)?;
        if material_at(kernel, &mut in_made, zone, p)? != Some(true) {
            continue;
        }
        let copy = match asked.as_mut() {
            Some(copy) => copy,
            None => asked.insert(made.clone_standing_for_self()?),
        };
        let explained = beside_nearest(kernel, copy, p, margin)? == Some(false)
            || hollowed.in_sharp_corner(kernel, &mut body, p)?;
        if !explained {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The largest of `b`'s tolerance and its faces', edges' and vertices'.
fn largest_tolerance(b: &Brep) -> Result<f64> {
    let mut most = b.tolerance();
    for f in bp1::faces(b, None)? {
        most = most.max(b.face(f)?.tolerance);
    }
    for e in bp1::edges(b, None)? {
        most = most.max(b.edge(e)?.tolerance);
    }
    for v in bp1::vertices(b, None)? {
        most = most.max(b.vertex(v)?.tolerance);
    }
    Ok(most)
}

/// The points of [`solid_where_hollow`]: from each of at most [`SAMPLED_WALLS`] of `walls`,
/// its internal point and its grid's points inside it, each `step` into `body` along the
/// face's normal there.
fn stepped_points(
    kernel: &Kernel,
    body: &mut Brep,
    walls: &[FaceId],
    step: f64,
) -> Result<Vec<Point3>> {
    // every `stride`-th wall, `stride` the least that leaves at most `SAMPLED_WALLS` of them
    let extra = usize::from(
        walls
            .len()
            .checked_rem(SAMPLED_WALLS)
            .is_some_and(|rest| rest > 0),
    );
    let stride = walls
        .len()
        .checked_div(SAMPLED_WALLS)
        .map_or(1, |whole| whole.saturating_add(extra))
        .max(1);
    let mut points = Vec::new();
    for (_, &f) in walls
        .iter()
        .enumerate()
        .filter(|(i, _)| i.checked_rem(stride) == Some(0))
    {
        kernel.check_cancelled(OP_SOLID)?;
        let Some(out) = face::outer_faceuse(body, f)? else {
            continue;
        };
        let domain = body.face(f)?.uv_domain;
        let (lo, hi) = (domain.min(), domain.max());
        let at = |a: f64, b: f64, k: u32| a + (b - a) * f64::from(k) / f64::from(GRID + 1);
        let mut uvs = Vec::new();
        if let Some(inner) = ignored(face::calculate_an_internal_point(kernel, body, f))? {
            let within = face::tolerance(body, f)?.max(body.tolerance());
            uvs.extend(
                ignored(face_parameters_at_point(kernel, body, f, inner, within))?.flatten(),
            );
        }
        for i in 1..=GRID {
            for j in 1..=GRID {
                let uv = Point2::new(at(lo.x, hi.x, i), at(lo.y, hi.y, j));
                if ignored(face_classify_uv(kernel, body, f, uv))? == Some(PointClassType::Face) {
                    uvs.push(uv);
                }
            }
        }
        for uv in uvs {
            let Some(normal) = ignored(face_normal_at_uv(kernel, body, f, uv, out))? else {
                continue;
            };
            let Some(surface) = body.face(f)?.surface.as_ref() else {
                continue;
            };
            if let Some(on) = ignored(surface.evaluate_point(kernel, uv))? {
                points.push(on - normal.value * step);
            }
        }
    }
    Ok(points)
}

/// (not upstream, solidcraft#37404) Points of `body` just under the faces `open`, for
/// [`solid_where_hollow`]: every correct shell hollows those that lie clear of the walls. A hole
/// whose wall just reaches an opening parts the hollow there into pockets, and one in the corner
/// between that wall and a side can be too small for the walls' own points to meet.
///
/// They are the points of an [`OPEN_GRID`] by [`OPEN_GRID`] grid over each open face, and, from
/// three places on each of its edges, those [`FROM_EDGE`] walls in from it. At most
/// [`SAMPLED_WALLS`] faces and as many edges of each give points.
///
/// # Errors
///
/// Those of the copy, the topology queries and the cancel token; a point whose evaluation fails
/// is left out.
pub(super) fn points_under_openings(
    kernel: &Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Vec<Point3>> {
    let mut body = body.clone_standing_for_self()?;
    let margin = CLEAR * largest_tolerance(&body)?;
    let depths = UNDER.map(|share| (share * wall).max(4.0 * margin));
    let mut points = Vec::new();
    for &f in open.iter().take(SAMPLED_WALLS) {
        kernel.check_cancelled(OP_SOLID)?;
        let Some(out) = face::outer_faceuse(&body, f)? else {
            continue;
        };
        let domain = body.face(f)?.uv_domain;
        let (lo, hi) = (domain.min(), domain.max());
        let at = |a: f64, b: f64, k: u32| a + (b - a) * f64::from(k) / f64::from(OPEN_GRID + 1);
        let mut uvs = Vec::new();
        for i in 1..=OPEN_GRID {
            for j in 1..=OPEN_GRID {
                uvs.push(Point2::new(at(lo.x, hi.x, i), at(lo.y, hi.y, j)));
            }
        }
        // a point of each edge at three places, with the way the edge runs there
        let mut on_edges = Vec::new();
        for e in face_edges(&body, f)?.into_iter().take(SAMPLED_WALLS) {
            let Some(curve) = edge::curve(&body, e)? else {
                continue;
            };
            let along = edge::interval(&body, e)?;
            for share in [0.25, 0.5, 0.75] {
                let ends = (
                    ignored(curve.evaluate_point(kernel, along.evaluate(share - 0.01)))?,
                    ignored(curve.evaluate_point(kernel, along.evaluate(share + 0.01)))?,
                );
                if let (Some(before), Some(after)) = ends {
                    let way = after - before;
                    on_edges.push((before + way * 0.5, way));
                }
            }
        }
        for (on, way) in on_edges {
            let Some(uv) =
                ignored(face_parameters_at_point(kernel, &mut body, f, on, wall))?.flatten()
            else {
                continue;
            };
            let Some(normal) = ignored(face_normal_at_uv(kernel, &body, f, uv, out))? else {
                continue;
            };
            let Ok(across) = normal.value.cross(way).unitize() else {
                continue;
            };
            for step in FROM_EDGE {
                for side in [across, -across] {
                    let p = on + side * (step * wall + 2.0 * margin);
                    let uv = ignored(face_parameters_at_point(kernel, &mut body, f, p, wall))?;
                    uvs.extend(uv.flatten());
                }
            }
        }
        for uv in uvs {
            if ignored(face_classify_uv(kernel, &mut body, f, uv))? != Some(PointClassType::Face) {
                continue;
            }
            let Some(normal) = ignored(face_normal_at_uv(kernel, &body, f, uv, out))? else {
                continue;
            };
            let Some(surface) = body.face(f)?.surface.as_ref() else {
                continue;
            };
            if let Some(on) = ignored(surface.evaluate_point(kernel, uv))? {
                points.extend(depths.map(|down| on - normal.value * down));
            }
        }
    }
    Ok(points)
}

/// (not upstream, solidcraft#36836) Points of `body` a wall behind its curved walls, for
/// [`solid_where_hollow`], close together towards the edges of each. Where a round ends flush with
/// the inset of the face across, as it does under a wall of half the width, the hollow between the
/// two is a wedge that starts at nothing, and the points of [`stepped_points`] miss a narrow one.
/// `cavity` is the one they are tried against: its tolerance counts in how far a point has to be
/// clear of the walls, as `body`'s does.
///
/// # Errors
///
/// Those of the copy, the topology queries and the cancel token; a point whose evaluation fails
/// is left out.
pub(super) fn points_along_rounds(
    kernel: &Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    cavity: &Brep,
) -> Result<Vec<Point3>> {
    let mut body = body.clone_standing_for_self()?;
    let fit = largest_tolerance(&body)?.max(largest_tolerance(cavity)?);
    let step = wall + 2.0 * CLEAR * fit;
    let mut points = Vec::new();
    for f in bp1::faces(&body, None)? {
        kernel.check_cancelled(OP_SOLID)?;
        let flat = matches!(
            body.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        );
        let Some(out) = face::outer_faceuse(&body, f)?.filter(|_| !flat && !open.contains(&f))
        else {
            continue;
        };
        // the box of the face's edges, not of its surface: a round's surface can go all the way
        // about where the face is a quarter of it
        let mut on_edges = Vec::new();
        for e in face4::edges(&body, f, None, false, None)? {
            let Some(curve) = edge::curve(&body, e)? else {
                continue;
            };
            let along = edge::interval(&body, e)?;
            let near = edge::tolerance(&body, e)?.max(body.tolerance()) * CLEAR;
            for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let on = ignored(curve.evaluate_point(kernel, along.evaluate(share)))?;
                on_edges.extend(on.map(|p| (p, near)));
            }
        }
        let mut around: Option<Extent2d> = None;
        for (p, near) in on_edges {
            let uv = ignored(face_parameters_at_point(kernel, &mut body, f, p, near))?;
            if let Some(uv) = uv.flatten() {
                around
                    .get_or_insert_with(|| Extent2d::from_point(uv))
                    .add_point(uv);
            }
        }
        let whole = body.face(f)?.uv_domain;
        let domain = around.unwrap_or(whole);
        let (lo, hi) = (domain.min(), domain.max());
        for a in ALONG_ROUND {
            for b in ALONG_ROUND {
                let uv = Point2::new(lo.x + (hi.x - lo.x) * a, lo.y + (hi.y - lo.y) * b);
                if ignored(face_classify_uv(kernel, &mut body, f, uv))?
                    != Some(PointClassType::Face)
                {
                    continue;
                }
                let Some(normal) = ignored(face_normal_at_uv(kernel, &body, f, uv, out))? else {
                    continue;
                };
                let Some(surface) = body.face(f)?.surface.as_ref() else {
                    continue;
                };
                if let Some(on) = ignored(surface.evaluate_point(kernel, uv))? {
                    points.push(on - normal.value * step);
                }
            }
        }
    }
    Ok(points)
}

/// Where along an edge [`concave_pairs`] reads its two walls, as parts of its interval.
const ALONG: [f64; 5] = [0.05, 0.28, 0.5, 0.72, 0.95];

/// The sine of the turn at an edge up to which [`concave_pairs`] takes two walls as going on
/// smoothly, 0.1 degrees: the mitre there reaches less than 4e-7 of the wall past the arc.
const SMOOTH: f64 = 1.745e-3;

/// The pairs of `walls` that meet along an edge concave at one of its points [`ALONG`], or along
/// one that cannot be read there: at a concave edge each wall runs, from the edge, to the outer
/// side of the other.
fn concave_pairs(
    kernel: &Kernel,
    body: &mut Brep,
    walls: &[FaceId],
) -> Result<Vec<(FaceId, FaceId)>> {
    let mut pairs = Vec::new();
    for e in bp1::edges(body, None)? {
        kernel.check_cancelled(OP_SOLID)?;
        // the edge's uses on the outer sides of the walls
        let mut uses = Vec::new();
        for u in edge::edgeuses(body, e, None, None)? {
            let (Some(f), on) = (eu::face(body, u)?, eu::faceuse(body, u)?) else {
                continue;
            };
            if walls.contains(&f) && on.is_some() && on == face::outer_faceuse(body, f)? {
                uses.push((f, u));
            }
        }
        for (i, &(f, u)) in uses.iter().enumerate() {
            for &(g, w) in uses.iter().skip(i + 1) {
                if f != g && !pairs.contains(&(f, g)) && !no_mitre(kernel, body, e, u, w)? {
                    pairs.push((f, g));
                    pairs.push((g, f));
                }
            }
        }
    }
    Ok(pairs)
}

/// Whether the walls of `u` and `w`, uses of edge `e` on their outer sides, go on smoothly or
/// turn convexly at every point [`ALONG`] the edge. `false` where one cannot be read.
fn no_mitre(
    kernel: &Kernel,
    body: &mut Brep,
    e: EdgeId,
    u: EdgeuseId,
    w: EdgeuseId,
) -> Result<bool> {
    let span = edge::interval(body, e)?;
    for part in ALONG {
        let t = span.evaluate(part);
        let options = BinormalOptions::default();
        let (Some(a), Some(b)) = (
            ignored(evaluate_binormal(kernel, body, u, t, false, &options))?,
            ignored(evaluate_binormal(kernel, body, w, t, false, &options))?,
        ) else {
            return Ok(false);
        };
        let (over_b, over_a) = (a.binormal.dot(b.face_normal), b.binormal.dot(a.face_normal));
        let flat_or_convex = over_a <= SMOOTH && over_b <= SMOOTH;
        if !flat_or_convex {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `body` has a ball's zone between two pieces of a round: a face on a ball with one
/// loop of two edges, as a dip in a variable round's radius leaves (solidcraft#36213).
///
/// # Errors
///
/// Those of the topology queries.
pub(super) fn has_ball_zone(body: &Brep) -> Result<bool> {
    for f in bp1::faces(body, None)? {
        let on_ball = matches!(
            body.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::BallPatch(_))
        );
        if !on_ball {
            continue;
        }
        let Some(fu) = face::upward_faceuse(body, f)? else {
            continue;
        };
        if let &[lu] = body.faceuse(fu)?.loopuses.as_slice() {
            if eu::loopuse_edgeuses(body, lu)?.len() == 2 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A wall, its nearest point to a point, and how far behind the wall's plane that point lies, where
/// the wall is a plane.
type Foot = (FaceId, Point3, Option<f64>);

/// The normal of the planar face `f` of `body`, out of the body; `None` for another surface or
/// where it has none.
fn plane_normal(kernel: &Kernel, body: &Brep, f: FaceId) -> Result<Option<Vec3>> {
    let planar = matches!(
        body.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    );
    let Some(out) = face::outer_faceuse(body, f)?.filter(|_| planar) else {
        return Ok(None);
    };
    let uv = body.face(f)?.uv_domain.mid();
    Ok(ignored(face_normal_at_uv(kernel, body, f, uv, out))?.map(|n| n.value))
}

/// The `points` whose nearest point on every one of `walls` is at least `clear` away, and whose
/// nearest points on no two walls of `pairs` lie within `margin` of each other in what can be a
/// mitre: each wall's nearest point solved on the exact trimmed face. A point whose solve fails is
/// dropped.
///
/// Two walls whose nearest point is one, on their common edge, leave a mitre beyond the arc about
/// it. Between two planes the mitre ends on their offsets, so a point `clear` or more behind
/// either plane is past it and is kept: over a slot, most of the hollow has its nearest point on
/// an edge of the slot. A point behind neither plane has the edge's convex side to it, as past a
/// corner where two slots meet, and no mitre lies there: it is kept too.
fn clear_of_walls(
    kernel: &mut Kernel,
    body: &mut Brep,
    walls: &[FaceId],
    pairs: &[(FaceId, FaceId)],
    points: Vec<Point3>,
    clear: f64,
    margin: f64,
) -> Result<Vec<Point3>> {
    let id = BrepId::from_index(0);
    let mut tried: Vec<(Point3, Vec<Foot>)> = points.into_iter().map(|p| (p, Vec::new())).collect();
    for &g in walls {
        kernel.check_cancelled(OP_SOLID)?;
        let normal = plane_normal(kernel, body, g)?;
        let live: Vec<Point3> = tried.iter().map(|(p, _)| *p).collect();
        if live.is_empty() {
            break;
        }
        let found = ignored(closest_to_points(kernel, body, id, &[g], &live))?.unwrap_or_default();
        let mut kept = Vec::new();
        for ((p, mut feet), one) in tried.into_iter().zip(found) {
            let Some(near) = ignored(one)? else {
                continue;
            };
            let foot = near.on_members;
            let depth = normal.map(|n| (foot - p).dot(n));
            let apart = |&(f, other, other_depth): &Foot| {
                !pairs.contains(&(f, g))
                    || other.distance(foot) > margin
                    || depth
                        .zip(other_depth)
                        .is_some_and(|(a, b)| a.max(b) >= clear || a.max(b) <= 0.0)
            };
            if near.distance >= clear && feet.iter().all(apart) {
                feet.push((g, foot, depth));
                kept.push((p, feet));
            }
        }
        tried = kept;
    }
    Ok(tried.into_iter().map(|(p, _)| p).collect())
}

/// Whether `p` lies in a material region of the classifier's body: `None` on its boundary, in a
/// region the kernel is unsure of, or where the classification fails.
fn material_at(
    kernel: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    zone: f64,
    p: Point3,
) -> Result<Option<bool>> {
    let Some(pc) = ignored(classifier.point_3d_classify(kernel, p, zone, true))? else {
        return Ok(None);
    };
    let (PointClassType::Region, Some(EntityRef::Region(region))) = (pc.point_class(), pc.object())
    else {
        return Ok(None);
    };
    ignored(region_material(classifier.brep(), region))
}
