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

use super::p1::{solve_original_brep_point, OriginalKeys};
use crate::error::offset::OffsetFailure;
use crate::error::{ignored, EntityRef, Failure, Result, SM_ERR_NULL_POINTER};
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
    closest_to_points, face_classify_uv, face_normal_at_uv, face_parameters_at_point,
};
use crate::query::brep::BrepClassifier;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep_cache::BrepCache;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p2 as face;
use crate::topology::{Brep, BrepId, EdgeId, EdgeuseId, FaceId, RegionId};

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

/// `sm_IsCavityRegion` (fork): whether finite region `region` of the merged offset
/// `result` is cavity. A face of the cavity is the offset of a face of `body`, `wall`
/// from it, and the body's face lies behind it: from a point inside the face, `wall`
/// back along the normal of the face use that bounds the region (which points into it)
/// reaches the body's boundary. A region the merge closes where two faces' offsets cross
/// has no such face: its faces lie on the body's own faces, or with nothing `wall`
/// behind them, or with the body's face on the region's side.
///
/// `cache` is the body's point-solve cache; the body's editing is disabled for the
/// solves (`SmTemporaryChangeValue`) and restored after.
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
) -> Result<bool> {
    let previous = body.editing_enabled();
    body.set_editing_enabled(false);
    let status = count_behind_ahead(kernel, body, cache, result, region, wall);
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
            let is_ahead = on_body(kernel, body, cache, point + normal * wall, hit)?;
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

/// (not upstream, solidcraft#32440) The grid each wall gives points from in
/// [`solid_where_hollow`]: `GRID` by `GRID` points over the face's UV box, of which those inside
/// the face are taken.
const GRID: u32 = 3;

/// (not upstream, solidcraft#32440) The most walls that give points in [`solid_where_hollow`] for
/// [`Asked::Suspect`], spread evenly over the walls: each point is solved against every wall, so
/// the work stays linear in the walls. For [`Asked::EveryShell`], about how many points found
/// solid are solved at a time.
const SAMPLED_WALLS: usize = 32;

/// (not upstream, solidcraft#32440) How many times the largest tolerance at stake a point of
/// [`solid_where_hollow`] keeps clear of every correct cavity's boundary: the factor the offset
/// takes already to call two points one (`count_behind_ahead`'s `hit`,
/// `merge::leaves_doubled_edge`), so that a face within its tolerance of the exact one, an
/// edge's gap and a solve's slack together stay well inside it.
const CLEAR: f64 = 10.0;

/// (not upstream, solidcraft#40635) The least margin a point of every shell keeps, as part of the
/// wall: a sliver of hollow thinner than that is not looked for, as a cavity in a thin feature is
/// not ([`crate::offset::wall_room::feature_wall_room`]).
const LEAST_HOLLOW: f64 = 1e-3;

const OP_SOLID: &str = "offset::offset_executive::cavity::solid_where_hollow";

/// (not upstream, solidcraft#32440) A point that `cavity`, the regions an inset of `body` by
/// `wall` keeps with the faces `open` left open, leaves solid though every correct shell
/// hollows it: a pocket of the cavity lost by a merge that still closed a sound body.
///
/// Why a hit is never a correct cavity's: a correct shell's material lies within `wall` of a
/// wall (a face of `body` not in `open`), or, where two walls meet at a concave edge or vertex,
/// in the mitre the cavity's sharp corner leaves there beyond the arc a ball would roll. A
/// point in such a mitre has its nearest point on each of the two walls on that edge or vertex,
/// so the two nearest points are one. A point of `body` farther than `wall` from every wall,
/// whose nearest points on two walls are never one, is therefore hollow in every correct
/// shell. The points kept here pass both rules by a margin of [`CLEAR`] times the largest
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
/// The points: each wall (or [`SAMPLED_WALLS`] of them, [`Asked`]) gives its internal point and
/// the points of a [`GRID`] by [`GRID`] grid over its UV box that classify inside it, each
/// stepped `wall` and two margins into `body` along the face's normal. The classifications come
/// first, since they cost the least: a right cavity leaves few points or none. Every wall's
/// nearest point to each of those is then solved on the exact trimmed face
/// (`closest_to_points`), and a point within `wall` and a margin of a wall, or whose nearest
/// points on two walls lie within a margin of each other, is dropped. The nearest points are
/// solved on a copy of `body`, so the trims they make lazily stay off the input.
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
    asked: Asked,
) -> Result<Option<Point3>> {
    let mut body = body.clone_standing_for_self()?;
    let walls: Vec<FaceId> = bp1::faces(&body, None)?
        .into_iter()
        .filter(|f| !open.contains(f))
        .collect();
    let every = asked == Asked::EveryShell;
    let least = if every { LEAST_HOLLOW * wall } else { 0.0 };
    let margin = least.max(
        CLEAR
            * fit
                .max(largest_tolerance(&body)?)
                .max(largest_tolerance(cavity)?),
    );
    if !(wall.is_finite() && wall > 0.0 && margin.is_finite()) {
        return Ok(None);
    }
    let clear = wall + margin;
    let most = if every { walls.len() } else { SAMPLED_WALLS };
    let mut sampled = stepped_points(kernel, &mut body, &walls, clear + margin, most)?.into_iter();
    let whole = if every {
        whole_walls(kernel, &body, &walls)?
    } else {
        Vec::new()
    };
    let others: Vec<FaceId> = (walls.iter().zip(&whole))
        .filter(|(_, whole)| whole.is_none())
        .map(|(&f, _)| f)
        .collect();
    let mut pairs = None;
    let cavity_zone = brep_zone_tol_3d(kernel, cavity, SmallTopoType::NormalSize);
    let body_zone = brep_zone_tol_3d(kernel, &body, SmallTopoType::NormalSize);
    // (its own copy: the nearest points below change `body`'s trims between the classifications)
    let home = body.clone_standing_for_self()?;
    let mut in_cavity = BrepClassifier::of_brep(cavity);
    let mut in_body = BrepClassifier::of_brep(&home);
    loop {
        // some points at a time: their nearest points cost the most, and a lost hollow has many
        let mut solid = Vec::new();
        while solid.len() < SAMPLED_WALLS {
            let Some(points) = sampled.next() else {
                break;
            };
            for p in points {
                kernel.check_cancelled(OP_SOLID)?;
                if !past_whole_walls(&whole, p, clear, margin) {
                    continue;
                }
                match material_at(kernel, &mut in_cavity, cavity_zone, p)? {
                    // this wall has its hollow
                    Some(true) if every => break,
                    Some(false)
                        if (!every
                            || solid_beside(kernel, &mut in_cavity, cavity_zone, p, margin)?)
                            && material_at(kernel, &mut in_body, body_zone, p)? == Some(true) =>
                    {
                        solid.push(p);
                    }
                    _ => {}
                }
            }
        }
        if solid.is_empty() {
            return Ok(None);
        }
        if pairs.is_none() {
            // (two whole surfaces leave no point in their mitre)
            let mut found = if every && others.is_empty() {
                Vec::new()
            } else {
                concave_pairs(kernel, &mut body, &walls)?
            };
            if every {
                found.retain(|(f, g)| others.contains(f) || others.contains(g));
            }
            pairs = Some(found);
        }
        let meet = pairs.as_deref().unwrap_or_default();
        let solid = past_other_walls(kernel, &mut body, &others, solid, clear, margin)?;
        let left = clear_of_walls(kernel, &mut body, &walls, meet, solid, clear, margin)?;
        if let Some(&p) = left.first() {
            return Ok(Some(p));
        }
    }
}

