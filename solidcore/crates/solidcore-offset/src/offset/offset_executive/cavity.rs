//! Which finite regions of an inset's merged offset are cavity (fork, not upstream).
//!
//! Upstream: none at the pinned commit; ported from the SMLib fork (tangency-labs/smlib@37af643,
//! "offset: an inset keeps the regions that are cavity, not every finite region",
//! `source/SMLib/src/SmOffsetExecutive.cpp`), WR-667.
//!
//! | Rust                        | Fork                  |
//! |-----------------------------|-----------------------|
//! | `region_sides`, `RegionSides::is_cavity` (crate) | `sm_IsCavityRegion` |
//!
//! Deviations: a shell asks only when the merge left two or more finite regions (with one
//! there is nothing to select); the inset of a whole solid asks with one too, as that one can
//! be the body turned inside out (`RegionSides::turned`, solidcraft#39494). The body's
//! `BrepPointSolve` runs on one point-solve cache of the body made by the caller (`p1`'s
//! original-body solve, as `RemoveExcessFaces` uses it);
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
    closest_to_members, closest_to_points, face_bounding_box, face_classify_uv, face_normal_at_uv,
    face_parameters_at_point, Probe,
};
use crate::query::brep::{evaluate_surface_normal, BrepClassifier};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep_cache::BrepCache;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p2 as face;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{Brep, BrepId, EdgeId, EdgeuseId, FaceId, RegionId};

const OP: &str = "offset::offset_executive::cavity::is_cavity_region";

/// How far `point` is from the body's boundary: the body's nearest point (`BrepPointSolve`,
/// minimize, a single answer, at the body's tolerance); infinite where none answers.
fn off_body(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    point: Point3,
) -> Result<f64> {
    let solutions = solve_original_brep_point(kernel, body, &cache.0, &cache.1, point)?;
    Ok(solutions
        .as_slice()
        .first()
        .map_or(f64::INFINITY, |s| s.start.solution_value))
}

/// Where the body's faces lie from the faces of a finite region of an inset's merged offset:
/// how many of the region's faces are each way ([`region_sides`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RegionSides {
    /// Faces with the body's boundary the wall behind them (`lBehind`).
    behind: usize,
    /// Faces with the body's boundary the wall ahead of them (`lAhead`).
    ahead: usize,
    /// (not upstream, solidcraft#39494) Faces that show the region is turned inside out
    /// ([`RegionSides::turned`]).
    turned: usize,
}

impl RegionSides {
    /// Whether the region is cavity: a body's face behind some face of it, and none ahead.
    pub(super) const fn is_cavity(self) -> bool {
        self.behind > 0 && self.ahead == 0
    }

    /// (not upstream, solidcraft#39494) Whether the region is no part of the inset of a whole
    /// solid (every face offset, none open): where the body is thinner than two walls the
    /// offsets of its two sides pass through each other, and the merge closes the region
    /// between them, turned inside out.
    ///
    /// Why a turned face is never a right inset's: every point of the inset is at least the wall
    /// from the body's boundary. Let `p` be on a face of the region, `n` the normal there into
    /// the region, and the boundary's point `q = p + n wall` ahead of it. The region's points
    /// `p + n s` just past the face are then `wall - s` from `q`: nearer than the wall. Nor can
    /// `p` lie on the boundary itself, where the wall is as long as the body is thick. The
    /// boundary behind the face, where a right face has it, is weighed against the one ahead: a
    /// body thicker than two walls by less than the hit distance has both within it, and its
    /// inset, however thin, has the nearer one behind.
    ///
    /// With an open face this does not hold (the cavity reaches the opening, which can be the
    /// wall ahead of the floor), so a shell does not ask.
    pub(super) const fn turned(self) -> bool {
        self.turned > 0
    }
}

/// `sm_IsCavityRegion` (fork): how the body's faces lie from those of finite region `region` of
/// the merged offset `result`, which tells whether it is cavity ([`RegionSides::is_cavity`]).
/// A face of the cavity is the offset of a face of `body`, `wall` from it, and the
/// body's face lies behind it: from a point inside the face, `wall`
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
pub(super) fn region_sides(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    result: &mut Brep,
    region: RegionId,
    wall: f64,
) -> Result<RegionSides> {
    let previous = body.editing_enabled();
    body.set_editing_enabled(false);
    let status = count_behind_ahead(kernel, body, cache, result, region, wall);
    body.set_editing_enabled(previous);
    status
}

/// The counts of [`region_sides`] (`lBehind`, `lAhead`), the body's editing disabled.
fn count_behind_ahead(
    kernel: &Kernel,
    body: &mut Brep,
    cache: &(BrepCache, OriginalKeys),
    result: &mut Brep,
    region: RegionId,
    wall: f64,
) -> Result<RegionSides> {
    let hit = 10.0 * body.tolerance();
    let mut sides = RegionSides::default();
    let shells = result.region(region)?.get_shells(None, |_, _| Ok(false))?;
    for shell in shells {
        let faceuses = result.shell(shell)?.get_faceuses()?;
        for fu in faceuses {
            kernel.check_cancelled(OP)?;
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
            let off = off_body(kernel, body, cache, point)?;
            if off <= hit {
                // an open face's copy, or a face on the body's own: with no face open, one the
                // wall carried right through the body
                if off + hit < wall {
                    sides.turned += 1;
                }
                continue;
            }
            let behind = off_body(kernel, body, cache, point - normal * wall)?;
            let ahead = off_body(kernel, body, cache, point + normal * wall)?;
            if behind <= hit {
                sides.behind += 1;
            }
            if ahead <= hit {
                sides.ahead += 1;
                if ahead < behind {
                    sides.turned += 1;
                }
            }
        }
    }
    Ok(sides)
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
    let mut body = body.clone_standing_for_self()?;
    let walls: Vec<FaceId> = bp1::faces(&body, None)?
        .into_iter()
        .filter(|f| !open.contains(f))
        .collect();
    let margin = CLEAR
        * fit
            .max(largest_tolerance(&body)?)
            .max(largest_tolerance(cavity)?);
    if !(wall.is_finite() && wall > 0.0 && margin.is_finite()) {
        return Ok(None);
    }
    let points = match tried {
        Some(points) => points,
        None => stepped_points(kernel, &mut body, &walls, wall + 2.0 * margin)?,
    };
    let pairs = concave_pairs(kernel, &mut body, &walls)?;
    let points = clear_of_walls(
        kernel,
        &mut body,
        &walls,
        &pairs,
        points,
        wall + margin,
        margin,
    )?;
    // copies the second look at a point runs on, as the classifiers hold these
    let mut asked = body.clone_standing_for_self()?;
    let rims = open_rims(&body, &walls, open)?;
    let mut apart_from_cavity: Option<Brep> = None;
    let mut in_body = BrepClassifier::of_brep(&body);
    let mut in_cavity = BrepClassifier::of_brep(cavity);
    let body_zone = brep_zone_tol_3d(kernel, &body, SmallTopoType::NormalSize);
    let cavity_zone = brep_zone_tol_3d(kernel, cavity, SmallTopoType::NormalSize);
    for p in points {
        kernel.check_cancelled(OP_SOLID)?;
        if material_at(kernel, &mut in_cavity, cavity_zone, p)? == Some(false)
            && material_at(kernel, &mut in_body, body_zone, p)? == Some(true)
        {
            let copy = match apart_from_cavity.as_mut() {
                Some(copy) => copy,
                None => apart_from_cavity.insert(cavity.clone_standing_for_self()?),
            };
            let explained = beside_nearest(kernel, copy, p, margin)? == Some(true)
                || in_sharp_corner(kernel, &mut asked, &walls, &rims, &pairs, p, wall, margin)?;
            if !explained {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// (not upstream, solidcraft#40635) The least margin [`hollow_lost_beside_a_wall`] keeps, as part
/// of the wall: a sliver of hollow thinner than that is not looked for, as a cavity in a thin
/// feature is not ([`crate::offset::wall_room::feature_wall_room`]).
const LEAST_HOLLOW: f64 = 1e-3;

/// (not upstream, solidcraft#40635) Whether the inset of `body` by `wall` that keeps the regions
/// `cavity` leaves a point solid beside one of the walls that no wall can hold, however far it
/// runs on past its edges ([`past_whole_walls`]). [`solid_where_hollow`] looks behind the pieces a
/// merge drops and lets a point near a sharp corner pass; this look needs no such allowance, so
/// every shell can be asked, and a hollow lost beside another region that closed shows.
///
/// Each wall's points ([`stepped_points`]) are tried until one lies in the hollow, since a
/// classification costs more the more faces there are. So a hollow lost along a part of one wall
/// is found from the other walls around it; one around which every wall has some hollow left
/// elsewhere can pass, and so can one so narrow beside the wall that some wall run on holds every
/// point in it. A body with a wall on a surface other than a plane, cylinder, cone, sphere or
/// torus is not judged: how such a wall runs on is not known.
///
/// # Errors
///
/// Those of [`solid_where_hollow`].
pub(super) fn hollow_lost_beside_a_wall(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    fit: f64,
    cavity: &Brep,
) -> Result<bool> {
    let tolerance = fit
        .max(largest_tolerance(body)?)
        .max(largest_tolerance(cavity)?);
    let margin = (CLEAR * tolerance).max(LEAST_HOLLOW * wall);
    let mut walls = bp1::faces(body, None)?;
    walls.retain(|f| !open.contains(f));
    let Some(whole) = whole_walls(kernel, body, &walls)? else {
        return Ok(false);
    };
    if !(wall.is_finite() && wall > 0.0 && margin.is_finite()) {
        return Ok(false);
    }
    let clear = wall + margin;
    let mut read = body.clone_standing_for_self()?;
    let cavity_zone = brep_zone_tol_3d(kernel, cavity, SmallTopoType::NormalSize);
    let body_zone = brep_zone_tol_3d(kernel, body, SmallTopoType::NormalSize);
    let mut in_cavity = BrepClassifier::of_brep(cavity);
    let mut in_body = BrepClassifier::of_brep(body);
    let mut solid = Vec::new();
    for (i, &f) in walls.iter().enumerate() {
        for p in stepped_points(kernel, &mut read, &[f], clear + margin)? {
            kernel.check_cancelled(OP_SOLID)?;
            if !past_whole_walls(&whole, p, clear, margin) {
                continue;
            }
            match material_at(kernel, &mut in_cavity, cavity_zone, p)? {
                Some(true) => break,
                Some(false)
                    if solid_beside(kernel, &mut in_cavity, cavity_zone, p, margin)?
                        && material_at(kernel, &mut in_body, body_zone, p)? == Some(true) =>
                {
                    solid.push(p);
                }
                _ => {}
            }
        }
        // some points at a time: their nearest points cost the most, and a lost hollow has many
        if solid.len() >= SAMPLED_WALLS || i + 1 == walls.len() {
            let tried = std::mem::take(&mut solid);
            if !clear_of_walls(kernel, &mut read, &walls, &[], tried, clear, margin)?.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#43193) How far, in walls, [`hollow_lost_behind_a_piece`] steps off a
/// dropped piece into the hollow it bounded: a pocket too narrow for the first can hold the second.
const BEHIND_A_PIECE: [f64; 2] = [1e-2, 3.0 * LEAST_HOLLOW];

/// (not upstream, solidcraft#43193) How much of the wall a point of a hollow must lack for
/// [`reaches_into_a_wall`]. A hollow made loosely lacks a few tolerances, one that ran into a wall
/// a good part of it.
const INTO_THE_WALL: f64 = 0.1;

/// (not upstream, solidcraft#43193) Whether the inset of `body` by `wall` that keeps the regions
/// `cavity` left solid what lies behind one of the `dropped` points, those of the pieces the merge
/// made and did not keep ([`crate::offset::wall_room::piece_points`]).
///
/// The wall round a hole across a part can cut the hollow into pockets. Where one of them does not
/// close, its pieces are dropped, and another region that closed hides the loss.
/// [`hollow_lost_beside_a_wall`] asks the walls' own points only until one lies in some hollow, and
/// [`solid_where_hollow`] lets every point pass that lies near an opening behind a wall leaning over
/// it. Here the points are where the loss is: a dropped piece the wall behind one of the walls, a
/// step further in. They count under the first one's rule: no wall holds them, however far it runs
/// on ([`past_whole_walls`]). A pocket thinner than [`BEHIND_A_PIECE`] can still pass.
///
/// # Errors
///
/// Those of [`solid_where_hollow`].
pub(super) fn hollow_lost_behind_a_piece(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    fit: f64,
    cavity: &Brep,
    dropped: &[Point3],
) -> Result<bool> {
    if dropped.is_empty() || !(wall.is_finite() && wall > 0.0) {
        return Ok(false);
    }
    let least = CLEAR
        * fit
            .max(largest_tolerance(body)?)
            .max(largest_tolerance(cavity)?);
    let mut walls = bp1::faces(body, None)?;
    walls.retain(|f| !open.contains(f));
    let Some(whole) = whole_walls(kernel, body, &walls)? else {
        return Ok(false);
    };
    let mut read = body.clone_standing_for_self()?;
    let cavity_zone = brep_zone_tol_3d(kernel, cavity, SmallTopoType::NormalSize);
    let body_zone = brep_zone_tol_3d(kernel, body, SmallTopoType::NormalSize);
    let mut in_cavity = BrepClassifier::of_brep(cavity);
    let mut in_body = BrepClassifier::of_brep(body);
    for part in BEHIND_A_PIECE {
        let step = part * wall;
        let margin = 0.5 * step;
        if !least.is_finite() || margin < least {
            break;
        }
        let mut solid = Vec::new();
        for &on_piece in dropped {
            kernel.check_cancelled(OP_SOLID)?;
            for (on, out) in &whole {
                if (out * on.signed_distance(on_piece) + wall).abs() > least {
                    continue;
                }
                let Ok(outward) = (growth(on, on_piece) * *out).unitize() else {
                    continue;
                };
                let p = on_piece - outward * step;
                if past_whole_walls(&whole, p, wall + margin, margin)
                    && material_at(kernel, &mut in_cavity, cavity_zone, p)? == Some(false)
                    && solid_beside(kernel, &mut in_cavity, cavity_zone, p, margin)?
                    && material_at(kernel, &mut in_body, body_zone, p)? == Some(true)
                {
                    solid.push(p);
                }
            }
        }
        let clear = wall + margin;
        if !clear_of_walls(kernel, &mut read, &walls, &[], solid, clear, margin)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#43193) Whether the hollow `cavity` of an inward shell of `body` by
/// `wall`, the faces `open` left open, runs into the wall: a point inside one of its faces lies
/// nearer to a wall than [`INTO_THE_WALL`] allows.
///
/// The offsets of the walls part the inside of the body into regions, and the hollow is the one
/// they all lie in front of. Where a pocket of it does not close, the region on the wrong side of a
/// hole's offset can be the only one that did, and it is kept: the hollow then runs up to the hole,
/// or through it. A closed shell loses such faces before
/// (`OffsetExecutive::remove_excess_faces`), one with an open face does not.
///
/// The whole surfaces of the walls, then the boxes of their faces, leave few to be measured. A body
/// with a wall on a surface other than those of [`whole_walls`] is not judged, nor is a point whose
/// nearest one is on an edge the wall shares with an open face: past a wall that runs smoothly into
/// an opening the hollow ends square to it, and may be nearer.
///
/// Only a face that is the inset of a wall is measured: one whose inside point lies the wall
/// behind the whole surface of some wall ([`on_an_inset`]) and on no opening's surface
/// ([`on_an_opening`]). Every point of such a face should lie the wall or more from every wall: its
/// own wall is the wall behind it, and the inset of any other wall that came nearer would have cut
/// it off there. The other faces of a hollow are passed by, as they can rightly lie nearer to a
/// wall than any tenth of it:
///
/// - the faces that close the hollow at an opening, on the open face's own surface, also where it
///   runs on into the part and crosses the whole thickness of a second wall that stands on the
///   open face (the side of a bar that passes through the flat end of another);
/// - an end of the hollow on a wall's own surface run on, as over a ledge narrower than the wall
///   between an opening and a window;
/// - the step from an open face down to the inset of a round at the round's tangent edge.
///
/// A face that closes the hollow at an opening can lie the wall behind a wall as well, and is
/// still no inset: a boss as high as the wall, standing beside the open face, has its top's inset
/// on the open face's plane, and the hollow closes there on the opening, the wall above the boss's
/// side walls and nearer to them than it. So a point on an opening's surface is passed by whatever
/// lies the wall in front of it.
///
/// Nor is a wall measured from behind an opening ([`past_an_opening`]): where the nearest point of
/// the wall lies in front of an open face's whole surface and the hollow's point behind it or on
/// it, the hollow ends on the opening before it reaches that wall, as at the tip two leaning
/// openings cut an inset to, beside a wall that runs on past them.
///
/// The point of a face is one its trimmed face holds ([`point_on_face`]): the kernel's point
/// inside a face can lie on the face's surface past its edges, inside a wall, where the face has
/// a narrow place; it is then passed over for the next one that lies on the face.
///
/// Nor is a point measured that the hollow's own face does not hold ([`off_its_face`]): it says
/// nothing about the hollow. Whether a face is an inset is read from the whole surfaces of
/// [`whole_walls`] alone, so it is always decided where anything is judged: a body with a wall of
/// another kind, as a spline, is not judged at all, as before.
///
/// # Errors
///
/// Those of the copies, the topology queries and the cancel token.
pub(super) fn reaches_into_a_wall(
    kernel: &mut Kernel,
    body: &Brep,
    open: &[FaceId],
    wall: f64,
    cavity: &Brep,
) -> Result<bool> {
    if open.is_empty() || !(wall.is_finite() && wall > 0.0) {
        return Ok(false);
    }
    let mut walls = bp1::faces(body, None)?;
    walls.retain(|f| !open.contains(f));
    let Some(whole) = whole_walls(kernel, body, &walls)? else {
        return Ok(false);
    };
    let near = wall * (1.0 - INTO_THE_WALL);
    let margin = CLEAR * largest_tolerance(body)?.max(largest_tolerance(cavity)?);
    let mut boxes = Vec::new();
    for &g in &walls {
        boxes.push(ignored(face_bounding_box(kernel, body, g, false))?);
    }
    let rims = open_rims(body, &walls, open)?;
    let (mut run_on, mut openings) = (Vec::new(), Vec::new());
    for &f in open {
        let surface = body.face(f)?.surface.as_ref();
        run_on.push(surface.and_then(AnalyticSupport::of).map(|s| s.implicit()));
        openings.extend(whole_wall(kernel, body, f)?);
    }
    let mut read = body.clone_standing_for_self()?;
    let mut hollow = cavity.clone_standing_for_self()?;
    for f in bp1::faces(cavity, None)? {
        kernel.check_cancelled(OP_SOLID)?;
        let Some(p) = point_on_face(kernel, &mut hollow, f, margin)? else {
            continue;
        };
        if !on_an_inset(&whole, p, wall, margin)
            || on_an_opening(kernel, &mut read, open, &run_on, p, margin)?
            || off_its_face(kernel, &mut hollow, f, p, margin)?
        {
            continue;
        }
        for ((&g, (on, out)), bx) in walls.iter().zip(&whole).zip(&boxes) {
            // (as far in front of the surface as behind it: a face cannot be nearer than that)
            if (out * on.signed_distance(p)).abs() >= near {
                continue;
            }
            let Some(bx) = bx else {
                continue;
            };
            let (lo, hi) = (bx.min(), bx.max());
            let nearest_there = Point3::new(
                p.x.max(lo.x).min(hi.x),
                p.y.max(lo.y).min(hi.y),
                p.z.max(lo.z).min(hi.z),
            );
            if p.distance(nearest_there) >= near {
                continue;
            }
            let Some((distance, foot)) = nearest(kernel, &mut read, g, p)? else {
                continue;
            };
            if distance >= near || past_an_opening(&openings, p, foot, margin) {
                continue;
            }
            let shared: Vec<EdgeId> = rims.iter().filter(|r| r.0 == g).map(|r| r.1).collect();
            let at_rim = !shared.is_empty() && {
                let (id, probe) = (BrepId::from_index(0), Probe::Point(foot));
                ignored(closest_to_members(
                    kernel,
                    &mut read,
                    id,
                    &[],
                    &shared,
                    probe,
                ))?
                .is_none_or(|rim| rim.distance <= margin)
            };
            if !at_rim {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `p`, a point inside a face of the hollow of a shell by `wall`, lies on the inset of one
/// of the `whole` walls: the wall behind its whole surface, to `margin`. The face is then the
/// inset of that wall.
///
/// The signed distance of a plane, cylinder, cone, sphere or torus is the true distance from its
/// whole surface, so its inset is the set of points that lie the wall behind it. A face of the
/// hollow that is no inset lies on another surface (an opening's, a wall's own run on, a step),
/// which meets that set in a curve at most: a point inside the face is on it only by chance, and
/// is then measured as an inset's would be.
fn on_an_inset(whole: &[WholeWall], p: Point3, wall: f64, margin: f64) -> bool {
    whole
        .iter()
        .any(|(on, out)| (-out * on.signed_distance(p) - wall).abs() <= margin)
}

/// Whether `p`, a point inside a face of a hollow, lies on the surface of one of the faces `open`
/// of `body`: on the open face itself, or on its whole surface `run_on` where that is a plane,
/// cylinder, cone, sphere or torus. The face then closes the hollow at that opening and is
/// measured as the inset of no wall.
///
/// A hollow lies inside the body and ends at its openings, so an inset of a wall has a point on
/// an open face's surface only along the edge where it meets the face that closes the hollow
/// there, never inside it; a point inside a face, on that surface to `margin`, is the closing
/// face's. That face can lie the wall behind a wall all the same, where the wall's inset falls on
/// the opening's surface (the top of a boss as high as the wall, beside an open face), so this is
/// asked beside [`on_an_inset`], not in its place. Where an opening's surface is of another kind,
/// how it runs on is not known, and only the open face itself counts.
fn on_an_opening(
    kernel: &mut Kernel,
    body: &mut Brep,
    open: &[FaceId],
    run_on: &[Option<Implicit>],
    p: Point3,
    margin: f64,
) -> Result<bool> {
    for (&f, whole) in open.iter().zip(run_on) {
        let on = match whole {
            Some(whole) => whole.signed_distance(p).abs() <= margin,
            None => nearest(kernel, body, f, p)?.is_some_and(|(distance, _)| distance <= margin),
        };
        if on {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the way from `p`, a point of the hollow, to `foot`, the nearest point of a wall,
/// crosses the whole surface of one of the `openings`: `p` lies behind it or on it to `margin`,
/// and `foot` more than `margin` in front of it.
///
/// A hollow ends at its openings, so it has nothing in front of an opening's surface: between
/// such a point and the wall lies the opening, not the wall's thickness, and the hollow is open
/// there however near the wall comes. Only an opening on a plane, cylinder, cone, sphere or torus
/// whose side can be read is asked; behind one of another kind every wall is measured.
fn past_an_opening(openings: &[WholeWall], p: Point3, foot: Point3, margin: f64) -> bool {
    openings.iter().any(|(on, out)| {
        out * on.signed_distance(p) <= margin && out * on.signed_distance(foot) > margin
    })
}

/// A point inside face `f` of `b` that lies on the face as it is trimmed, to `within`: the
/// kernel's own ([`face::calculate_an_internal_point`]) where the nearest point of the face to it
/// ([`nearest`]) is no farther, else the first of the points it could have taken
/// ([`face::interior_line_samples`], one in every stretch its lines cross the face in) that is.
/// `None` where the face gives none.
///
/// That point is read from the face's loops along a line over its surface, and where the face has
/// a place narrower than the tolerance a stretch outside the loops can read as inside: the point
/// then lies on the surface, far from the face. The nearest point is solved on the trimmed face
/// itself, so a point that is none of the face's is known by its distance. `within` is the
/// clearance the measuring uses for "on" throughout, ten times the largest tolerance of the two
/// bodies: more than the solve's own error, and far less than any part of a wall that is judged.
fn point_on_face(
    kernel: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    within: f64,
) -> Result<Option<Point3>> {
    let Some(first) = ignored(face::calculate_an_internal_point(kernel, b, f))? else {
        return Ok(None);
    };
    kept_on_face(kernel, b, f, first, within)
}

/// [`point_on_face`] once the kernel's own point `first` is known: `first` where the trimmed face
/// holds it to `within`, else the first of the line points that it holds.
fn kept_on_face(
    kernel: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    first: Point3,
    within: f64,
) -> Result<Option<Point3>> {
    if nearest(kernel, b, f, first)?.is_some_and(|(distance, _)| distance <= within) {
        return Ok(Some(first));
    }
    let others = ignored(face::interior_line_samples(kernel, b, f, 0.45))?.unwrap_or_default();
    for p in others {
        if nearest(kernel, b, f, p)?.is_some_and(|(distance, _)| distance <= within) {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Whether `p`, given as a point inside face `f` of `b`, is known not to lie inside it: its
/// parameters there, to `within`, classify on an edge, a vertex or off the face. A point whose
/// parameters or classification cannot be read is taken as given.
fn off_its_face(kernel: &Kernel, b: &mut Brep, f: FaceId, p: Point3, within: f64) -> Result<bool> {
    let Some(uv) = ignored(face_parameters_at_point(kernel, b, f, p, within))?.flatten() else {
        return Ok(false);
    };
    Ok(ignored(face_classify_uv(kernel, b, f, uv))?.is_some_and(|at| at != PointClassType::Face))
}

/// The whole surface a wall lies on, and 1 where its signed distance grows out of the body, -1
/// where it grows into it.
type WholeWall = (Implicit, f64);

/// Each of `walls` as a [`WholeWall`]; `None` where one is on no plane, cylinder, cone, sphere or
/// torus, or the side of the body cannot be read.
fn whole_walls(kernel: &Kernel, body: &Brep, walls: &[FaceId]) -> Result<Option<Vec<WholeWall>>> {
    let mut whole = Vec::new();
    for &f in walls {
        let Some(found) = whole_wall(kernel, body, f)? else {
            return Ok(None);
        };
        whole.push(found);
    }
    Ok(Some(whole))
}

/// Face `f` of `body` as a [`WholeWall`]; `None` where it is on no plane, cylinder, cone, sphere
/// or torus, or the side of the body cannot be read.
fn whole_wall(kernel: &Kernel, body: &Brep, f: FaceId) -> Result<Option<WholeWall>> {
    let surface = body.face(f)?.surface.as_ref();
    let Some((surface, support)) = surface.zip(surface.and_then(AnalyticSupport::of)) else {
        return Ok(None);
    };
    let on = support.implicit();
    let Some(out) = face::outer_faceuse(body, f)? else {
        return Ok(None);
    };
    let domain = body.face(f)?.uv_domain;
    for (s, t) in [(0.5, 0.5), (0.3, 0.4), (0.7, 0.6)] {
        let uv = domain.evaluate(s, t);
        let normal = ignored(face_normal_at_uv(kernel, body, f, uv, out))?;
        let at = ignored(surface.evaluate_point(kernel, uv))?;
        if let Some((normal, at)) = normal.zip(at) {
            let grows = growth(&on, at).dot(normal.value);
            return Ok((grows != 0.0).then(|| (on, grows.signum())));
        }
    }
    Ok(None)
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
fn past_whole_walls(whole: &[WholeWall], p: Point3, clear: f64, margin: f64) -> bool {
    whole.iter().all(|(on, out)| {
        let behind = -out * on.signed_distance(p);
        behind >= clear || behind <= -margin
    })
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
pub(in crate::offset) fn material_at(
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

    /// solidcraft#43193: a point on a face's surface that the trimmed face does not hold is not
    /// taken as the face's point. The top of a box of 10 is given (50, 5, 10), on its plane 40
    /// past its edge, as the kernel's point inside a hole's inset lay 37.48 past that face: a
    /// point of the top itself comes back. Taking the point as given, as the look for a hollow
    /// that runs into a wall did before, returns (50, 5, 10). A point the face holds is kept as
    /// it is, and so is the kernel's own on this face.
    #[test]
    fn a_point_past_the_edges_of_its_face_is_passed_over_for_one_the_face_holds() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut top = None;
        for f in bp1::faces(&b, None).unwrap() {
            let Ok(p) = face::calculate_an_internal_point(&k, &mut b, f) else {
                continue;
            };
            if (p.z - 10.0).abs() < 1e-9 {
                top = Some((f, p));
            }
        }
        let (top, own) = top.unwrap();
        let within = 1e-6;
        let on_top = |p: Point3| {
            (p.z - 10.0).abs() < 1e-9 && p.x > 0.0 && p.x < 10.0 && p.y > 0.0 && p.y < 10.0
        };
        assert!(on_top(own), "{own:?}");

        let stray = Point3::new(50.0, 5.0, 10.0);
        let (off, _) = nearest(&mut k, &mut b, top, stray).unwrap().unwrap();
        assert!((off - 40.0).abs() < 1e-6, "{off}");
        let taken = kept_on_face(&mut k, &mut b, top, stray, within)
            .unwrap()
            .unwrap();
        assert!(on_top(taken), "{taken:?}");

        let held = Point3::new(2.0, 7.0, 10.0);
        let kept = kept_on_face(&mut k, &mut b, top, held, within).unwrap();
        assert_eq!(kept, Some(held));
        let whole = point_on_face(&mut k, &mut b, top, within).unwrap().unwrap();
        assert!(whole.distance(own) < 1e-9, "{whole:?}, not {own:?}");
    }
}