/// Which shells [`solid_where_hollow`] is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// Those of a construction known to lose a pocket: a point only the nearest points on the
    /// trimmed walls speak for counts.
    Suspect,
    /// (solidcraft#40635) Every shell: only a point that no wall can hold however far it runs on
    /// counts ([`past_whole_walls`], [`past_other_walls`]). Each wall gives its points, one after
    /// the other until one lies in the hollow: a classification costs more the more faces there
    /// are. So a hollow lost along a part of one wall is not found from that wall, but from the
    /// others around the lost hollow, each of which has none of its own; one lost where every wall
    /// around it has some hollow left elsewhere passes, if no point before that one lies in it.
    /// So does one so narrow beside the wall that some wall run on holds every point in it.
    EveryShell,
}

/// The whole surface a wall lies on, and 1 where its signed distance grows out of the body, -1
/// where it grows into it.
type WholeWall = (Implicit, f64);

/// Each of `walls` on a plane, cylinder, cone, sphere or torus as a [`WholeWall`]; `None` for
/// another surface, or where the side of the body cannot be read.
fn whole_walls(kernel: &Kernel, body: &Brep, walls: &[FaceId]) -> Result<Vec<Option<WholeWall>>> {
    let mut whole = Vec::new();
    for &f in walls {
        let mut found = None;
        let surface = body.face(f)?.surface.as_ref();
        if let Some((surface, support)) = surface.zip(surface.and_then(AnalyticSupport::of)) {
            let on = support.implicit();
            if let Some(out) = face::outer_faceuse(body, f)? {
                let domain = body.face(f)?.uv_domain;
                for (s, t) in [(0.5, 0.5), (0.3, 0.4), (0.7, 0.6)] {
                    let uv = domain.evaluate(s, t);
                    let normal = ignored(face_normal_at_uv(kernel, body, f, uv, out))?;
                    let at = ignored(surface.evaluate_point(kernel, uv))?;
                    if let Some((normal, at)) = normal.zip(at) {
                        let grows = growth(&on, at).dot(normal.value);
                        found = (grows != 0.0).then(|| (on, grows.signum()));
                        break;
                    }
                }
            }
        }
        whole.push(found);
    }
    Ok(whole)
}

/// A vector along which `on`'s signed distance grows at `at`, a point of it: read from its data,
/// since a step along the normal can pass the axis or the centre and come out on the other side.
fn growth(on: &Implicit, at: Point3) -> Vec3 {
    let from_axis = |origin: Vec3, axis: Vec3| {
        let v = at - origin;
        v - axis * v.dot(axis)
    };
    match *on {
        Implicit::Plane { normal, .. } => normal,
        Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        } => {
            let across = from_axis(origin, axis);
            across - axis * (tan_angle * across.length())
        }
        Implicit::Sphere { centre, .. } => at - centre,
        Implicit::Torus {
            centre,
            axis,
            major,
            ..
        } => {
            // from the tube's circle, times the distance from the axis
            let across = from_axis(centre, axis);
            (at - centre) * across.length() - across * major
        }
    }
}

/// (solidcraft#40635) Whether `p` lies in the layer behind none of the `whole` walls, each run on
/// without end: `clear` or more behind its surface, or `margin` or more in front of it.
///
/// A shell moves each wall in by its thickness and runs it on or cuts it where it meets the next
/// one. So whatever it leaves solid lies behind some wall's surface, less than the wall away: also
/// in the mitre of two walls at a concave edge, where the wall runs on past a leaning opening, and
/// between two bosses whose hollows no longer meet, places that are farther than the wall from
/// every wall as it is trimmed.
fn past_whole_walls(whole: &[Option<WholeWall>], p: Point3, clear: f64, margin: f64) -> bool {
    whole.iter().flatten().all(|(on, out)| {
        let behind = -out * on.signed_distance(p);
        behind >= clear || behind <= -margin
    })
}

/// Those of `points` that no wall of `walls`, surfaces with no whole form, can hold where it runs
/// on past its edges. How such a wall runs on is not known: a point is kept only where the wall's
/// nearest point to it is seen nearly along the normal there, on either side.
fn past_other_walls(
    kernel: &mut Kernel,
    body: &mut Brep,
    walls: &[FaceId],
    mut points: Vec<Point3>,
    clear: f64,
    margin: f64,
) -> Result<Vec<Point3>> {
    let id = BrepId::from_index(0);
    for &f in walls {
        kernel.check_cancelled(OP_SOLID)?;
        if points.is_empty() {
            break;
        }
        let Some(out) = face::outer_faceuse(body, f)? else {
            return Ok(Vec::new());
        };
        let found =
            ignored(closest_to_points(kernel, body, id, &[f], &points))?.unwrap_or_default();
        let mut kept = Vec::new();
        for (p, one) in points.into_iter().zip(found) {
            let Some(near) = ignored(one)? else {
                continue;
            };
            let foot = near.on_members;
            let uv = ignored(face_parameters_at_point(kernel, body, f, foot, margin))?.flatten();
            let normal = match uv {
                Some(uv) => ignored(face_normal_at_uv(kernel, body, f, uv, out))?,
                None => None,
            };
            let depth = normal.map(|n| (foot - p).dot(n.value).abs());
            if depth.is_some_and(|d| d >= clear && 2.0 * d >= clear + near.distance) {
                kept.push(p);
            }
        }
        points = kept;
    }
    Ok(points)
}

/// Whether the points half a `margin` to either side of `p` lie outside the hollow `in_cavity`
/// classifies, as `p` does: three points, so that no one ray that grazes a wall decides.
fn solid_beside(
    kernel: &Kernel,
    in_cavity: &mut BrepClassifier<'_, '_>,
    zone: f64,
    p: Point3,
    margin: f64,
) -> Result<bool> {
    let aside = Vec3::new(0.61, 0.47, 0.64) * (0.5 * margin);
    for q in [p + aside, p - aside] {
        if material_at(kernel, in_cavity, zone, q)? != Some(false) {
            return Ok(false);
        }
    }
    Ok(true)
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

/// The points of [`solid_where_hollow`], wall by wall: from each of at most `most` of `walls`,
/// its internal point and its grid's points inside it, each `step` into `body` along the
/// face's normal there.
fn stepped_points(
    kernel: &Kernel,
    body: &mut Brep,
    walls: &[FaceId],
    step: f64,
    most: usize,
) -> Result<Vec<Vec<Point3>>> {
    // every `stride`-th wall, `stride` the least that leaves at most `most` of them
    let extra = usize::from(walls.len().checked_rem(most).is_some_and(|rest| rest > 0));
    let stride = walls
        .len()
        .checked_div(most)
        .map_or(1, |whole| whole.saturating_add(extra))
        .max(1);
    let mut sampled = Vec::new();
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
        let mut points = Vec::new();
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
        sampled.push(points);
    }
    Ok(sampled)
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

/// The `points` whose nearest point on every one of `walls` is at least `clear` away, and whose
/// nearest points on no two walls of `pairs` lie within `margin` of each other: each wall's nearest
/// point solved on the exact trimmed face. A point whose solve fails is dropped.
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
    let mut tried: Vec<(Point3, Vec<(FaceId, Point3)>)> =
        points.into_iter().map(|p| (p, Vec::new())).collect();
    for &g in walls {
        kernel.check_cancelled(OP_SOLID)?;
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
            let apart = |&(f, foot): &(FaceId, Point3)| {
                !pairs.contains(&(f, g)) || foot.distance(near.on_members) > margin
            };
            if near.distance >= clear && feet.iter().all(apart) {
                feet.push((g, near.on_members));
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    /// solidcraft#40635: the signed distance grows along [`growth`] at a point of each surface,
    /// also on the inner side of a ring smaller than the unit (radii 0.5 and 0.2), where a step
    /// of 1 along the normal passes the axis: 0.3 from it, that step ends 0.7 past it.
    #[test]
    fn growth_points_where_the_signed_distance_grows() {
        let o = Vec3::new(3.0, -2.0, 1.0);
        let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let cone = |tan_angle| Implicit::Cone {
            origin: o,
            axis: z,
            radius: 0.1,
            tan_angle,
        };
        let ring = Implicit::Torus {
            centre: o,
            axis: z,
            major: 0.5,
            minor: 0.2,
        };
        let plane = Implicit::Plane {
            origin: o,
            normal: z,
        };
        let ball = Implicit::Sphere {
            centre: o,
            radius: 0.1,
        };
        for (on, at, out) in [
            (plane, o + x * 5.0, z),
            (cone(0.0), o + x * 0.1 + z * 7.0, x),
            (cone(1.0), o + x * 0.3 + z * 0.2, x - z),
            (ball, o - z * 0.1, -z),
            (ring, o + x * 0.7, x),
            (ring, o + x * 0.3, -x),
            (ring, o + x * 0.5 + z * 0.2, z),
        ] {
            assert!(on.distance(at) < 1e-12, "{on:?}");
            let grows = growth(&on, at);
            let along = grows.dot(out) / (grows.length() * out.length());
            assert!((along - 1.0).abs() < 1e-12, "{on:?}: {grows:?}");
            assert!(on.signed_distance(at + out * 1e-3) > 0.0, "{on:?}");
        }
    }
}
