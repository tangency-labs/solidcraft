//! Keep features on the live session (not upstream): the SolidCraft fork's
//! `source/SMLib/src/SmFilletKeepFeatures.cpp` (tangency-labs/smlib `eb883ad`, WR-703). A
//! feature standing inside a round's band (the strip
//! of face the round takes, from the edge to its contact line) stays: a boss or a cut whose
//! footprint is an inner loop of a face the round rolls on.
//!
//! The round is built along its whole edge as if the feature were not there (the intermediate
//! body is the sheet of fillet and corner faces). [`FilletSession::keep_features_in_bands`]
//! then trims it in place:
//!   1. the feature's walls are carried to the round: a cut's own wall faces, a boss's side
//!      faces continued down from its footprint into the body (its footprint swept along the
//!      face's normal for upright walls, or with their exact common draft on a planar face);
//!   2. each sheet face is sectioned by each wall (exactly by a planar wall, by a surface
//!      intersection otherwise), the crease kept where it lies on both;
//!   3. the sheet face is split along the creases and the pieces bounded by one feature's
//!      creases alone go; a boss's continued walls are split too and keep their pieces up to
//!      the footprint;
//!   4. the kept sheet's boundary is imprinted on the body's faces, the faces it encloses
//!      round the blended edges are deleted, stopping at a kept boss's footprint, and the
//!      sheet and the boss's continued walls are sewn in, each continued wall joined to the
//!      wall it continues.
//!
//! Nothing is subtracted.
//!
//! | Rust                                     | Fork                                     |
//! |------------------------------------------|------------------------------------------|
//! | `FilletSession::keep_features_in_bands`  | `SmFilletExecutive::KeepFeaturesInBands` |
//! | `edge_on_surface` (private)              | `kf_EdgeOnSurface`                       |
//! | `edge_along` (private)                   | `kf_EdgeAlong`                           |
//! | `creases` (private)                      | `kf_Creases`                             |
//! | `pieces_in_face` (private)               | `kf_PiecesInFace`                        |
//! | `lean` (private)                         | `kf_Upright`                             |
//! | `Feature` (private)                      | `kf_Feature`                             |
//!
//! `kf_PlaneOf`, `kf_DistanceToSurface` and `kf_EdgeCurve` are the fork's repeats of the cliff
//! overflow's helpers: [`plane_of`], [`distance_to_surface`] and [`edge_curve`] here.
//!
//! Deviations:
//! - **A refusal keeps the target.** The target is copied before its first edit and put back
//!   when the step fails (the fork leaves whatever it reached), as the subtraction does.
//! - **Nothing kept, the sheet as built.** When no band reaches a feature after a boss's walls
//!   were swept into the sheet and deleted again, the sheet the merge takes is the one built
//!   before the sweep (#2370). The fork's sheet is then the same faces; the port's edits have
//!   re-owned its faces' geometry under the notification naming, whose keys the target's own
//!   geometry can carry (a body read or converted under that naming), and the merge refused the
//!   ambiguous owner (`SM_ERR_INVALID_INPUT`).
//! - **The walls swept apart (#2404).** A boss's continued walls are swept in a body of their
//!   own and copied into the sheet; the fork sweeps them in the sheet, and the sweep's stitch
//!   glued the sheet's own edges to them (`sweep_walls`).
//! - **Each feature against its own rounds (#22144).** A feature is cut against the sheet faces
//!   of the rounds that roll on the face its footprint is in (`round_supports`, `reaches`); the
//!   fork cuts it against every sheet face. With one fillet on chains that share no face, a
//!   boss beside one chain had its walls continued down through the body into another chain's
//!   round, where no band reaches it, and the sheet trimmed there did not sew in
//!   (`RoundNotSewn`, status 1001). A round is a connected piece of the sheet, so one chain's
//!   faces, corners included, are cut as the fork's; so are the faces of a round whose rails
//!   are not known.
//! - **No crease on a face the round rolls on.** A cut's wall that the sheet face's round rolls
//!   on is not intersected with it (`rolls_on`): the round is tangent to it along the rail and
//!   crosses it nowhere, so the fork's surface intersection there found only the rail, slowly
//!   (the tangent case). With one rim of a hole through a cylinder rounded, the other rim is
//!   an inner loop of the outer face whose wall is the hole the round rolls on. A face the
//!   round rolls onto partway along its edge counts too (SolidCraft #36528): the rounded foot
//!   of a boss on a cylinder's side is the wall of an inner loop of that side, and the round of
//!   the cylinder's rim rolls onto it. Left out, the traced tangency beside the rail was
//!   taken for a crease at some radii, and the sheet split there did not sew in.
//! - **A boss on a curved face, reached exactly (#26006).** Its walls can't be continued down
//!   along a plane's normal, so it is refused where a round reaches it. It was refused
//!   wherever a sheet face's box met its footprint's rim's; the boxes are now only the first
//!   test, then the face must touch the rim, its rail on the face cross it, or the round cross
//!   the boss's own walls. A groove's floor loop on a cylinder chamfered was refused for the
//!   island in its middle: the chamfers round the groove's ends have boxes spanning the
//!   island's ends, 0.9 clear of them. The refusal names the curved face
//!   ([`KeepStop::BossOnCurvedFace`]), not walls that are not upright.
//! - **A boss on a curved face the band only touches.** A lug whose top meets the wall of its bore
//!   just where a chamfer of the bore's rim ends has its footprint on the rail, and the band takes
//!   no ground under it: nothing is to be continued, and the round merges as it does where the
//!   same lug lies across the wall's seam, its footprint then in the wall's outer loop and no
//!   feature of this step's. A footprint found on a rail is refused only where some of it lies
//!   past the rail, on the side of the blended edge (`clear_of_bands`).
//! - **An opening of a sheet (#37539).** A hole of a sheet, or a tube standing round one, has a
//!   rim that bounds no material: neither a boss's nor a cut's, with no wall to carry to the
//!   round. The fork's convexity test fails on it, and the fillet with it, however far the hole
//!   is. It is no feature here, and the fillet is merged as before; one the band reaches is
//!   refused ([`KeepStop::SheetOpeningInBand`]), as the merge would lose what of it lies in the
//!   band. What the band takes is found as step 4 finds it, on a copy of the target
//!   (`openings_taken`), and an opening of any face it takes counts, a rail on that face or not
//!   (`openings_off_the_rails`). With no opening on a face that carries a rail nothing is judged,
//!   as in the fork.
//! - **A boss on a curved face whose foot the ball rolls over onto.** Where a round reaches the
//!   footprint of a boss with a rounded foot, its ball rolls on across the smooth rim onto that
//!   foot (`FilletGeomType::TangentRollover`), and the sheet has a rail there too: nothing is to
//!   be continued. The faces of such a round are not judged against the walls it rolls over
//!   onto, nor against the footprint's edges on those (`rolls_on`); the footprint's other
//!   edges and the boss's other walls are judged as before.
//! - **The side a boss rises to (#3741).** The fork takes it from a point inside the boss's
//!   first wall; here from the support face's outward normal at the rim (`rising`), the side
//!   a concave rim's walls leave it on. The interior point sampler crosses a face's stored UV
//!   domain, and a small wall on a plane whose domain is far larger than its trims (a foot
//!   chamfer's end cap where it meets a round on an upright edge) gave it none: a round on that support face
//!   was refused (`NoInteriorPoint`, status 1001), the boss however far from its band.
//! - **Concave rounds (`ExecutionOptions::keep_in_fills`).** The fork's roles hold for a round that
//!   takes material off. One that adds it (a wall's foot) covers the ground from above: a boss's
//!   own walls rise through the round and cut it, as a cut's do under a convex round, and a
//!   cut's walls are continued up to it, as a boss's are down. Asked for by the caller, each
//!   feature is then judged against the concave rounds in those roles (`Feature::fills`) and
//!   against the others as before. A boss that ends within the round is cut by its top too, so
//!   every face of it is a wall.
//! - **A tube in a concave round.** A boss whose bore goes on through the floor is kept whether
//!   the caller asks or not, for it is no island a caller can watch (`unwatched`). Its outside
//!   cuts the round; where the round stands over its top, its bore goes on up from its mouth
//!   there as a hole's does (`tube_faces`). The holes right through beside it are kept with it.
//!   A boss of more faces than a caller watches is kept the same way: left to the caller, it
//!   would be lost without a message. A chamfer is left to its caller unless it asks: refused
//!   here over a tube, it is cut as the half-space it takes, with every feature in its width. A
//!   round that would take out a tube, or another boss or hole beside one, is refused
//!   (`Standing`). A tube that runs into the other wall cuts the round by its outside alone; where
//!   the round goes on over its top those edges end in the open and part nothing, so the round is
//!   refused, or made without the tube for a caller that joins it back
//!   (`FilletSession::set_tubes_left_to_caller`).
//! - **A blind hole in a boss under a concave round (solidcraft#38840).** Where the caller asks for
//!   every feature, a hole in a boss's top goes on up through a round that covers it, as a tube's
//!   bore does, whether it ends in the boss or in the body below. A hole that ends in the boss has
//!   solid ground under it, so the piece of the round over it is told by the hole's own mouth
//!   (`over_loop`).
//! - **A concave round on two sharp far edges (solidcraft#42565).** Too large for both faces beside
//!   its edge, the round rests on their far edges and covers them whole. Its rails name the faces
//!   beyond, so the covered faces are taken as faces it rolls on too: a hole in a boss standing on
//!   one goes on up through the round as it does under a smaller one.
//! - **The trace.** The fork's `SM_ERR_MESSAGE` naming a reached feature isn't kept: the
//!   port's kernel has no message channel for a step that goes on.
//! - **Merging on a face.** The fork's `MergeCurvesOnSurface` takes the face's surface; the
//!   port's takes the face, whose surface no other face of these bodies shares.
//! - **Ordering.** The fork's `std::set` and `std::map` of faces are ordered by address; here
//!   by id, used for membership and per-face lists only.

use std::collections::{BTreeMap, BTreeSet};

use super::cliff_overflow::SOLVER_EDGE;
use super::{invalid, FilletObject, FilletSession};
use crate::blend::chamfer_side;
use crate::blend::fillet_cliff_overflow::{distance_to_surface, edge_curve, plane_of, Refusal};
use crate::blend::fillet_geom::p1::{FilletErrorType, FilletGeomType, FilletSurfaceStorage};
use crate::blend::fillet_solver::p1::{FilletSurfaceGenerator, FilletSurfaceGeneratorType};
use crate::blend::fillet_solver::p5::{edge_bounds_material_linked, is_concave_edge};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, KeepStop, OverflowInput};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::attribute::ids;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::ObjectRef;
use crate::geom::tol::leans_within;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::knots::Side;
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::query::api_queries::{
    edge_bounding_box, edge_closest_point, face_bounding_box, face_internal_point,
    face_parameters_at_point,
};
use crate::query::edge::closest_point;
use crate::query::face::p1::point_on_face;
use crate::query::face::p2::{curve_on_classify_cached, CurveOnClassifyCache};
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::{
    delete_face, orient_trimmed_surfaces, with_kernel_callbacks, DeleteFaceOptions,
};
use crate::topology::brep::planar_section::face_planar_section_curves;
use crate::topology::face::p3::{IntersectObject, IntersectObjects};
use crate::topology::topology_traverser::Marks;
use crate::topology::{edge, edgeuse::p1 as eu1, face, loopuse, Brep, EdgeId, FaceId};

const OP: &str = "blend::fillet_executive::session::keep_features";

/// A face or edge the step reads lacks `input` ([`BlendFailure::OverflowInputMissing`], the
/// cause of the overflows' helpers, which read the same bodies): the faces and edges read are
/// the caller's body's and the sheet's alike, so the failure names no entity.
fn input_missing(input: OverflowInput) -> SolidError {
    SolidError::blend(OP, BlendFailure::OverflowInputMissing(input))
}

/// A missing thing the executive built ([`BlendFailure::Defect`] keeping the upstream `NER`
/// status `SM_ERR_NULL_POINTER`), `why` saying why it is always there.
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// A kept round that is not built, for `stop` ([`BlendFailure::KeptFeatureNotBuilt`]).
fn not_built(stop: KeepStop) -> SolidError {
    SolidError::blend(OP, BlendFailure::KeptFeatureNotBuilt(stop))
}

/// Why the session's intermediate body is there when features are kept.
const INTERMEDIATE: &str = "the session has no intermediate body when features in bands are \
     kept: the step runs on the fillet body the executive has just made, before the merge \
     takes it";

fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `kf_EdgeOnSurface`: whether the edge lies on `f`'s surface: its ends and three points
/// between within `tol`.
fn edge_on_surface(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    surface_body: &Brep,
    f: FaceId,
    tol: f64,
) -> Result<bool> {
    let curve = edge::curve(b, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
    let ivl = edge::interval(b, e)?;
    for i in 0..=4u32 {
        let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 4.0))?;
        if distance_to_surface(k, surface_body, f, p)? > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `kf_EdgeAlong`: whether the edge lies along one of `curves`: its ends and three points
/// between within `tol`.
fn edge_along(k: &Kernel, b: &Brep, e: EdgeId, curves: &[Curve], tol: f64) -> Result<bool> {
    let curve = edge::curve(b, e)?.ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?;
    let ivl = edge::interval(b, e)?;
    for c in curves {
        let mut on = true;
        for i in 0..=4u32 {
            let p = curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 4.0))?;
            k.work_counters.add_keep_feature_edge_drop();
            let dropped = c.drop_point(
                k,
                &c.natural_interval(),
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if !(dropped.success && dropped.distance <= tol) {
                on = false;
                break;
            }
        }
        if on {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `kf_Creases`: the curves where the sheet face's surface meets the wall's: a planar wall
/// sections it exactly, any other wall meets it by the surface intersection over both faces'
/// domains (within `tol`), its touching points left out.
fn creases(
    k: &Kernel,
    sheet: &mut Brep,
    sheet_face: FaceId,
    wall_body: &Brep,
    wall: FaceId,
    tol: f64,
) -> Result<Vec<Curve>> {
    k.work_counters.add_keep_feature_crease();
    // Copies without an owner: the pieces are classified in both faces below, so the
    // intersection needs no trimmed cache of the faces.
    let mut sheet_surface = face::p2::surface(sheet, sheet_face)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .clone_for_evaluation()?;
    sheet_surface.set_owner(None);
    let mut wall_surface = face::p2::surface(wall_body, wall)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .clone_for_evaluation()?;
    wall_surface.set_owner(None);
    let sheet_domain = face::p2::uv_domain(sheet, sheet_face)?;
    if let Some(frame) = plane_of(k, &wall_surface)? {
        let section = face_planar_section_curves(
            k,
            sheet,
            sheet_face,
            &sheet_surface,
            &sheet_domain,
            frame.origin,
            frame.z,
            Some(tol),
            None,
        )?;
        return Ok(section.curves_3d);
    }
    let wall_domain = face::p2::uv_domain(wall_body, wall)?;
    let section = sheet_surface.global_surface_intersect(
        k,
        &sheet_domain,
        &wall_surface,
        &wall_domain,
        [true, true],
        Some(tol),
        None,
    )?;
    Ok(section
        .curves_3d
        .into_iter()
        .zip(section.curve_types)
        .filter(|(_, kind)| *kind != TsectCurveType::Touching)
        .map(|(curve, _)| curve)
        .collect())
}

/// `kf_PiecesInFace`: the pieces of `curve` that lie inside the face (its runs classified in
/// the face), as trimmed copies. Runs along the face's boundary, or outside it, are left out.
/// The classification runs on `cache`'s copy of `b`, made on first use: callers whose `b` does
/// not change between calls share one, so the body is copied once, not once per curve.
fn pieces_in_face(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    curve: &Curve,
    tol: f64,
    cache: &mut CurveOnClassifyCache,
) -> Result<Vec<Curve>> {
    let natural = curve.natural_interval();
    let curves = [curve.copy(k)?];
    let objects = IntersectObjects {
        b,
        other: b,
        side: false,
        curves_3d: &curves,
        uv1: &[],
        uv2: &[],
    };
    let mut class = CurveClassification::new(k);
    class.reset(
        k,
        &ResetOptions {
            curve: Some(IntersectObject::Curve(0)),
            interval: Some(natural),
            zone_tol_3d: tol,
            ..ResetOptions::default()
        },
    )?;
    curve_on_classify_cached(
        k, b, f, &objects, true, &mut class, true, false, true, cache,
    )?;
    let closed = curve.is_closed(k, &natural, tol)?;
    let mut out = Vec::new();
    for (j, interval) in class.intervals().iter().enumerate() {
        if interval.mid.point_class() != PointClassType::Face {
            continue;
        }
        let mut run = class.sub_interval(j)?;
        let a = curve.evaluate_point(k, run.min())?;
        let c = curve.evaluate_point(k, run.max())?;
        if (a - c).length() <= tol && !closed {
            continue;
        }
        let mut piece = curve.copy(k)?;
        if run != piece.natural_interval() {
            piece.trim(k, &mut run, TrimMode::Notify)?;
        }
        out.push(piece);
    }
    Ok(out)
}

/// The side of planar support face `support` (unit normal `normal`) a boss rises to: the side
/// its outward normal at the middle of the first edge of footprint `rim` points to. A boss's
/// rim edges are concave, so each wall leaves the support on its outward side.
///
/// # Errors
/// A [`BlendFailure::Defect`] (`SM_ERR_NULL_POINTER`) for an empty rim, or when no use of its
/// first edge bounds `support`; those of [`chamfer_side::outward`] on that use (the walls' uses
/// are not evaluated).
fn rising(k: &Kernel, b: &mut Brep, rim: &[EdgeId], support: FaceId, normal: Vec3) -> Result<Vec3> {
    let &first = rim
        .first()
        .ok_or_else(|| null_defect("a boss's rim is not empty: empty rims are skipped"))?;
    let t = b.edge(first)?.interval.evaluate(0.5);
    for u in b.edge(first)?.edgeuses.clone() {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if face == Some(support) {
            let (_, outward) = chamfer_side::outward(k, b, u, t)?;
            return Ok(if outward.dot(normal) >= 0.0 {
                normal
            } else {
                -normal
            });
        }
    }
    Err(null_defect(
        "a boss's rim edge is in an inner loop of the support face, so one of its uses bounds it",
    ))
}

/// `kf_Upright`'s grid: how far the face leans off upright to a plane square to `up`, the largest
/// sine of the angle by which a normal of it at a 5 x 5 grid over its domain is off square to
/// `up` (0 for a wall made of lines along `up`: a prism's side, a cylinder about `up`).
///
/// Not the fork's: the fork took the face as upright within the solvers' angular tolerance (half
/// a degree), at any height. A boss's walls are continued straight down along `up` as far as the
/// round lies below the footprint, so a wall leaning by `s` puts its continuation `depth s` off
/// the wall's own: half a degree is 8.7 mm a metre down. Upright now means within the length
/// tolerance over that depth ([`leans_within`]).
fn lean(k: &Kernel, b: &Brep, f: FaceId, up: Vec3) -> Result<f64> {
    let surface =
        face::p2::surface(b, f)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
    let domain = face::p2::uv_domain(b, f)?;
    let size = domain.size();
    let min = domain.min();
    let mut most: f64 = 0.0;
    for i in 0..=4u32 {
        for j in 0..=4u32 {
            let uv = crate::math::Point2::new(
                min.x + size.x * f64::from(i) / 4.0,
                min.y + size.y * f64::from(j) / 4.0,
            );
            let normal = surface.evaluate_normal(k, uv, Side::Right, Side::Right)?;
            // (a normal that is no number is passed over, as the fork's test passes it)
            most = most.max(normal.dot(up).abs());
        }
    }
    Ok(most)
}

/// The common signed draft in radians, positive inward as the boss rises along `up`.
/// This is an exact-wall test: planes have a constant normal, and cones and cylinders
/// parallel to `up` have a constant semi-angle. No fit to sampled wall normals is used.
/// The outward normal at one rim point only chooses the sign of that analytic angle.
/// The walls' angles, and a cone's axis and `up`, may be `slack` radians apart: over the depth the
/// walls are continued that is less than the length tolerance, as a read-in file's rounded numbers are.
/// A planar control net is accepted by `plane_of`; an oblique cone, a free-form wall,
/// mixed drafts, or a rim other than exact lines and circles is not a tapered extrusion.
fn boss_taper(
    k: &Kernel,
    b: &mut Brep,
    rim: &[EdgeId],
    walls: &[FaceId],
    curves: &[Curve],
    up: Vec3,
    slack: f64,
) -> Result<Option<f64>> {
    use crate::curve::curve::p2::CIRCLE_TYPE;
    use crate::curve::curve::CurveKind;
    use crate::surface::implicit::AnalyticSupport;

    for curve in curves {
        let exact = match curve.kind() {
            CurveKind::Line(_) => true,
            CurveKind::Ellipse(_) => curve.is_kind_of(CIRCLE_TYPE),
            CurveKind::BSpline(net) => net.degree()? == 1 && net.number_control_points()? == 2,
            _ => false,
        };
        if !exact {
            return Ok(None);
        }
    }
    let mut common: Option<f64> = None;
    for (&e, &wall) in rim.iter().zip(walls) {
        let surface =
            face::p2::surface(b, wall)?.ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
        let angle = match AnalyticSupport::of(surface) {
            Some(AnalyticSupport::Cone {
                placement,
                semi_angle_deg,
                ..
            }) => {
                if placement.z_axis().cross(up).length() > slack {
                    return Ok(None);
                }
                semi_angle_deg.to_radians().abs()
            }
            Some(AnalyticSupport::Cylinder { placement, .. }) => {
                if placement.z_axis().cross(up).length() > slack {
                    return Ok(None);
                }
                0.0
            }
            _ => {
                let Some(plane) = plane_of(k, surface)? else {
                    return Ok(None);
                };
                let sine = plane.z.dot(up).abs();
                if sine.is_nan() || sine >= 1.0 {
                    return Ok(None);
                }
                crate::math::det::asin(sine)
            }
        };
        let Some(eu) = edge::edgeuses(b, e, None, Some(EntityRef::Face(wall)))?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let t = edge::interval(b, e)?.mid();
        let (_, outward) = chamfer_side::outward(k, b, eu, t)?;
        let signed = if outward.dot(up) < 0.0 { -angle } else { angle };
        // every wall against the one draft returned, so that differences do not add up
        let draft = *common.get_or_insert(signed);
        if !signed.is_finite() || (draft - signed).abs() > slack {
            return Ok(None);
        }
    }
    Ok(common)
}

/// How far `sheet` reaches from `at` along the unit `onward`, measured on a copy of it in a frame
/// whose third axis is `onward`: a box along the world's axes would reach further for a body that
/// is turned, and the walls of a boss would be continued past their apex.
fn sheet_reach(k: &mut Kernel, sheet: &Brep, at: Point3, onward: Vec3) -> Result<f64> {
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::topology::brep::{p2::ArenaNotifyState, p3::copy_brep, p5::transform};

    let spare = if onward.x.abs() < 0.5 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let Some([_, x, y]) = crate::geom::affine_fit::frame(onward, spare) else {
        return Err(invalid("a boss's walls are continued along no direction"));
    };
    let mut state = ArenaNotifyState::new(sheet);
    let mut env = state.env(None);
    let mut turned = copy_brep(
        k,
        &mut env,
        sheet,
        &crate::topology::loopuse::notify_ref,
        None,
        None,
        true,
        true,
    )?;
    let frame = Axis2Placement::new(at, x, y);
    transform(k, &mut turned, &frame.invert(), None, false)?;
    let reach = crate::query::brep::calculate_bounding_box(
        k,
        &turned,
        crate::query::brep::BoundingBoxOptions::default(),
    )?;
    Ok(reach.max().z.max(0.0))
}

/// A shrinking section must retain every wall before any sweep is built. The same trimmed
/// offsets as the tapered sweep supply the far section and its map back to the footprint.
/// The radius of an arc that shrinks is checked first: offsets past its centre can otherwise be
/// another circle, although the continued wall has already passed its apex. An arc that bends
/// into the section grows instead, and has no apex there. A missing or reversed
/// line in the far section likewise means a wall has closed inside the required depth.
fn taper_section_survives(
    k: &Kernel,
    curves: &[Curve],
    direction: Vec3,
    depth: f64,
    angle: f64,
    tol: f64,
) -> Result<bool> {
    use crate::curve::composite_curve::{
        CompositeCurve, OffsetCornerType, OffsetDirection, OffsetParams,
    };
    use crate::curve::curve::CurveKind;

    if angle <= 0.0 {
        return Ok(true);
    }
    let offset = depth * crate::math::det::tan(angle);
    let owned = curves
        .iter()
        .map(|c| c.copy(k).map(Some))
        .collect::<Result<Vec<_>>>()?;
    let chained = crate::curve::curve::p4::fix_chain_curves_list(k, owned, tol, true)?.curves;
    let normal = crate::curve::curve::p3::compute_crvs_normal(k, &chained)?;
    let side = if normal.dot(direction) > 0.0 {
        OffsetDirection::LeftHandSide
    } else {
        OffsetDirection::RightHandSide
    };
    let composite = CompositeCurve::with_curves(3, chained, true, None, None)?;
    for segment in composite.segments() {
        let CurveKind::Ellipse(circle) = segment.curve.kind() else {
            continue;
        };
        if circle.radius() > offset + tol {
            continue;
        }
        let ivl = segment.curve.natural_interval();
        let v = segment.curve.evaluate(k, ivl.min(), 1, true, true)?;
        let (Some(&start), Some(&along)) = (v.first(), v.get(1)) else {
            return Ok(false);
        };
        let along = if segment.same_sense { along } else { -along };
        // the arc turns with the section (and shrinks with it) where its centre is on the
        // section's side of it
        let inward = normal.cross(along);
        if (circle.position().origin() - start).dot(inward) > 0.0 {
            return Ok(false);
        }
    }
    let far = composite.create_trimmed_offsets(
        k,
        side,
        &OffsetParams {
            xsect_tol_3d: tol,
            approx_tol_3d: 0.001 * tol,
            plane_normal: direction,
            corner: OffsetCornerType::LinearExtension,
            trim_results: true,
            offset_distance: offset,
            match_parameterization: false,
        },
    )?;
    for (i, segment) in composite.segments().iter().enumerate() {
        let pieces: Vec<_> = far
            .iter()
            .filter(|piece| {
                piece
                    .attribute
                    .is_some_and(|map| !map.corner_offset && usize::try_from(map.curve) == Ok(i))
            })
            .collect();
        let [piece] = pieces.as_slice() else {
            return Ok(false);
        };
        if !matches!(segment.curve.kind(), CurveKind::Ellipse(_)) {
            let a = segment.curve.ends(k)?;
            let z = piece.curve.ends(k)?;
            if (z.end - z.start).dot(a.end - a.start) <= tol * tol {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// For a prismatic hole (`fills == true`), the common unit direction along which all of `walls`
/// run, oriented outward from the planar support face (`dir.dot(up) > 0`).
///
/// Returns `None` when the walls have no single common extrusion direction (such as a conical
/// countersink, whose mouth is carried straight up along `up` by `#40756`), or when that
/// direction runs nearly parallel to the support face.
fn hole_wall_direction(k: &Kernel, b: &Brep, walls: &[FaceId], up: Vec3) -> Result<Option<Vec3>> {
    use crate::blend::carried_face::{plane_normal, wall_support};
    use crate::surface::implicit::AnalyticSupport;
    use crate::surface::surface::SurfaceKind;

    let mut axis: Option<Vec3> = None;
    let mut normals: Vec<Vec3> = Vec::new();
    for &wall in walls {
        let Some(surface) = face::p2::surface(b, wall)? else {
            return Ok(None);
        };
        if let SurfaceKind::SurfOfExtrusion(ext) = surface.kind() {
            let Ok(dir) = ext.extrusion_vector().unitize() else {
                return Ok(None);
            };
            if axis.is_some_and(|a| a.cross(dir).length() > 1e-4) {
                return Ok(None);
            }
            axis = Some(dir);
            continue;
        }
        match wall_support(k, b, wall)? {
            Some(AnalyticSupport::Cylinder { placement, .. }) => {
                let Ok(dir) = placement.z_axis().unitize() else {
                    return Ok(None);
                };
                if axis.is_some_and(|a| a.cross(dir).length() > 1e-4) {
                    return Ok(None);
                }
                axis = Some(dir);
            }
            Some(AnalyticSupport::Plane { placement, .. }) => {
                let Ok(n) = placement.z_axis().unitize() else {
                    return Ok(None);
                };
                normals.push(n);
            }
            Some(
                AnalyticSupport::Cone { .. }
                | AnalyticSupport::Sphere { .. }
                | AnalyticSupport::Torus { .. },
            ) => {
                return Ok(None);
            }
            None => {
                // Only accept planar NURBS/B-spline walls proven planar by their control net;
                // never guess a prismatic direction from sampled normals.
                let Some(n) = plane_normal(k, b, wall, b.tolerance())? else {
                    return Ok(None);
                };
                normals.push(n);
            }
        }
    }
    let dir = if let Some(dir) = axis {
        dir
    } else {
        let mut best: Option<(f64, Vec3)> = None;
        for (i, &a) in normals.iter().enumerate() {
            for &b in normals.iter().skip(i + 1) {
                let cross = a.cross(b);
                let len = cross.length();
                if len > 1e-6 && best.is_none_or(|(best_len, _)| len > best_len) {
                    best = Some((len, cross));
                }
            }
        }
        let Some((_, cross)) = best else {
            return Ok(None);
        };
        let Ok(dir) = cross.unitize() else {
            return Ok(None);
        };
        dir
    };
    if normals.iter().any(|n| n.dot(dir).abs() > 1e-4) {
        return Ok(None);
    }
    let signed = if dir.dot(up) < 0.0 { -dir } else { dir };
    if signed.dot(up) <= 1e-3 {
        return Ok(None);
    }
    Ok(Some(signed))
}

/// `kf_Feature`: a feature on a face a round rolls on: its footprint (an inner loop of the
/// face) and its walls.
#[allow(clippy::struct_excessive_bools)] // independent facts of the one feature
struct Feature {
    /// The face the footprint is an inner loop of.
    support: FaceId,
    /// The face whose rounds can reach it: `support`, or for the mouth of a tube's bore the face
    /// the tube stands on.
    ground: FaceId,
    /// Copies of the footprint's edges.
    rim_curves: Vec<Curve>,
    /// Per edge of the footprint, the wall beyond it.
    rim_walls: Vec<FaceId>,
    /// Its walls are continued from its footprint to the round: a boss's down to a round that
    /// takes material off, a cut's up to one that adds it (`fills`). Otherwise its own walls
    /// meet the round.
    continued: bool,
    /// It stands in the band of concave rounds, which add material over it: only their faces
    /// can reach it. Otherwise only the others can.
    fills: bool,
    /// A boss on a face that is not planar: its walls are not continued down (none in `walls`);
    /// its own walls are in `tilted_walls`.
    on_curved_face: bool,
    /// The faces carried to the round: its own walls in the target, or its continued walls in
    /// the sheet.
    walls: Vec<FaceId>,
    /// Where its walls meet the round.
    creases: Vec<Curve>,
    /// A boss whose walls are not upright: its own walls in the target, which the band
    /// reaches only where the round crosses one of them (nothing is continued from it).
    tilted_walls: Vec<FaceId>,
    /// Its continuation follows an exact common draft, rather than the support's normal.
    tapered: bool,
    /// A hole a concave round fills over: a point of the plane it opens in, that plane's
    /// normal out of the body, and the unit direction along which its walls continue out of that
    /// plane. For a tube and its bore's mouth, the plane the tube stands on (with its normal).
    opens: Option<(Point3, Vec3, Vec3)>,
    /// The mouth of a hole in a boss's top, which goes on up through a round over the boss.
    mouth: bool,
}

impl Feature {
    /// Not the fork's: whether the piece `piece` of a concave round's sheet lies where this
    /// feature stands: inside the pin (in `target`'s material), or straight over the hole or the
    /// tube's bore (in its void just below the face it opens in, or the tube stands on). Read at a
    /// point inside the piece.
    fn covers(&self, k: &Kernel, target: &Brep, sheet: &mut Brep, piece: FaceId) -> Result<bool> {
        let edges = face::p4::edges(sheet, piece, None, false, None)?;
        let mut cut = false;
        for e in edges {
            if edge_along(k, sheet, e, &self.creases, target.tolerance() * 10.0)? {
                cut = true;
                break;
            }
        }
        if !cut {
            return Ok(false);
        }
        let p = face_internal_point(k, sheet, piece)?;
        let in_material = |p: Point3| -> Result<Option<bool>> {
            let read = crate::blend::band_islands::in_material(k, target, &[p])?;
            Ok(read.first().copied().flatten())
        };
        if !self.continued && in_material(p)? == Some(true) {
            return Ok(true);
        }
        let Some((at, up, axis)) = self.opens else {
            return Ok(false);
        };
        let cos_a = axis.dot(up);
        let under = if cos_a > 1e-3 {
            p + axis * (((at - p).dot(up) - UNDER_MOUTH * target.tolerance()) / cos_a)
        } else {
            p + up * ((at - p).dot(up) - UNDER_MOUTH * target.tolerance())
        };
        if in_material(under)? == Some(false) {
            return Ok(true);
        }
        // a hole that ends inside the boss it opens in: the ground under it is solid
        Ok(self.mouth && over_loop(k, &self.rim_curves, axis, p)?)
    }
}

/// Not the fork's: points read along each curve of a hole's mouth in [`over_loop`].
const MOUTH_SAMPLES: u32 = 32;

/// Not the fork's: whether `p` lies straight over or under the inside of the closed loop `rim`
/// makes, seen along `up` (even-odd over the loop's curves read as polylines).
fn over_loop(k: &Kernel, rim: &[Curve], up: Vec3, p: Point3) -> Result<bool> {
    let across = if up.x.abs() < 0.5 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = up.cross(across);
    let v = up.cross(u);
    let mut inside = false;
    for curve in rim {
        let span = curve.natural_interval();
        let mut last: Option<(f64, f64)> = None;
        for i in 0..=MOUTH_SAMPLES {
            let share = f64::from(i) / f64::from(MOUTH_SAMPLES);
            let d = curve.evaluate_point(k, span.evaluate(share))? - p;
            let (x, y) = (d.dot(u), d.dot(v));
            if let Some((x0, y0)) = last {
                if (y0 > 0.0) != (y > 0.0) && x0 - y0 * (x - x0) / (y - y0) > 0.0 {
                    inside = !inside;
                }
            }
            last = Some((x, y));
        }
    }
    Ok(inside)
}

/// Not the fork's: how far under the face a hole opens in [`Feature::covers`] looks for its void,
/// in the body's tolerances: clear of the zone in which a point reads as on that face.
const UNDER_MOUTH: f64 = 100.0;

/// Not the fork's (#26006): the footprint of a boss on a curved face, whose walls are not
/// continued down, or the rim of a sheet's opening (#37539).
struct Footprint<'a> {
    /// The body it is on.
    target: &'a Brep,
    /// The face the footprint is an inner loop of.
    support: FaceId,
    /// Copies of the footprint's edges.
    rim_curves: &'a [Curve],
    /// Points along them, nine to a curve, their ends among them.
    rim_points: &'a [Point3],
}

impl Footprint<'_> {
    /// Whether `sheet_face` reaches the footprint: a point of its rim lies within `tol` of the
    /// face itself (its trimmed area, not its surface continued past its edges), or the face's
    /// rail on the support (an edge of it lying on the support's surface) meets the rim within
    /// `tol`. Run once the face's box meets the rim's.
    fn reached_by(
        &self,
        k: &Kernel,
        sheet: &mut Brep,
        sheet_face: FaceId,
        tol: f64,
    ) -> Result<bool> {
        for &p in self.rim_points {
            if point_on_face(k, sheet, sheet_face, p, tol)?.is_some() {
                return Ok(true);
            }
        }
        for e in face::p4::edges(sheet, sheet_face, None, false, None)? {
            if !edge_on_surface(k, sheet, e, self.target, self.support, tol)? {
                continue;
            }
            let rail = edge::curve(sheet, e)?
                .ok_or_else(|| input_missing(OverflowInput::EdgeCurve))?
                .clone_for_evaluation()?;
            let rail_ivl = edge::interval(sheet, e)?;
            for rim in self.rim_curves {
                let crossings = rail.global_curve_intersect::<NoObject>(
                    k,
                    &rail_ivl,
                    rim,
                    &rim.natural_interval(),
                    tol,
                    &CurveIntersectOptions::default(),
                )?;
                if !crossings.as_slice().is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// Nine points along each of `rim_curves`, their ends among them.
fn points_along(k: &Kernel, rim_curves: &[Curve]) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for rim_curve in rim_curves {
        let ivl = rim_curve.natural_interval();
        for j in 0..=8u32 {
            points.push(rim_curve.evaluate_point(k, ivl.evaluate(f64::from(j) / 8.0))?);
        }
    }
    Ok(points)
}

/// The faces of `b` round the blended edges (along `blended_curves`), up to the edges `stops`:
/// what the blends take off.
fn taken_faces(
    k: &Kernel,
    b: &Brep,
    stops: &BTreeSet<EdgeId>,
    blended_curves: &[Curve],
    tol: f64,
) -> Result<BTreeSet<FaceId>> {
    let mut gone: BTreeSet<FaceId> = BTreeSet::new();
    let mut front: Vec<FaceId> = Vec::new();
    for e in crate::topology::brep::p1::edges(b, None)? {
        if stops.contains(&e) || !edge_along(k, b, e, blended_curves, tol)? {
            continue;
        }
        for f in edge::faces(b, e, None)? {
            if gone.insert(f) {
                front.push(f);
            }
        }
    }
    while let Some(f) = front.pop() {
        for e in face::p4::edges(b, f, None, false, None)? {
            if stops.contains(&e) {
                continue;
            }
            for other in edge::faces(b, e, None)? {
                if gone.insert(other) {
                    front.push(other);
                }
            }
        }
    }
    Ok(gone)
}

/// Not the fork's (#37539): an inner loop of a face that bounds no material: a hole of a sheet,
/// or the foot of a tube standing round one.
struct Opening {
    /// The face it is an inner loop of.
    face: FaceId,
    /// Whether a round's rail lies on that face.
    on_support: bool,
    /// Its edges.
    rim: Vec<EdgeId>,
    /// Copies of them.
    rim_curves: Vec<Curve>,
}

/// The openings of `b`'s faces other than `supports`, the faces the rounds' rails lie on. A band
/// can take such a face too: a strip its round rolled off onto the face beyond, or the corner of
/// an end wall the round's end cuts off.
fn openings_off_the_rails(
    k: &Kernel,
    b: &Brep,
    supports: &[FaceId],
    blended_edges: &[EdgeId],
) -> Result<Vec<Opening>> {
    let mut openings = Vec::new();
    for f in crate::topology::brep::p1::faces(b, None)? {
        if supports.contains(&f) {
            continue;
        }
        for l in face::p2::loops(b, f, false, None)? {
            if loopuse::is_outer_loop(b, l)? {
                continue;
            }
            let rim: Vec<EdgeId> = loopuse::loop_edges(b, l)?.into_iter().flatten().collect();
            if rim.iter().any(|e| blended_edges.contains(e)) {
                continue;
            }
            let mut opening = false;
            let mut rim_curves = Vec::new();
            for &e in &rim {
                opening = opening || !edge_bounds_material_linked(b, e)?;
                rim_curves.push(edge_curve(k, b, e)?);
            }
            if opening {
                openings.push(Opening {
                    face: f,
                    on_support: false,
                    rim,
                    rim_curves,
                });
            }
        }
    }
    Ok(openings)
}

/// Per opening, whether the blends take any of the face beside its rim, read on `trial`, a copy
/// of the target this edits: the rounds' boundary imprinted on the faces it lies on, as a kept
/// round's is, and the pieces round the blended edges found up to it. So each round is judged
/// by its own rail, on a support of any shape. `None` where that does not tell: no piece of
/// the support is taken, or every piece is (a rail that stops short of the face's boundary
/// divides nothing). A face with no rail on it can be taken whole or not at all.
#[allow(clippy::too_many_arguments)] // the target, the sheet and the openings of one question
fn openings_taken(
    k: &mut Kernel,
    trial: &mut Brep,
    sheet: &Brep,
    sheet_faces: &[FaceId],
    blended_edges: &[EdgeId],
    openings: &[Opening],
    tol: f64,
    on_tol: f64,
) -> Result<Vec<Option<bool>>> {
    trial.set_editing_enabled(true);
    let mut blended_curves = Vec::new();
    for &e in blended_edges {
        blended_curves.push(edge_curve(k, trial, e)?);
    }
    let mut boundary: BTreeSet<EdgeId> = BTreeSet::new();
    for &f in sheet_faces {
        for e in face::p4::edges(sheet, f, None, false, None)? {
            if eu1::edge_is_lamina(sheet, e)? {
                boundary.insert(e);
            }
        }
    }
    let mut stops: BTreeSet<EdgeId> = BTreeSet::new();
    let mut pieces: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    for f in crate::topology::brep::p1::faces(trial, None)? {
        let mut on = Vec::new();
        for &e in &boundary {
            if edge_on_surface(k, sheet, e, trial, f, on_tol)? {
                on.push(edge_curve(k, sheet, e)?);
            }
        }
        let mut of_face = vec![f];
        if !on.is_empty() {
            let (new_faces, on_edges) = merge_on_face(k, trial, f, tol, &on, None)?;
            of_face.extend(new_faces);
            stops.extend(on_edges);
        }
        pieces.insert(f, of_face);
    }
    let gone = taken_faces(k, trial, &stops, &blended_curves, tol)?;
    let mut taken = Vec::new();
    for opening in openings {
        let (strip, left): (Vec<FaceId>, Vec<FaceId>) = pieces
            .get(&opening.face)
            .into_iter()
            .flatten()
            .copied()
            .partition(|f| gone.contains(f));
        if opening.on_support && (strip.is_empty() || left.is_empty()) {
            taken.push(None);
            continue;
        }
        let mut reached = false;
        for f in strip {
            for e in face::p4::edges(trial, f, None, false, None)? {
                reached = reached || edge_along(k, trial, e, &opening.rim_curves, on_tol)?;
            }
        }
        taken.push(Some(reached));
    }
    Ok(taken)
}

/// Not the fork's (#37539): whether a band (what lies between a blended edge and its round's
/// rails) reaches one of `openings`: the blends take some of the face beside its rim
/// ([`openings_taken`]), or a round touches it ([`Footprint::reached_by`]). Where the first does
/// not tell, only an opening of a planar support clear of the box of the support's blended edges
/// and rounds is out of the band (on a curved one the strip can bulge out of that box); any other,
/// one of a face with no rail on it included, counts as reached, so none is lost unsaid.
#[allow(clippy::too_many_arguments)] // the target, the sheet and the openings of one question
fn band_reaches_an_opening(
    k: &mut Kernel,
    target: &mut Brep,
    sheet: &mut Brep,
    sheet_faces: &[FaceId],
    reach: &BTreeMap<FaceId, Vec<FaceId>>,
    blended_edges: &[EdgeId],
    openings: &[Opening],
    tol: f64,
    on_tol: f64,
) -> Result<bool> {
    let trial = target.with_rollback_untouched(
        |trial| {
            openings_taken(
                k,
                trial,
                sheet,
                sheet_faces,
                blended_edges,
                openings,
                tol,
                on_tol,
            )
        },
        |_| false,
    );
    let taken = match trial {
        Ok(taken) => taken,
        Err(error) if error.is_unported_or_cancelled() => return Err(error),
        // not told: the boxes below judge
        Err(_) => Vec::new(),
    };
    let mut face_boxes = Vec::new();
    for &f in sheet_faces {
        face_boxes.push((f, face_bounding_box(k, sheet, f, false)?));
    }
    for (i, opening) in openings.iter().enumerate() {
        let told = taken.get(i).copied().flatten();
        if told == Some(true) {
            return Ok(true);
        }
        let support = opening.face;
        let mut rim_box = Extent3d::default();
        for &e in &opening.rim {
            rim_box = rim_box.union(&edge_bounding_box(k, target, e, false)?);
        }
        let rim_points = points_along(k, &opening.rim_curves)?;
        let mut band_box = Extent3d::default();
        for (f, face_box) in &face_boxes {
            if opening.on_support && !reaches(reach, *f, support) {
                continue;
            }
            band_box = band_box.union(face_box);
            let footprint = Footprint {
                target: &*target,
                support,
                rim_curves: &opening.rim_curves,
                rim_points: &rim_points,
            };
            if !face_box.are_disjoint(&rim_box, on_tol)
                && footprint.reached_by(k, sheet, *f, on_tol)?
            {
                return Ok(true);
            }
        }
        if told.is_some() {
            continue;
        }
        if !opening.on_support {
            return Ok(true);
        }
        for &e in blended_edges {
            if edge::faces(target, e, None)?.contains(&support) {
                band_box = band_box.union(&edge_bounding_box(k, target, e, false)?);
            }
        }
        let surface = face::p2::surface(target, support)?
            .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
        if plane_of(k, surface)?.is_none() || !band_box.are_disjoint(&rim_box, on_tol) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not the fork's: a rail of a round on the face a boss stands on, and the edge the round blends:
/// the band is the strip of the face between the two.
struct Rail {
    curve: Curve,
    edge: EdgeId,
}

/// Not the fork's: the rails on `support` of the sheet faces `rounds`, each with the edge of
/// `target` its round blends: the edges of those faces lying on the support's surface within
/// `tol`.
fn rails_on(
    k: &Kernel,
    sheet: &Brep,
    rounds: &[(FaceId, EdgeId)],
    target: &Brep,
    support: FaceId,
    tol: f64,
) -> Result<Vec<Rail>> {
    let mut rails = Vec::new();
    for &(f, blended) in rounds {
        for e in face::p4::edges(sheet, f, None, false, None)? {
            if edge_on_surface(k, sheet, e, target, support, tol)? {
                rails.push(Rail {
                    curve: edge_curve(k, sheet, e)?,
                    edge: blended,
                });
            }
        }
    }
    Ok(rails)
}

/// Not the fork's: whether the footprint `rim_curves` on `support` stays out of the bands of
/// `rails`, touching them at most. Each curve is cut where it meets a rail (within `on_tol`) and
/// at eighths of its interval, and no cut, nor the point half way between two, may lie further
/// than `tol` past a rail. Off its meetings a curve is on one side. Along a stretch that meets the
/// rail it is within `on_tol` of it, so between the points read it lies at most that far past it,
/// and the finished body's check judges what that leaves. `false` where a side cannot be told.
fn clear_of_bands(
    k: &Kernel,
    target: &mut Brep,
    support: FaceId,
    rim_curves: &[Curve],
    rails: &[Rail],
    tol: f64,
    on_tol: f64,
) -> Result<bool> {
    for rim in rim_curves {
        let ivl = rim.natural_interval();
        let mut cuts: Vec<f64> = (0..=8u32)
            .map(|j| ivl.evaluate(f64::from(j) / 8.0))
            .collect();
        for rail in rails {
            let meetings = rail.curve.global_curve_intersect::<NoObject>(
                k,
                &rail.curve.natural_interval(),
                rim,
                &ivl,
                on_tol,
                &CurveIntersectOptions::default(),
            )?;
            for meeting in meetings.as_slice() {
                // (a single point's `end` is unused: a cut more, or one off the curve, left out)
                for t in [meeting.start.param(1)?, meeting.end.param(1)?] {
                    if (ivl.min()..=ivl.max()).contains(&t) {
                        cuts.push(t);
                    }
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let halves: Vec<f64> = cuts
            .iter()
            .zip(cuts.iter().skip(1))
            .map(|(a, b)| 0.5 * (a + b))
            .collect();
        for t in cuts.into_iter().chain(halves) {
            let p = rim.evaluate_point(k, t)?;
            if !out_of_bands(k, target, support, p, rails, tol, on_tol)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Not the fork's: whether the point `p` of `support` is on a rail within `tol`, or lies off the
/// nearest one on the side away from the edge its round blends: both sides read along the
/// support, square to the rail. `false` where the way to `p` or to the edge is more than 60
/// degrees off that direction, which tells no side.
fn out_of_bands(
    k: &Kernel,
    target: &mut Brep,
    support: FaceId,
    p: Point3,
    rails: &[Rail],
    tol: f64,
    on_tol: f64,
) -> Result<bool> {
    let mut nearest: Option<(f64, f64, &Rail)> = None;
    for rail in rails {
        let dropped = rail.curve.drop_point(
            k,
            &rail.curve.natural_interval(),
            p,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success {
            return Ok(false);
        }
        if nearest
            .as_ref()
            .is_none_or(|(gap, _, _)| dropped.distance < *gap)
        {
            nearest = Some((dropped.distance, dropped.parameter, rail));
        }
    }
    let Some((gap, t, rail)) = nearest else {
        return Ok(false);
    };
    if gap <= tol {
        return Ok(true);
    }
    let at = rail.curve.evaluate(k, t, 1, false, true)?;
    let &[q, along, ..] = at.as_slice() else {
        return Ok(false);
    };
    let Some(uv) = face_parameters_at_point(k, target, support, q, on_tol)? else {
        return Ok(false);
    };
    let normal = face::p2::surface(target, support)?
        .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?
        .evaluate_normal(k, uv, Side::Right, Side::Right)?;
    let across = normal.cross(along);
    let edge = edge_closest_point(k, target, rail.edge, q)?.closest.point;
    // the cosine of the angle from `across` to the way from the rail to `to`
    let cosine = |to: Point3| {
        let way = to - q;
        way.dot(across) / (way.length() * across.length())
    };
    let (to_edge, to_point) = (cosine(edge), cosine(p));
    Ok(to_edge.abs() >= 0.5 && to_point.abs() >= 0.5 && to_edge * to_point < 0.0)
}

/// Not the fork's (#22144): per sheet face, the faces its round rolls on. A round is the
/// sheet's faces joined by edges to a solver's own faces, and rolls on the faces that solver's
/// rails lie on (on every such solver's, where one round holds several). A round's faces are left
/// out where it holds no solver's own face, or a solver none of whose rails is known (no
/// constant-section geometry): what it rolls on is not known, so every feature may reach it,
/// as in the fork.
fn round_supports(
    sheet: &Brep,
    rounds: &[(Vec<FaceId>, Vec<FaceId>)],
) -> Result<BTreeMap<FaceId, Vec<FaceId>>> {
    let mut component: BTreeMap<FaceId, usize> = BTreeMap::new();
    let mut count = 0usize;
    for start in crate::topology::brep::p1::faces(sheet, None)? {
        if component.contains_key(&start) {
            continue;
        }
        component.insert(start, count);
        let mut front = vec![start];
        while let Some(f) = front.pop() {
            for e in face::p4::edges(sheet, f, None, false, None)? {
                for other in edge::faces(sheet, e, None)? {
                    if let std::collections::btree_map::Entry::Vacant(slot) = component.entry(other)
                    {
                        slot.insert(count);
                        front.push(other);
                    }
                }
            }
        }
        count += 1;
    }
    let mut rolls_on: BTreeMap<usize, Vec<FaceId>> = BTreeMap::new();
    let mut unknown: BTreeSet<usize> = BTreeSet::new();
    for (own, supports) in rounds {
        for f in own {
            let Some(&c) = component.get(f) else {
                continue;
            };
            if supports.is_empty() {
                unknown.insert(c);
                continue;
            }
            let on = rolls_on.entry(c).or_default();
            for &s in supports {
                if !on.contains(&s) {
                    on.push(s);
                }
            }
        }
    }
    Ok(component
        .into_iter()
        .filter(|(_, c)| !unknown.contains(c))
        .filter_map(|(f, c)| rolls_on.get(&c).map(|on| (f, on.clone())))
        .collect())
}

/// Not the fork's: the sheet's faces in the rounds that add material: those joined by edges to
/// the own faces of solvers whose edges are `concave`, and to no other solver's. `rounds` as
/// [`round_supports`] takes them.
fn filling_faces(
    sheet: &Brep,
    rounds: &[(Vec<FaceId>, Vec<FaceId>)],
    concave: &[bool],
) -> Result<BTreeSet<FaceId>> {
    let mut filling: BTreeSet<FaceId> = BTreeSet::new();
    if !concave.contains(&true) {
        return Ok(filling);
    }
    // the convex rounds' own faces last, so a round of both kinds is taken as before
    for adds in [true, false] {
        for ((own, _), _) in rounds.iter().zip(concave).filter(|(_, c)| **c == adds) {
            let mut front = own.clone();
            let mut seen: BTreeSet<FaceId> = own.iter().copied().collect();
            while let Some(f) = front.pop() {
                if adds {
                    filling.insert(f);
                } else {
                    filling.remove(&f);
                }
                for e in face::p4::edges(sheet, f, None, false, None)? {
                    for other in edge::faces(sheet, e, None)? {
                        if seen.insert(other) {
                            front.push(other);
                        }
                    }
                }
            }
        }
    }
    Ok(filling)
}

/// Not the fork's: within this angle (radians, half a degree, the solvers' angular tolerance) of
/// each other's normals two faces meet smoothly.
const SMOOTH: f64 = crate::math::PI / 360.0;

/// Not the fork's: whether a face of the feature meets its support smoothly somewhere along
/// `rim` (a pin with a rounded foot, a hole with a rounded mouth): its rim then tells neither a
/// boss from a cut nor which way its walls go.
fn smooth_rim(k: &Kernel, b: &mut Brep, rim: &[EdgeId]) -> Result<bool> {
    for &e in rim {
        if chamfer_side::wedge_at_middle(k, b, e)? <= SMOOTH {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not the fork's: the most faces a boss inside a concave round's band has cut the round: a
/// small feature's. One of more is cut by the faces at its foot alone.
const MOST_FEATURE_FACES: usize = 64;

/// Not the fork's: every face of the feature standing on `support` whose faces at its foot are
/// `walls` (its sides and its top), or `walls` alone where it has more than
/// [`MOST_FEATURE_FACES`] or runs on into the rest of the body.
fn feature_faces(b: &Brep, support: FaceId, walls: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut found = walls.to_vec();
    let mut next = 0;
    while let Some(&f) = found.get(next) {
        next += 1;
        for e in face::p4::edges(b, f, None, false, None)? {
            for other in edge::faces(b, e, None)? {
                if other != support && !found.contains(&other) {
                    found.push(other);
                }
            }
        }
        if found.len() > MOST_FEATURE_FACES {
            return Ok(walls.to_vec());
        }
    }
    Ok(found)
}

/// Not the fork's: a loop of a face judged as a feature's footprint.
#[derive(Clone)]
struct Site {
    /// The face the loop is an inner loop of.
    support: FaceId,
    /// The face whose rounds can reach the feature ([`Feature::ground`]).
    ground: FaceId,
    /// The loop's edges.
    rim: Vec<EdgeId>,
    /// Judged against the rounds that add material ([`Feature::fills`]).
    fills: bool,
    /// For the mouth of a tube's bore, a point of the plane the tube stands on and its normal.
    stands_on: Option<(Point3, Vec3, Vec3)>,
}

/// Not the fork's: a boss or a hole in the width of a concave round that keeps a tube, which the
/// round must not take out: the tube itself, whose outside can touch the round's edge without
/// cutting it while its bore is cut, and what stands beside it and is not kept with it.
struct Standing {
    /// A boss, else a hole.
    boss: bool,
    /// Its faces (a boss's outside, not its bore's), and the pieces the round's edges cut them in.
    faces: BTreeSet<FaceId>,
    /// Those of a boss's faces that a hole which is not kept opens in ([`holed`]).
    holed: BTreeSet<FaceId>,
}

/// Not the fork's: which of `faces`, a boss's, have an inner loop that is no smaller boss's foot
/// (not every edge of it is concave): a hole opens there. A round over the whole boss would fill it.
fn holed(k: &Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<BTreeSet<FaceId>> {
    let mut found = BTreeSet::new();
    for &f in faces {
        for l in face::p2::loops(b, f, false, None)? {
            if loopuse::is_outer_loop(b, l)? {
                continue;
            }
            let edges: Vec<EdgeId> = loopuse::loop_edges(b, l)?.into_iter().flatten().collect();
            for e in edges {
                if !is_concave_edge(k, b, e)? {
                    found.insert(f);
                }
            }
        }
    }
    Ok(found)
}

/// Not the fork's: about how many points of the faces a round takes [`points_on`] reads, and the
/// most and the fewest along one edge.
const STANDING_POINTS: usize = 256;
const MOST_ALONG: usize = 16;
const FEWEST_ALONG: usize = 2;

/// Not the fork's: points of `faces`: along each edge between two of them, or the two sides of one
/// (its ends left out), and one inside each face where it can be read. An edge they share with
/// another face is left out: the round may end there.
fn points_on(k: &Kernel, b: &mut Brep, faces: &BTreeSet<FaceId>) -> Result<Vec<Point3>> {
    let mut edges = BTreeSet::new();
    let mut points = Vec::new();
    for &f in faces {
        for e in face::p4::edges(b, f, None, false, None)? {
            if edge::faces(b, e, None)?.iter().all(|g| faces.contains(g)) {
                edges.insert(e);
            }
        }
        match face_internal_point(k, b, f) {
            Ok(p) => points.push(p),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    let each = STANDING_POINTS
        .checked_div(edges.len())
        .unwrap_or(0)
        .clamp(FEWEST_ALONG, MOST_ALONG);
    for e in edges {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let span = edge::interval(b, e)?;
        for i in 0..each {
            #[allow(clippy::cast_precision_loss)] // at most MOST_ALONG
            let share = (i as f64 + 0.5) / each as f64;
            points.push(curve.evaluate_point(k, span.evaluate(share))?);
        }
    }
    Ok(points)
}

/// Not the fork's: the faces across `rim` from `support`, each once.
fn faces_across(b: &Brep, support: FaceId, rim: &[EdgeId]) -> Result<Vec<FaceId>> {
    let mut across = Vec::new();
    for &e in rim {
        for f in edge::faces(b, e, None)? {
            if f != support && !across.contains(&f) {
                across.push(f);
            }
        }
    }
    Ok(across)
}

/// Not the fork's: whether the feature on `support` with the footprint `rim` is no island
/// ([`crate::blend::band_islands::island`]) that a round's caller watches, so that only this
/// step can keep it. That says nothing of how the feature is joined to the body, for it is so in
/// two cases:
///
/// - it runs on into the rest of the body (a tube, whose bore goes on through the floor; a
///   pillar up to a ceiling; a hole right through). The faces the rails enclose then have no end
///   at the feature: from the band over the tube's wall, its top, and down its bore they come out
///   past the rails, and the merge refuses the trim;
/// - it has more faces than the caller's search takes. The caller, which looks with the same
///   search, doesn't see such a boss, and a round that drops it would pass.
fn unwatched(
    b: &Brep,
    support: FaceId,
    rim: &[EdgeId],
    rolled_on: &BTreeSet<FaceId>,
) -> Result<bool> {
    let Some(&start) = faces_across(b, support, rim)?.first() else {
        return Ok(false);
    };
    Ok(
        crate::blend::band_islands::island(b, &BTreeSet::from([support]), start, rolled_on)?
            .is_none(),
    )
}

/// Not the fork's: a tube's faces that can cut a round over its foot, and the mouths of the holes
/// in them: from `walls` (at its foot on `support`) over its shoulders and its top, stopping at
/// each hole (an inner loop whose edges are all sharp and convex), given as the face it opens in
/// and its edges. `walls` alone where the feature has more than [`MOST_FEATURE_FACES`] besides them, or
/// runs on into a face of `rolled_on` otherwise than through a hole (a pillar up to a ceiling).
#[allow(clippy::type_complexity)] // faces, and each mouth as a face and its edges
fn tube_faces(
    k: &Kernel,
    b: &mut Brep,
    support: FaceId,
    walls: &[FaceId],
    rolled_on: &BTreeSet<FaceId>,
) -> Result<(Vec<FaceId>, Vec<(FaceId, Vec<EdgeId>)>)> {
    let mut found = walls.to_vec();
    let mut mouths = Vec::new();
    let mut next = 0;
    while let Some(&f) = found.get(next) {
        next += 1;
        for l in face::p2::loops(b, f, false, None)? {
            let edges: Vec<EdgeId> = loopuse::loop_edges(b, l)?.into_iter().flatten().collect();
            if !loopuse::is_outer_loop(b, l)? && !edges.is_empty() {
                let mut hole = !smooth_rim(k, b, &edges)?;
                for &e in &edges {
                    hole = hole && !is_concave_edge(k, b, e)?;
                }
                if hole {
                    mouths.push((f, edges));
                    continue;
                }
            }
            for other in faces_across(b, f, &edges)? {
                if other == support || found.contains(&other) {
                    continue;
                }
                if rolled_on.contains(&other) || found.len() >= walls.len() + MOST_FEATURE_FACES {
                    return Ok((walls.to_vec(), Vec::new()));
                }
                found.push(other);
            }
        }
    }
    Ok((found, mouths))
}

/// Not the fork's: whether one of `creases` ends where neither another of them, nor its own other
/// end, nor an edge of the faces `on` is within `tol`: the creases don't part those faces there.
fn ends_in_the_open(
    k: &Kernel,
    b: &Brep,
    on: &[FaceId],
    creases: &[Curve],
    tol: f64,
) -> Result<bool> {
    let mut ends = Vec::new();
    for curve in creases {
        let ivl = curve.natural_interval();
        ends.push(curve.evaluate_point(k, ivl.min())?);
        ends.push(curve.evaluate_point(k, ivl.max())?);
    }
    for (i, &p) in ends.iter().enumerate() {
        let mut others = ends.iter().enumerate().filter(|&(j, _)| j != i);
        if others.any(|(_, q)| q.distance(p) <= tol) {
            continue;
        }
        let mut at_an_edge = false;
        for &f in on {
            for e in face::p4::edges(b, f, None, false, None)? {
                at_an_edge = at_an_edge
                    || closest_point(k, b, e, p)?.is_some_and(|near| near.distance <= tol);
            }
        }
        if !at_an_edge {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `sheet_face` can reach a feature on `support`: its round rolls on `support`, or it is
/// in no solver's round ([`round_supports`]). A feature stands in a round's band only on a face
/// that round rolls on; a boss's walls continued down through the body meet the rounds of other
/// chains too, where no band of theirs is (#22144).
fn reaches(supports: &BTreeMap<FaceId, Vec<FaceId>>, sheet_face: FaceId, support: FaceId) -> bool {
    supports
        .get(&sheet_face)
        .is_none_or(|on| on.contains(&support))
}

/// Whether `sheet_face`'s round rolls on `wall`, a face of the target ([`round_supports`] of the
/// faces each round rolls on, those it rolls onto partway along its edge included).
/// A round is tangent to each face it rolls on along its rail and lies on the ball's side of
/// it: the two surfaces touch along the rail and cross nowhere in the band, so the round makes
/// no crease on such a wall. A cut whose wall the round rolls on (the far rim of a hole drilled
/// through a cylinder, the round on its near rim) is not in the band; intersecting the round
/// with that wall is the tangent surface intersection, whose whole result is the rail.
fn rolls_on(tangent_to: &BTreeMap<FaceId, Vec<FaceId>>, sheet_face: FaceId, wall: FaceId) -> bool {
    tangent_to
        .get(&sheet_face)
        .is_some_and(|on| on.contains(&wall))
}

/// The edit-notification reference of a new edge's curve in `b`.
fn curve_ref_of(serial: Option<u64>) -> impl Fn(EdgeId, i64) -> ObjectRef {
    move |e: EdgeId, kind: i64| ObjectRef {
        key: match serial {
            Some(s) => crate::topology::brep::p3::topology_ref(s, EntityRef::Edge(e)).key,
            None => loopuse::notify_ref(EntityRef::Edge(e)).key,
        },
        type_code: kind,
    }
}

/// `MergeCurvesOnSurface` of `curves` on the face: the new faces and the curves' edges.
fn merge_on_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    tol: f64,
    curves: &[Curve],
    through: Option<Surface>,
) -> Result<(Vec<FaceId>, Vec<EdgeId>)> {
    let mut owned = curves.to_vec();
    with_kernel_callbacks(k, b, |k, b, env| {
        let curve_ref = curve_ref_of(b.notify_serial());
        crate::topology::brep::p10::merge_curves_on_surface_through_surface(
            k, b, env, &curve_ref, f, tol, &mut owned, None, through,
        )
    })
}

/// A boss's walls continued down: `profile` (its footprint's rim curves, in halves) swept by
/// `distance` along `direction`, as faces of `sheet`; the new faces.
///
/// Not the fork's (#2404): the fork sweeps them in the sheet itself. The sweep ends by
/// stitching the body it builds in (`StitchAndOrient`, whose second pass runs at twenty
/// times the first while laminar edges are left), so there it also glued the sheet's own
/// edges to the walls': the round's rail to a wall's top edge, the footprint, where the rail
/// ran within that of it (a round leaving a 0.001 wide annulus of top round a boss, #2404).
/// When the band did not reach the boss, the walls were deleted and the rail with them. Here
/// the walls are swept in a body of their own, at the sheet's tolerance, so the sweep
/// stitches only them, and are copied into the sheet with the topology between them.
fn sweep_walls(
    k: &mut Kernel,
    sheet: &mut Brep,
    profile: Vec<Curve>,
    direction: Vec3,
    distance: f64,
) -> Result<Vec<FaceId>> {
    let mut walls = crate::topology::brep::p3::new_brep(
        k,
        crate::geom::tol::USE_DEFAULT,
        crate::geom::tol::USE_DEFAULT,
    )?;
    crate::topology::brep::p2::set_tolerance(k, &mut walls, sheet.tolerance(), false, true)?;
    let mut sweep = PrimitiveCreation::new(walls.infinite_region(), 0, true);
    sweep.create_linear_sweep(k, &mut walls, profile, direction, distance, false)?;
    let faces = crate::topology::brep::p1::faces(&walls, None)?;
    // the copy leaves the sheet open to editing as it was: it is edited on below
    let editing = sheet.editing_enabled();
    let copied =
        crate::blend::feature_executive::copy_faces_carrying(k, &mut walls, &faces, sheet, true);
    sheet.set_editing_enabled(editing);
    let (made, all) = copied?;
    if !all || made.len() != faces.len() {
        return Err(not_built(KeepStop::WallsNotAllCopied));
    }
    Ok(made)
}

/// The exact draft continuation, built apart from the sheet just as `sweep_walls` is.
fn sweep_tapered_walls(
    k: &mut Kernel,
    sheet: &mut Brep,
    profile: &[Curve],
    direction: Vec3,
    distance: f64,
    angle: f64,
) -> Result<Vec<FaceId>> {
    use crate::curve::composite_curve::OffsetCornerType;
    use crate::sweep::api_brep::{create_taper_extrude_matching, EdgeMatching, TaperExtrude};

    let refs: Vec<_> = profile.iter().map(Some).collect();
    let mut walls = match create_taper_extrude_matching(
        k,
        &refs,
        direction,
        distance,
        angle.to_degrees(),
        0,
        OffsetCornerType::CurveExtension,
        EdgeMatching::Exact,
    )? {
        TaperExtrude::Solid(walls) => walls,
        TaperExtrude::Refused(_) => return Err(not_built(KeepStop::TaperNotContinued)),
    };
    let faces = crate::topology::brep::p1::faces(&walls, None)?;
    let editing = sheet.editing_enabled();
    let copied =
        crate::blend::feature_executive::copy_faces_carrying(k, &mut walls, &faces, sheet, true);
    sheet.set_editing_enabled(editing);
    let (made, all) = copied?;
    if !all || made.len() != faces.len() {
        return Err(not_built(KeepStop::WallsNotAllCopied));
    }
    Ok(made)
}

/// `DeleteFace(face, TRUE)`.
fn delete(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    with_kernel_callbacks(k, b, |k, b, env| {
        let mut marks = Marks::default();
        delete_face(
            k,
            b,
            env,
            &mut marks,
            f,
            DeleteFaceOptions {
                delete_edges_vertices: true,
                ..DeleteFaceOptions::default()
            },
        )
    })
    .map(drop)
}

/// The face's domain from its trim curves (`CalculateUVDomainFromUVTrimCurves`, `SetUVDomain`).
fn domain_from_trims(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    let found = face::p1::calculate_uv_domain_from_uv_trim_curves(k, b, f, true, false, false)?;
    face::p2::set_uv_domain(b, f, &found.domain)
}

/// The owner of each face's surface, edge's curve and edge use's UV trim curve in `b`, with
/// the producer key recorded for it.
type GeometryOwners = Vec<(EntityRef, Option<ObjectRef>, Option<ObjectRef>)>;

/// [`GeometryOwners`] of `b`.
fn geometry_owners(b: &Brep) -> Result<GeometryOwners> {
    let mut out = Vec::new();
    for f in b.faces().ids() {
        let owner = b.face(f)?.surface.as_ref().and_then(Surface::owner);
        let e = EntityRef::Face(f);
        out.push((e, owner, b.geometry_owner_key(e)));
    }
    for x in b.edges().ids() {
        let owner = b.edge(x)?.curve.as_ref().and_then(Curve::owner);
        let e = EntityRef::Edge(x);
        out.push((e, owner, b.geometry_owner_key(e)));
    }
    for eu in b.edgeuses().ids() {
        let owner = b.edgeuse(eu)?.uv_trim_curve.as_ref().and_then(Curve::owner);
        let e = EntityRef::Edgeuse(eu);
        out.push((e, owner, b.geometry_owner_key(e)));
    }
    Ok(out)
}

/// Gives the geometry of `b`'s entities that are still there the owners `built` recorded
/// (not in the fork, whose owners are pointers): the edits of a step that kept nothing (a
/// boss's walls swept into the sheet and deleted) rebind the sheet's geometry to the owners
/// its naming scheme gives (`kernel_named_edit`), which a target named the same way also
/// gives its own, and the merge refuses an owner two bodies resolve (#2370).
fn restore_geometry_owners(b: &mut Brep, built: &GeometryOwners) -> Result<()> {
    for &(e, owner, key) in built {
        match e {
            EntityRef::Face(f) => {
                let Ok(face) = b.face_mut(f) else { continue };
                let Some(surface) = face.surface.as_mut() else {
                    continue;
                };
                if surface.owner() == owner {
                    continue;
                }
                surface.set_owner(owner);
                b.set_geometry_owner_key(e, key);
                b.sync_face_surface_tolerance(f)?;
            }
            EntityRef::Edge(x) => {
                let Ok(edge) = b.edge_mut(x) else { continue };
                let Some(curve) = edge.curve.as_mut() else {
                    continue;
                };
                if curve.owner() == owner {
                    continue;
                }
                curve.set_owner(owner, None);
                b.set_geometry_owner_key(e, key);
            }
            EntityRef::Edgeuse(eu) => {
                let Ok(edgeuse) = b.edgeuse_mut(eu) else {
                    continue;
                };
                let Some(curve) = edgeuse.uv_trim_curve.as_mut() else {
                    continue;
                };
                if curve.owner() == owner {
                    continue;
                }
                curve.set_owner(owner, None);
                b.set_geometry_owner_key(e, key);
            }
            _ => {}
        }
    }
    Ok(())
}

/// What the refusals say.
const NOT_UPRIGHT: &str = "Fillet Error: a boss inside a round's band, kept, whose walls are not upright to a planar face it stands on (its walls continued are not built yet)";
const ON_CURVED_FACE: &str = "Fillet Error: a boss inside a round's band, kept, standing on a curved face (its walls continued down a curved face are not built yet)";
const SHEET_OPENING: &str = "Fillet Error: a hole in a surface reaches into the blend's band (a hole there is not kept yet)";
const NO_ROUND: &str = "Fillet Error: a kept boss's wall continued down meets no round";
const NOT_CLOSED: &str = "Fillet Error: a round kept round a feature does not close on the body (its rails and creases enclose no part of it)";
const FEATURE_LOST: &str =
    "Fillet Error: a round kept round a tube would take out the tube, or a boss or hole beside it";
const NOT_SEWN: &str =
    "Fillet Error: a round kept round a feature does not sew into the body along its rails and creases";

impl FilletSession<'_> {
    /// Not the fork's: the refusal of a round that would take out a tube or what is beside it.
    fn feature_lost(&mut self) -> SolidError {
        self.note_keep_refusal(FilletErrorType::BadMerge, FEATURE_LOST);
        not_built(KeepStop::FeatureLost)
    }

    /// The refusal of a kept boss whose walls lean over the band.
    fn not_upright(&mut self) -> SolidError {
        self.note_keep_refusal(FilletErrorType::NotExact, NOT_UPRIGHT);
        not_built(KeepStop::WallsNotUpright)
    }

    /// Not the fork's (#26006): the refusal of a kept boss on a curved face that a round
    /// reaches.
    fn boss_on_curved_face(&mut self) -> SolidError {
        self.note_keep_refusal(FilletErrorType::NotExact, ON_CURVED_FACE);
        not_built(KeepStop::BossOnCurvedFace)
    }

    /// Not the fork's (#37539): the refusal of a sheet's opening that a band reaches.
    fn sheet_opening_in_band(&mut self) -> SolidError {
        self.note_keep_refusal(FilletErrorType::NotExact, SHEET_OPENING);
        not_built(KeepStop::SheetOpeningInBand)
    }

    /// The fork's `SmFilletExecutive::KeepFeaturesInBands` (`eb883ad`): trim the rounds in place
    /// round the features their bands reach, and sew them into the target.
    ///
    /// `Ok(false)`, and nothing is changed, when no band reaches a feature: the fillet is
    /// merged as before. Refused: a boss whose walls aren't upright to a planar face it stands
    /// on (`NotExact`), a sheet whose boundary doesn't close on the body (`BadMerge`). A
    /// refusal leaves the target as it was.
    ///
    /// # Errors
    /// The refusals as `SM_ERR`, each a [`BlendFailure::KeptFeatureNotBuilt`] naming why
    /// ([`KeepStop`]); a face or edge read without its geometry,
    /// [`BlendFailure::OverflowInputMissing`]; those of the steps.
    pub(super) fn keep_features_in_bands(&mut self, k: &mut Kernel) -> Result<bool> {
        crate::profile::profile_scope!(k, "blend::session::keep_features");
        // a snapshot, not a clone: the target put back must still own its geometry
        // (#2715; a clone's surfaces have no owner, so the caller's body would save none)
        let saved = self.objects.target.snapshot()?;
        let result = self.keep_features_steps(k);
        if result.is_err() {
            self.objects.target.restore(saved);
        }
        result
    }

    #[allow(clippy::too_many_lines)] // one fork routine
    fn keep_features_steps(&mut self, k: &mut Kernel) -> Result<bool> {
        let sheet_tol = self
            .objects
            .intermediate
            .as_ref()
            .ok_or_else(|| null_defect(INTERMEDIATE))?
            .tolerance();
        let solvers = self.executive.solvers.clone();

        let mut tol = sheet_tol;
        // the faces the rounds roll on, and the blended edges: a loop holding one is the round's
        // own edge (a branch's saddle on a pipe), not a feature's footprint
        let mut supports: Vec<FaceId> = Vec::new();
        let mut blended_edges: Vec<EdgeId> = Vec::new();
        // per solver, its own faces in the sheet and the faces its rails lie on (#22144)
        let sheet_key = self
            .objects
            .intermediate
            .as_ref()
            .and_then(Brep::notify_serial)
            .map(|serial| {
                crate::topology::brep::p3::topology_ref(
                    serial,
                    EntityRef::Brep(crate::topology::BrepId::from_index(0)),
                )
                .key
            });
        let mut rounds: Vec<(Vec<FaceId>, Vec<FaceId>)> = Vec::new();
        // the same with the faces it rolls onto partway along its edge as well: all that the
        // round is tangent to (`rolls_on`)
        let mut tangents: Vec<(Vec<FaceId>, Vec<FaceId>)> = Vec::new();
        // not the fork's: whether each solver makes a chamfer
        let mut chamfers: Vec<bool> = Vec::new();
        // not the fork's: whether each round rests on two sharp far edges
        let mut on_two_edges: Vec<bool> = Vec::new();
        for &solver in &solvers {
            let FilletObject::Solver(id) = solver else {
                return Err(invalid("object is not a solver"));
            };
            let base = self.objects.solver(id)?.base();
            tol = smos_max(tol, base.approx_tol_3d);
            let eu = base.edgeuse(0)?.ok_or_else(|| null_defect(SOLVER_EDGE))?;
            blended_edges
                .push(eu1::edge(self.objects.target, eu)?.ok_or_else(|| null_defect(SOLVER_EDGE))?);
            let (mut own, mut rolls_on, mut tangent_to) = (Vec::new(), Vec::new(), Vec::new());
            for &g in &base.fillet_geoms {
                let geom = self.objects.pseudo.geom(g)?;
                if let Some(FilletSurfaceStorage::ManagedFace { body, face }) = geom.fillet_surface
                {
                    if Some(body.key) == sheet_key {
                        own.push(face);
                    }
                }
                let whole = match geom.fillet_geom_type() {
                    FilletGeomType::Default => true,
                    FilletGeomType::TangentRollover => false,
                    _ => continue,
                };
                for ii in 0..2 {
                    let Some(rail) = geom.rail(ii) else { continue };
                    let Some(f) = self.objects.pseudo.fillet_edge(rail)?.original_face() else {
                        continue;
                    };
                    if !tangent_to.contains(&f) {
                        tangent_to.push(f);
                    }
                    if !whole {
                        continue;
                    }
                    if !supports.contains(&f) {
                        supports.push(f);
                    }
                    if !rolls_on.contains(&f) {
                        rolls_on.push(f);
                    }
                }
            }
            tangents.push((own.clone(), tangent_to));
            rounds.push((own, rolls_on));
            on_two_edges.push(base.rolled_edges.iter().all(Option::is_some));
            chamfers.push(
                base.fsg
                    .as_ref()
                    .map(FilletSurfaceGenerator::fillet_surface_generator_type)
                    == Some(FilletSurfaceGeneratorType::Linear),
            );
        }
        // not the fork's: whether each round adds material (its edge is concave). A chamfer is
        // not asked unless its caller wants every feature kept: over a tube its caller cuts the
        // half-space it takes, which keeps the bosses and holes beside the tube too
        let mut concave = vec![false; blended_edges.len()];
        for ((adds, &e), &chamfer) in concave.iter_mut().zip(&blended_edges).zip(&chamfers) {
            if chamfer && !self.executive.options.keep_in_fills {
                continue;
            }
            *adds = match is_concave_edge(k, self.objects.target, e) {
                Ok(is) => is,
                // read for tubes alone, an edge that cannot be told leaves the round as it was
                Err(e) if self.executive.options.keep_in_fills || e.is_unported_or_cancelled() => {
                    return Err(e);
                }
                Err(_) => false,
            };
        }
        // not the fork's: a concave round resting on the far edges of both faces beside its edge
        // covers those faces whole, and its rails name the faces beyond. What stands on the
        // covered faces is in its band all the same.
        for (((_, rolls_on), &e), _) in rounds
            .iter_mut()
            .zip(&blended_edges)
            .zip(concave.iter().zip(&on_two_edges))
            .filter(|(_, (&adds, &on_both))| adds && on_both)
        {
            for f in edge::faces(self.objects.target, e, None)? {
                if !supports.contains(&f) {
                    supports.push(f);
                }
                if !rolls_on.contains(&f) {
                    rolls_on.push(f);
                }
            }
        }
        let on_tol = 10.0 * tol;
        // A crease off a planar wall is exact; any other is fitted, within a tenth of the
        // fillet's tolerance, as the fillet's own fitted sections are.
        let crease_tol = 0.1 * tol;

        let mut sheet = self
            .objects
            .intermediate
            .take()
            .ok_or_else(|| null_defect(INTERMEDIATE))?;
        // the owners of the sheet's geometry as built, given back when no feature is kept
        // (#2370)
        let built = geometry_owners(&sheet)?;
        let filling = filling_faces(&sheet, &rounds, &concave)?;
        // not the fork's: the edge each round's own faces blend
        let blends: BTreeMap<FaceId, EdgeId> = rounds
            .iter()
            .zip(&blended_edges)
            .flat_map(|((own, _), &e)| own.iter().map(move |&f| (f, e)))
            .collect();
        let faces = round_supports(&sheet, &rounds)
            .and_then(|reach| Ok((reach, round_supports(&sheet, &tangents)?)));
        let result = faces.and_then(|(reach, tangent_to)| {
            self.keep_features_on(
                k,
                &mut sheet,
                &supports,
                &reach,
                &tangent_to,
                &filling,
                &blends,
                &blended_edges,
                tol,
                on_tol,
                crease_tol,
            )
        });
        // the sheet stays the session's unless it was sewn in; with no feature kept its
        // geometry is owned as built, for the merge
        if let Ok(false) = result {
            restore_geometry_owners(&mut sheet, &built)?;
        }
        if !matches!(result, Ok(true)) {
            self.objects.intermediate = Some(sheet);
        }
        result
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one fork routine
    fn keep_features_on(
        &mut self,
        k: &mut Kernel,
        sheet: &mut Brep,
        supports: &[FaceId],
        reach: &BTreeMap<FaceId, Vec<FaceId>>,
        tangent_to: &BTreeMap<FaceId, Vec<FaceId>>,
        filling: &BTreeSet<FaceId>,
        blends: &BTreeMap<FaceId, EdgeId>,
        blended_edges: &[EdgeId],
        tol: f64,
        on_tol: f64,
        crease_tol: f64,
    ) -> Result<bool> {
        // the sheet's extent, and the depth below a face to which a boss's walls are continued:
        // past the whole sheet
        let sheet_box = crate::query::brep::calculate_bounding_box(
            k,
            &*sheet,
            crate::query::brep::BoundingBoxOptions::default(),
        )?;
        let (lo, hi) = (sheet_box.min(), sheet_box.max());
        let corners: Vec<Point3> = (0..8u32)
            .map(|c| {
                Point3::new(
                    if c & 1 != 0 { hi.x } else { lo.x },
                    if c & 2 != 0 { hi.y } else { lo.y },
                    if c & 4 != 0 { hi.z } else { lo.z },
                )
            })
            .collect();
        let sheet_size = (hi - lo).length();

        // the sheet's own faces (a boss's continued walls are built in it below)
        let sheet_faces = crate::topology::brep::p1::faces(sheet, None)?;

        // 1: the features, each footprint an inner loop of a support face, and their walls
        let mut openings: Vec<Opening> = Vec::new();
        let keep_all = self.executive.options.keep_in_fills;
        let rolled_on: BTreeSet<FaceId> = supports.iter().copied().collect();
        let mut sites: Vec<Site> = Vec::new();
        // not the fork's: the footprints standing in a concave round, and whether one is a tube's
        // (or another boss's that the caller doesn't watch)
        let mut filled: Vec<Site> = Vec::new();
        let mut any_tube = false;
        for &support in supports {
            // not the fork's: each judged against the rounds that take material off and, where a
            // concave one rolls on the face, against those that add it (`Feature::fills`)
            let in_fill = sheet_faces
                .iter()
                .any(|f| filling.contains(f) && reaches(reach, *f, support));
            for l in face::p2::loops(self.objects.target, support, false, None)? {
                if loopuse::is_outer_loop(self.objects.target, l)? {
                    continue;
                }
                let rim: Vec<EdgeId> = loopuse::loop_edges(self.objects.target, l)?
                    .into_iter()
                    .flatten()
                    .collect();
                if rim.is_empty() || rim.iter().any(|e| blended_edges.contains(e)) {
                    continue;
                }
                // a sheet's edge bounds no material and is neither convex nor concave
                // (`is_concave_edge` refuses it; #37539)
                let mut opening = false;
                for &e in &rim {
                    opening = opening || !edge_bounds_material_linked(self.objects.target, e)?;
                }
                if opening {
                    let mut rim_curves = Vec::new();
                    for &e in &rim {
                        rim_curves.push(edge_curve(k, self.objects.target, e)?);
                    }
                    openings.push(Opening {
                        face: support,
                        on_support: true,
                        rim,
                        rim_curves,
                    });
                    continue;
                }
                let site = Site {
                    support,
                    ground: support,
                    rim,
                    fills: false,
                    stands_on: None,
                };
                if in_fill {
                    // asked for or not, a tube is kept: the merge has no other end for it, and the
                    // caller doesn't watch it (`unwatched`). A hole right through is kept with
                    // it: alone, the caller fills it, rounds, and cuts it again
                    if !keep_all && !any_tube {
                        let mut boss = true;
                        for &e in &site.rim {
                            boss = boss && is_concave_edge(k, self.objects.target, e)?;
                        }
                        any_tube =
                            boss && unwatched(self.objects.target, support, &site.rim, &rolled_on)?;
                    }
                    filled.push(Site {
                        fills: true,
                        ..site.clone()
                    });
                }
                sites.push(site);
            }
        }
        let mut standing: Vec<Standing> = Vec::new();
        for site in filled {
            if keep_all
                || (any_tube
                    && unwatched(self.objects.target, site.support, &site.rim, &rolled_on)?)
            {
                sites.push(site);
            } else if any_tube {
                // a boss or a hole beside a tube, for the caller to watch; not every caller does
                let mut boss = true;
                for &e in &site.rim {
                    boss = boss && is_concave_edge(k, self.objects.target, e)?;
                }
                let walls = faces_across(self.objects.target, site.support, &site.rim)?;
                let faces = feature_faces(self.objects.target, site.support, &walls)?;
                let holed = if boss {
                    holed(k, self.objects.target, &faces)?
                } else {
                    BTreeSet::new()
                };
                standing.push(Standing {
                    boss,
                    faces: faces.into_iter().collect(),
                    holed,
                });
            }
        }
        let mut features: Vec<Feature> = Vec::new();
        let mut next_site = 0;
        while let Some(site) = sites.get(next_site).cloned() {
            next_site += 1;
            let Site {
                support,
                ground,
                rim,
                fills,
                stands_on,
            } = site;
            let mut concave = 0usize;
            let mut walls: Vec<FaceId> = Vec::new();
            let mut rim_walls: Vec<FaceId> = Vec::new();
            let mut manifold = true;
            for &e in &rim {
                if is_concave_edge(k, self.objects.target, e)? {
                    concave += 1;
                }
                let faces: Vec<FaceId> = edge::faces(self.objects.target, e, None)?;
                let [a, b] = faces[..] else {
                    manifold = false;
                    break;
                };
                let wall = if a == support { b } else { a };
                rim_walls.push(wall);
                if !walls.contains(&wall) {
                    walls.push(wall);
                }
            }
            // a footprint whose rim is all of one kind: a boss's, or a cut's
            if !manifold || (concave != 0 && concave != rim.len()) {
                continue;
            }
            let boss = concave != 0;
            let continued = boss != fills;
            let mut opens = None;
            if fills {
                if smooth_rim(k, self.objects.target, &rim)? {
                    continue;
                }
                if boss && unwatched(self.objects.target, support, &rim, &rolled_on)? {
                    // a tube, or a boss of many faces: cut by its outside, and where the round
                    // stands over its top, its bore goes on up from its mouth there as a hole's
                    // does
                    let plane = face::p2::surface(self.objects.target, support)?
                        .map(|s| plane_of(k, s))
                        .transpose()?
                        .flatten();
                    if let Some(p) = plane {
                        let up = rising(k, self.objects.target, &rim, support, p.z)?;
                        opens = Some((p.origin, up, up));
                    }
                    let (faces, mouths) =
                        tube_faces(k, self.objects.target, support, &walls, &rolled_on)?;
                    walls = faces;
                    standing.push(Standing {
                        boss,
                        faces: walls.iter().copied().collect(),
                        // (its holes go on up through the round)
                        holed: BTreeSet::new(),
                    });
                    for (top, mouth) in mouths {
                        // (the bore's own wall cuts the round below its mouth)
                        for f in faces_across(self.objects.target, top, &mouth)? {
                            if !walls.contains(&f) {
                                walls.push(f);
                            }
                        }
                        if opens.is_some() {
                            sites.push(Site {
                                support: top,
                                ground,
                                rim: mouth,
                                fills: true,
                                stands_on: opens,
                            });
                        }
                    }
                } else if boss {
                    // a hole in its top goes on up through a round that covers it, as a tube's
                    // bore does (solidcraft#38840)
                    let plane = face::p2::surface(self.objects.target, support)?
                        .map(|s| plane_of(k, s))
                        .transpose()?
                        .flatten();
                    if let Some(p) = plane {
                        let (_, mouths) =
                            tube_faces(k, self.objects.target, support, &walls, &rolled_on)?;
                        if !mouths.is_empty() {
                            let up = rising(k, self.objects.target, &rim, support, p.z)?;
                            opens = Some((p.origin, up, up));
                        }
                        for (top, mouth) in mouths {
                            sites.push(Site {
                                support: top,
                                ground,
                                rim: mouth,
                                fills: true,
                                stands_on: opens,
                            });
                        }
                    }
                    walls = feature_faces(self.objects.target, support, &walls)?;
                }
            }
            let mut rim_curves = Vec::new();
            for &e in &rim {
                rim_curves.push(edge_curve(k, self.objects.target, e)?);
            }
            if !continued {
                features.push(Feature {
                    support,
                    ground,
                    rim_curves,
                    rim_walls,
                    continued,
                    fills,
                    on_curved_face: false,
                    walls,
                    creases: Vec::new(),
                    tilted_walls: Vec::new(),
                    tapered: false,
                    opens,
                    mouth: false,
                });
                continue;
            }
            // A boss's walls continued down from its footprint: the footprint swept into
            // the body, along the planar face's normal, past the whole sheet.
            let support_surface = face::p2::surface(self.objects.target, support)?
                .ok_or_else(|| input_missing(OverflowInput::FaceSurface))?;
            let frame = plane_of(k, support_surface)?;
            let (at, normal) = frame.map_or((Point3::ZERO, Vec3::ZERO), |p| (p.origin, p.z));
            if frame.is_none() && stands_on.is_some() {
                // (a bore's mouth in a curved top: a round over it is refused as not closing)
                continue;
            }
            if frame.is_none() {
                // no plane to continue the walls along: judged below, only if the band
                // reaches it (its own walls kept to find whether the round crosses them)
                features.push(Feature {
                    support,
                    ground,
                    rim_curves,
                    rim_walls,
                    continued,
                    fills,
                    on_curved_face: true,
                    walls: Vec::new(),
                    creases: Vec::new(),
                    tilted_walls: walls,
                    tapered: false,
                    opens: None,
                    mouth: false,
                });
                continue;
            }
            let up = rising(k, self.objects.target, &rim, support, normal)?;
            let mut depth = 0.0;
            // the way its walls are continued: a boss's down into the body, a cut's up
            let mut onward = if fills { up } else { -up };
            for &corner in &corners {
                depth = smos_max(depth, (corner - at).dot(onward));
            }
            depth += sheet_size;
            // upright: every wall's lean moves its continuation, `depth` long, by no more
            // than the tolerance ([`lean`])
            let mut most: f64 = 0.0;
            for &wall in &walls {
                most = most.max(lean(k, self.objects.target, wall, normal)?);
            }
            if stands_on.is_some() && !leans_within(most, depth, tol) {
                // (a bore that leans to its mouth: which way it goes on from there is not told)
                continue;
            }
            // A prismatic hole in a leaning wall under a concave blend continues along its own
            // walls rather than square to the wall (tangency-labs/solidcraft#45474). Conical
            // mouths (e.g. countersinks, #40756) have no single prismatic axis and stay along `up`.
            if fills && stands_on.is_none() && !leans_within(most, depth, tol) {
                if let Some(dir) = hole_wall_direction(k, self.objects.target, &walls, up)? {
                    let cos_a = dir.dot(up);
                    let sweep_depth = depth / cos_a;
                    let mut most_dir: f64 = 0.0;
                    for &wall in &walls {
                        most_dir = most_dir.max(lean(k, self.objects.target, wall, dir)?);
                    }
                    if leans_within(most_dir, sweep_depth, tol) {
                        onward = dir;
                        depth = sweep_depth;
                        most = most_dir;
                    }
                }
            }
            // (a hole under a concave round continues from its mouth along `onward`)
            let is_upright = fills || leans_within(most, depth, tol);
            // leaning walls: the footprint is swept all the same, to find whether the band
            // takes the ground under it; the walls themselves are judged after
            let taper = if is_upright {
                None
            } else {
                boss_taper(
                    k,
                    self.objects.target,
                    &rim,
                    &rim_walls,
                    &rim_curves,
                    up,
                    tol / depth,
                )?
            };
            // The straight path keeps its original extent. A drafted continuation needs only
            // to pass the sheet: adding its whole diagonal can consume a shrinking footprint
            // even though the band lies well before its apex.
            let taper = match taper {
                Some(angle) => {
                    let reach = sheet_reach(k, sheet, at, onward)? + 10.0 * tol;
                    taper_section_survives(k, &rim_curves, onward, reach, -angle, tol)?
                        .then_some((angle, reach))
                }
                None => None,
            };
            let leaning = if is_upright || taper.is_some() {
                Vec::new()
            } else {
                walls
            };
            // Each rim curve swept in two halves: every continued wall a patch whose crease
            // with the round runs from one of its sides to the other (a closed rim swept
            // whole is a tube, which its crease would go round).
            let mut profile = Vec::new();
            for rim_curve in &rim_curves {
                let ivl = rim_curve.natural_interval();
                let mid = ivl.evaluate(0.5);
                for h in 0..2 {
                    let mut half = rim_curve.copy(k)?;
                    let mut part = if h == 0 {
                        crate::geom::extent1d::Extent1d::from_min_max(ivl.min(), mid)
                    } else {
                        crate::geom::extent1d::Extent1d::from_min_max(mid, ivl.max())
                    };
                    half.trim(k, &mut part, TrimMode::Notify)?;
                    profile.push(half);
                }
            }
            // Not the fork's (#2404): the walls are swept in a body of their own and
            // copied into the sheet with their own topology (`sweep_walls`).
            let swept = match taper {
                None => sweep_walls(k, sheet, profile, onward, depth)?,
                Some((angle, reach)) => {
                    sweep_tapered_walls(k, sheet, &profile, onward, reach, -angle)?
                }
            };
            features.push(Feature {
                support,
                ground,
                rim_curves,
                rim_walls,
                continued,
                fills,
                on_curved_face: false,
                walls: swept,
                creases: Vec::new(),
                tilted_walls: leaning,
                tapered: taper.is_some(),
                opens: fills.then_some(stands_on.unwrap_or((at, up, onward))),
                mouth: stands_on.is_some(),
            });
        }
        if !openings.is_empty() {
            openings.extend(openings_off_the_rails(
                k,
                self.objects.target,
                supports,
                blended_edges,
            )?);
            if band_reaches_an_opening(
                k,
                self.objects.target,
                sheet,
                &sheet_faces,
                reach,
                blended_edges,
                &openings,
                tol,
                on_tol,
            )? {
                return Err(self.sheet_opening_in_band());
            }
        }
        if features.is_empty() {
            return Ok(false);
        }

        // 2: the creases, each where a feature's wall meets a sheet face, kept on both
        let mut sheet_boxes: Vec<Extent3d> = Vec::with_capacity(sheet_faces.len());
        for &f in &sheet_faces {
            sheet_boxes.push(face_bounding_box(k, sheet, f, false)?);
        }
        let mut sheet_creases: BTreeMap<FaceId, Vec<Curve>> = BTreeMap::new();
        let mut wall_creases: BTreeMap<FaceId, Vec<Curve>> = BTreeMap::new();
        // per continued wall of a boss, the round's surface its creases lie on (when one)
        let mut wall_round: BTreeMap<FaceId, Option<FaceId>> = BTreeMap::new();
        // the walls are read from one copy of each body they lie in, made at its first wall and
        // dropped after this loop, which changes only the sheet's own faces (`creases`); the
        // copies do not change, so each one's pieces are classified on one snapshot of it
        let (mut sheet_copy, mut target_copy): (Option<Brep>, Option<Brep>) = (None, None);
        let (mut sheet_copy_cache, mut target_copy_cache) = (
            CurveOnClassifyCache::default(),
            CurveOnClassifyCache::default(),
        );
        let none = BTreeSet::new();
        for feature in &mut features {
            // (with only tubes kept in the concave rounds, the others are judged against every
            // round, as the fork does)
            let filling = if keep_all || feature.fills {
                filling
            } else {
                &none
            };
            if feature.on_curved_face {
                // A boss on a curved face: its walls can't be continued down, so it is refused
                // where a round reaches it. The boxes first: a sheet face whose box misses the
                // footprint's rim's leaves it. Then exactly (#26006): a box can span the rim
                // with its face well clear of it (a groove's end arc chamfered round the
                // island's end), so the face reaches the footprint only where it touches the rim
                // or its rail crosses it; or, the footprint inside the band, where the round
                // crosses the boss's own walls (`tilted_walls`, below). A footprint that only
                // touches the rail stands clear of the band (`clear_of_bands`).
                let rim_points = points_along(k, &feature.rim_curves)?;
                let mut rim_box = Extent3d::default();
                for &p in &rim_points {
                    rim_box.add_point(p);
                }
                let mut on_a_rail = false;
                for (b, &f) in sheet_boxes.iter().zip(&sheet_faces) {
                    if filling.contains(&f) != feature.fills
                        || !reaches(reach, f, feature.support)
                        || b.are_disjoint(&rim_box, on_tol)
                    {
                        continue;
                    }
                    // the edges the round does not roll over, with their nine points each
                    let (mut curves, mut points) = (Vec::new(), Vec::new());
                    let edges = feature.rim_curves.iter().zip(&feature.rim_walls);
                    for ((curve, &wall), at) in edges.zip(rim_points.chunks(9)) {
                        if !rolls_on(tangent_to, f, wall) || rolls_on(reach, f, wall) {
                            curves.push(curve.clone());
                            points.extend_from_slice(at);
                        }
                    }
                    let footprint = Footprint {
                        target: &*self.objects.target,
                        support: feature.support,
                        rim_curves: &curves,
                        rim_points: &points,
                    };
                    if footprint.reached_by(k, sheet, f, on_tol)? {
                        // (a corner's face blends no one edge: which side its band is on is
                        // not known)
                        if !blends.contains_key(&f) {
                            return Err(self.boss_on_curved_face());
                        }
                        on_a_rail = true;
                    }
                }
                if on_a_rail {
                    let near: Vec<(FaceId, EdgeId)> = blends
                        .iter()
                        .map(|(&f, &e)| (f, e))
                        .filter(|(f, _)| {
                            filling.contains(f) == feature.fills
                                && reaches(reach, *f, feature.support)
                        })
                        .collect();
                    let rails = rails_on(
                        k,
                        sheet,
                        &near,
                        self.objects.target,
                        feature.support,
                        on_tol,
                    )?;
                    if !clear_of_bands(
                        k,
                        self.objects.target,
                        feature.support,
                        &feature.rim_curves,
                        &rails,
                        tol,
                        on_tol,
                    )? {
                        return Err(self.boss_on_curved_face());
                    }
                }
                // on to its own walls, whatever the rim's box: a round can cross a wall above
                // the rim with its box clear of the rim's (each wall's box is tested there)
            }
            for wall in feature.walls.clone() {
                let (copy, body, wall_cache) = if feature.continued {
                    (&mut sheet_copy, &*sheet, &mut sheet_copy_cache)
                } else {
                    (
                        &mut target_copy,
                        &*self.objects.target,
                        &mut target_copy_cache,
                    )
                };
                let wall_body: &Brep = if let Some(copy) = copy {
                    copy
                } else {
                    k.work_counters.add_wall_body_copy();
                    copy.insert(body.clone_standing_for_self()?)
                };
                let wall_box = face_bounding_box(k, wall_body, wall, false)?;
                for (sheet_box, &sheet_face) in sheet_boxes.iter().zip(&sheet_faces) {
                    // a cut's wall is a target face: the round meets one it rolls on only
                    // along its rail (`rolls_on`); a boss's continued walls are the sheet's
                    if sheet_box.are_disjoint(&wall_box, on_tol)
                        || filling.contains(&sheet_face) != feature.fills
                        || !reaches(reach, sheet_face, feature.ground)
                        || (!feature.continued && rolls_on(tangent_to, sheet_face, wall))
                    {
                        continue;
                    }
                    let found = creases(k, sheet, sheet_face, wall_body, wall, crease_tol)?;
                    let mut on_wall = Vec::new();
                    for curve in &found {
                        on_wall.extend(pieces_in_face(k, wall_body, wall, curve, tol, wall_cache)?);
                    }
                    for curve in &on_wall {
                        // the sheet changes in this loop (`creases`): a fresh copy each time
                        let mut fresh = CurveOnClassifyCache::default();
                        for piece in pieces_in_face(k, sheet, sheet_face, curve, tol, &mut fresh)? {
                            sheet_creases
                                .entry(sheet_face)
                                .or_default()
                                .push(piece.clone());
                            if feature.continued {
                                wall_creases.entry(wall).or_default().push(piece.clone());
                                match wall_round.get(&wall) {
                                    None => {
                                        wall_round.insert(wall, Some(sheet_face));
                                    }
                                    Some(&Some(other)) if other != sheet_face => {
                                        wall_round.insert(wall, None);
                                    }
                                    _ => {}
                                }
                            }
                            feature.creases.push(piece);
                        }
                    }
                }
            }
            // A boss with leaning walls cannot be carried to the round. Where the band takes the
            // ground under its footprint (the walls continued straight down meet the round) it
            // is refused; clear of the band it is refused only if the round crosses one of its
            // own walls, a crease piece lying in both faces.
            if !feature.tilted_walls.is_empty() {
                let on_curved_face = feature.on_curved_face;
                let refuse = |this: &mut Self| {
                    if on_curved_face {
                        this.boss_on_curved_face()
                    } else {
                        this.not_upright()
                    }
                };
                if !feature.creases.is_empty() {
                    return Err(refuse(self));
                }
                for &wall in &feature.tilted_walls {
                    let (copy, wall_cache) = (&mut target_copy, &mut target_copy_cache);
                    let wall_body: &Brep = if let Some(copy) = copy {
                        copy
                    } else {
                        k.work_counters.add_wall_body_copy();
                        copy.insert(self.objects.target.clone_standing_for_self()?)
                    };
                    let wall_box = face_bounding_box(k, wall_body, wall, false)?;
                    for (sheet_box, &sheet_face) in sheet_boxes.iter().zip(&sheet_faces) {
                        if sheet_box.are_disjoint(&wall_box, on_tol)
                            || filling.contains(&sheet_face) != feature.fills
                            || !reaches(reach, sheet_face, feature.ground)
                            || rolls_on(tangent_to, sheet_face, wall)
                        {
                            continue;
                        }
                        // the surfaces meet over both domains; the band reaches the wall only
                        // where a piece of that crease lies in both faces
                        let found = creases(k, sheet, sheet_face, wall_body, wall, crease_tol)?;
                        for curve in &found {
                            for piece in pieces_in_face(k, wall_body, wall, curve, tol, wall_cache)?
                            {
                                let mut fresh = CurveOnClassifyCache::default();
                                if !pieces_in_face(k, sheet, sheet_face, &piece, tol, &mut fresh)?
                                    .is_empty()
                                {
                                    return Err(refuse(self));
                                }
                            }
                        }
                    }
                }
            }
        }
        drop((sheet_copy, target_copy, sheet_copy_cache, target_copy_cache));
        // A widening continuation can run out through a rail or another sheet face. An open
        // crease cannot bound the patch removed from the round. Do not accept a partial pin.
        for feature in features.iter().filter(|f| f.tapered) {
            if feature.creases.is_empty() {
                continue;
            }
            let owned = feature
                .creases
                .iter()
                .map(|curve| curve.copy(k).map(Some))
                .collect::<Result<Vec<_>>>()?;
            let chains = crate::curve::curve::p4::fix_chain_curves_list(k, owned, on_tol, true)?;
            if chains.chain_starts.len() != 1
                || ends_in_the_open(k, sheet, &[], &feature.creases, on_tol)?
            {
                self.note_keep_refusal(FilletErrorType::BadMerge, NOT_CLOSED);
                return Err(not_built(KeepStop::RoundNotClosed));
            }
        }
        // not the fork's: a tube that runs into the other wall, cut by its outside alone, can stand
        // under a round that goes on over its top. Its creases end there, at the rim of the top,
        // and part nothing. A caller that opens the bores itself has the round without the tube.
        if self.objects.tubes_left_to_caller
            && features.iter().all(|f| f.fills || f.creases.is_empty())
        {
            let mut open = false;
            for feature in features.iter().filter(|f| f.fills && !f.continued) {
                open = open || ends_in_the_open(k, sheet, &sheet_faces, &feature.creases, on_tol)?;
            }
            if open {
                for feature in &mut features {
                    feature.creases.clear();
                }
            }
        }
        // the continued walls of the bosses no band reaches leave the sheet
        for feature in &mut features {
            if !feature.continued || !feature.creases.is_empty() {
                continue;
            }
            for wall in std::mem::take(&mut feature.walls) {
                delete(k, sheet, wall)?;
            }
        }
        let kept: Vec<Feature> = features
            .into_iter()
            .filter(|feature| !feature.creases.is_empty())
            .collect();
        if kept.is_empty() {
            return Ok(false);
        }

        // 3: each sheet face split along its creases; the pieces over a footprint, bounded by
        // its feature's creases alone, go
        for &sheet_face in &sheet_faces {
            let Some(curves) = sheet_creases.get(&sheet_face) else {
                continue;
            };
            let (new_faces, _) = merge_on_face(k, sheet, sheet_face, tol, curves, None)?;
            // not the fork's: a piece is the round's as the whole face was (`Blended::made`)
            self.copy_divided_blend_face_mark(sheet, sheet_face, &new_faces)?;
            let mut all = vec![sheet_face];
            all.extend(new_faces);
            for piece in all {
                domain_from_trims(k, sheet, piece)?;
                let edges = face::p4::edges(sheet, piece, None, false, None)?;
                let mut over = false;
                for feature in &kept {
                    let mut every = !edges.is_empty();
                    for &e in &edges {
                        if !every {
                            break;
                        }
                        every = edge_along(k, sheet, e, &feature.creases, on_tol)?;
                    }
                    // not the fork's: one cut by a seam of the round, or by the edge between two
                    // of its faces, is bounded by that too: told by where it lies
                    if every
                        || (feature.fills
                            && feature.covers(k, self.objects.target, sheet, piece)?)
                    {
                        over = true;
                        break;
                    }
                }
                if over {
                    delete(k, sheet, piece)?;
                }
            }
        }
        // a boss's continued walls split along their creases, each keeping its piece up to the
        // footprint
        for feature in &kept {
            if !feature.continued {
                continue;
            }
            for wall in feature.walls.clone() {
                let Some(curves) = wall_creases.get(&wall) else {
                    self.note_keep_refusal(FilletErrorType::BadMerge, NO_ROUND);
                    return Err(not_built(KeepStop::WallMeetsNoRound));
                };
                let through = match wall_round.get(&wall) {
                    Some(&Some(round)) if sheet.face(round).is_ok() => {
                        face::p2::surface(sheet, round)?
                            .map(Surface::clone_for_evaluation)
                            .transpose()?
                    }
                    _ => None,
                };
                let (new_faces, _) = merge_on_face(k, sheet, wall, tol, curves, through)?;
                let mut all = vec![wall];
                all.extend(new_faces);
                for piece in all {
                    domain_from_trims(k, sheet, piece)?;
                    let mut up_to_footprint = false;
                    for e in face::p4::edges(sheet, piece, None, false, None)? {
                        if edge_along(k, sheet, e, &feature.rim_curves, on_tol)? {
                            up_to_footprint = true;
                            break;
                        }
                    }
                    if !up_to_footprint {
                        delete(k, sheet, piece)?;
                    }
                }
            }
        }

        // 4: the kept sheet's boundary imprinted on the target faces it lies on (a boss's creases
        // and its continued walls' tops at its footprint are left out: they meet no target face
        // to cut)
        let mut boss_creases: Vec<Curve> = Vec::new();
        for feature in &kept {
            if feature.continued {
                boss_creases.extend(feature.creases.iter().cloned());
                boss_creases.extend(feature.rim_curves.iter().cloned());
            }
        }
        let sheet_edges = crate::topology::brep::p1::edges(sheet, None)?;
        // whether each sheet edge is a lamina edge off the bosses' creases: the sheet does not
        // change in this loop, so each is decided once, at the first face, in the same order
        let mut boundary: Vec<Option<bool>> = sheet_edges.iter().map(|_| None).collect();
        let mut stops: BTreeSet<EdgeId> = BTreeSet::new();
        for f in crate::topology::brep::p1::faces(self.objects.target, None)? {
            let mut on: Vec<Curve> = Vec::new();
            for (&e, known) in sheet_edges.iter().zip(boundary.iter_mut()) {
                let is_boundary = match *known {
                    Some(is_boundary) => is_boundary,
                    None => *known.insert(
                        eu1::edge_is_lamina(sheet, e)?
                            && !edge_along(k, sheet, e, &boss_creases, on_tol)?,
                    ),
                };
                if !is_boundary {
                    continue;
                }
                if !edge_on_surface(k, sheet, e, self.objects.target, f, on_tol)? {
                    continue;
                }
                on.push(edge_curve(k, sheet, e)?);
            }
            if on.is_empty() {
                continue;
            }
            let (pieces, on_edges) = merge_on_face(k, self.objects.target, f, tol, &on, None)?;
            stops.extend(on_edges);
            for one in &mut standing {
                if one.faces.contains(&f) {
                    one.faces.extend(pieces.iter().copied());
                }
            }
        }
        // a kept boss stands on its footprint: the faces the blends take stop there
        for e in crate::topology::brep::p1::edges(self.objects.target, None)? {
            for feature in &kept {
                if feature.continued
                    && edge_along(k, self.objects.target, e, &feature.rim_curves, on_tol)?
                {
                    stops.insert(e);
                    break;
                }
            }
        }

        // the faces round the blended edges, up to the stops: the material the blends take off
        let mut blended_curves: Vec<Curve> = Vec::with_capacity(blended_edges.len());
        for &e in blended_edges {
            blended_curves.push(edge_curve(k, self.objects.target, e)?);
        }
        let gone = taken_faces(k, self.objects.target, &stops, &blended_curves, tol)?;
        let target_faces = crate::topology::brep::p1::faces(self.objects.target, None)?.len();
        if gone.is_empty() || gone.len() >= target_faces {
            self.note_keep_refusal(FilletErrorType::BadMerge, NOT_CLOSED);
            return Err(not_built(KeepStop::RoundNotClosed));
        }
        // not the fork's: what the round takes of a tube, or of a boss beside it, must end up
        // inside the round; a hole beside it that the round does not go on up must not go at all,
        // in the floor or in a boss
        let mut taken: Vec<Point3> = Vec::new();
        for one in &standing {
            let faces: BTreeSet<FaceId> = one.faces.intersection(&gone).copied().collect();
            if faces.is_empty() {
                continue;
            }
            if !one.boss || !one.holed.is_disjoint(&gone) {
                return Err(self.feature_lost());
            }
            taken.extend(points_on(k, self.objects.target, &faces)?);
        }
        for f in gone {
            delete(k, self.objects.target, f)?;
        }

        // the fillet edges' attribute stays with the executive's own B-reps
        if let (Some(serial), Some(FilletObject::Attribute(handle))) =
            (sheet.notify_serial(), self.executive.edge_attribute)
        {
            for &e in &sheet_edges {
                if sheet.edge(e).is_err() {
                    continue;
                }
                let key = crate::topology::brep::p3::topology_ref(serial, EntityRef::Edge(e)).key;
                if self
                    .objects
                    .attributes
                    .find_attribute(key, ids::ALL_FILLET_EDGES)
                    == Some(handle)
                {
                    self.objects
                        .attributes
                        .remove_attribute(key, handle, false)?;
                }
            }
        }

        // the sheet and the bosses' continued walls sewn in, and the body oriented
        let kept_faces = crate::topology::brep::p1::faces(sheet, None)?;
        // not the fork's: what made each face, read before the copy. The marks are the session's,
        // and the copy carries the two bodies' own attributes alone
        let kinds = kept_faces
            .iter()
            .map(|&f| {
                sheet.notify_serial().map_or(Ok(None), |serial| {
                    let key =
                        crate::topology::brep::p3::topology_ref(serial, EntityRef::Face(f)).key;
                    self.blend_face_kind(k, key)
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let (copied, _) = crate::blend::feature_executive::copy_faces_carrying(
            k,
            sheet,
            &kept_faces,
            self.objects.target,
            false,
        )?;
        // the copies come in the faces' order; with one left out the body is not closed, and the
        // sewing below refuses it
        if copied.len() == kept_faces.len() {
            for (&face, kind) in copied.iter().zip(kinds) {
                if let Some(kind) = kind {
                    self.mark_target_blend_face(k, face, kind)?;
                }
            }
        }
        let target_tol = tol;
        let stitched = crate::topology::brep::p4::stitch_faces(
            k,
            self.objects.target,
            target_tol,
            None,
            false,
        )?;
        let mut maybe_open = false;
        if stitched.lamina_edges == 0 {
            let oriented = with_kernel_callbacks(k, self.objects.target, |k, b, env| {
                let mut marks = Marks::default();
                orient_trimmed_surfaces(k, b, env, &mut marks, true, false, None)
            })?;
            maybe_open = oriented.maybe_not_closed_solid;
        }
        if stitched.lamina_edges != 0
            || maybe_open
            || !crate::topology::brep::p2::is_manifold_solid(self.objects.target)?
        {
            self.note_keep_refusal(FilletErrorType::BadMerge, NOT_SEWN);
            return Err(not_built(KeepStop::RoundNotSewn));
        }
        // (a point on the boundary, or that cannot be read, is no loss)
        if !taken.is_empty()
            && crate::blend::band_islands::in_material(k, self.objects.target, &taken)?
                .contains(&Some(false))
        {
            return Err(self.feature_lost());
        }
        // each boss's wall and its continuation one face again: only the edges along its
        // footprint go
        let mut keep = Vec::new();
        let mut any_rim = false;
        for e in crate::topology::brep::p1::edges(self.objects.target, None)? {
            let mut rim = false;
            for feature in &kept {
                if feature.continued
                    && !rim
                    && edge_along(k, self.objects.target, e, &feature.rim_curves, on_tol)?
                {
                    rim = true;
                }
            }
            if rim {
                any_rim = true;
            } else {
                keep.push(e);
            }
        }
        if any_rim {
            crate::topology::brep::p5::remove_topological_edges_and_vertices(
                k,
                self.objects.target,
                Some(&keep),
                None,
            )?;
        }
        Ok(true)
    }

    fn note_keep_refusal(&mut self, code: FilletErrorType, comment: &'static str) {
        self.note_refusal(Refusal {
            code,
            reason: None,
            comment,
        });
    }
}

#[cfg(test)]
mod lean_tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::math::det;
    use crate::primitive::api_curves::create_line_segment;
    use crate::sweep::api_brep::create_taper_extrude;

    /// The square [-10, 10]² extruded `h` up z, its walls drafted in by `deg`.
    fn drafted_block(k: &mut Kernel, h: f64, deg: f64) -> Brep {
        let pts = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)];
        let curves: Vec<Curve> = (0..4)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                Curve::from(
                    create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, deg, 3, false).unwrap()
    }

    #[test]
    fn uniform_draft_is_read_from_all_four_walls_without_an_angular_cutoff() {
        let mut k = Kernel::new(&KernelOptions::default());
        for degrees in [-45.0_f64, -4.0, 4.0, 19.0, 30.0, 45.0] {
            let mut body = drafted_block(&mut k, 5.0, degrees);
            let mut footprint = None;
            for support in body.faces().ids() {
                let rim = face::p4::edges(&body, support, None, false, None).unwrap();
                let on_base = !rim.is_empty()
                    && rim.iter().all(|&e| {
                        let curve = edge_curve(&k, &body, e).unwrap();
                        let ends = curve.ends(&k).unwrap();
                        ends.start.z.abs() < 1e-9 && ends.end.z.abs() < 1e-9
                    });
                if on_base {
                    footprint = Some((support, rim));
                    break;
                }
            }
            let (support, rim) = footprint.unwrap();
            let mut walls = Vec::new();
            let mut curves = Vec::new();
            for &e in &rim {
                walls.push(
                    edge::faces(&body, e, None)
                        .unwrap()
                        .into_iter()
                        .find(|&f| f != support)
                        .unwrap(),
                );
                curves.push(edge_curve(&k, &body, e).unwrap());
            }
            let draft = boss_taper(&k, &mut body, &rim, &walls, &curves, Vec3::Z, 1e-12)
                .unwrap()
                .unwrap();
            assert!((draft - degrees.to_radians()).abs() < 1e-12);
        }
    }

    #[test]
    fn a_shrinking_footprint_is_checked_before_it_can_lose_an_arc_or_a_side() {
        let k = Kernel::new(&KernelOptions::default());
        let circle = Curve::from(
            crate::primitive::api_curves::create_analytic_circle(&k, Point3::ZERO, 0.5).unwrap(),
        );
        let profile = [circle];
        let angle = 4.0_f64.to_radians();
        assert!(taper_section_survives(&k, &profile, -Vec3::Z, 2.0, angle, 1e-5).unwrap());
        // The apex is 0.5 / tan(4°) = 7.1503 below the rim. An 8-long sweep
        // must not quietly become a cone that ends short of the blend sheet.
        assert!(!taper_section_survives(&k, &profile, -Vec3::Z, 8.0, angle, 1e-5).unwrap());
        let points = [
            Point3::new(-0.5, -0.5, 0.0),
            Point3::new(0.5, -0.5, 0.0),
            Point3::new(0.5, 0.5, 0.0),
            Point3::new(-0.5, 0.5, 0.0),
        ];
        let square: Vec<_> = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(4)
            .map(|(&a, &b)| Curve::from(create_line_segment(a, b).unwrap()))
            .collect();
        assert!(taper_section_survives(&k, &square, -Vec3::Z, 2.0, angle, 1e-5).unwrap());
        assert!(!taper_section_survives(&k, &square, -Vec3::Z, 8.0, angle, 1e-5).unwrap());
        // The same square with a half circle of radius 0.05 cut into its bottom side. At an
        // inset of 2 tan(4°) = 0.14 that arc has grown to 0.19: it has no apex.
        let mut notch = Curve::from(
            crate::primitive::api_curves::create_analytic_circle(
                &k,
                Point3::new(0.0, -0.5, 0.0),
                0.05,
            )
            .unwrap(),
        );
        let whole = notch.natural_interval();
        let mut upper =
            crate::geom::extent1d::Extent1d::from_min_max(whole.min(), whole.evaluate(0.5));
        notch.trim(&k, &mut upper, TrimMode::Notify).unwrap();
        let line = |a: Point3, b: Point3| Curve::from(create_line_segment(a, b).unwrap());
        let [p, q, r, s] = points;
        let notched = [
            line(p, Point3::new(-0.05, -0.5, 0.0)),
            notch,
            line(Point3::new(0.05, -0.5, 0.0), q),
            line(q, r),
            line(r, s),
            line(s, p),
        ];
        assert!(taper_section_survives(&k, &notched, -Vec3::Z, 2.0, angle, 1e-5).unwrap());
    }

    #[test]
    fn a_tall_wall_leaning_a_third_of_a_degree_is_not_upright_and_a_short_one_within_tolerance_is()
    {
        let mut k = Kernel::new(&KernelOptions::default());
        let tol = 1.0e-5;
        // A wall 1000 tall drafted 0.3 degrees: its normal is off square to z by sin 0.3 degrees,
        // so carried 1000 down it stands 1000 sin 0.3 deg = 5.236 off its own continuation.
        let s = det::sin(0.3_f64.to_radians());
        let tall = drafted_block(&mut k, 1000.0, 0.3);
        let faces: Vec<FaceId> = tall.faces().ids().collect();
        let mut seen = 0;
        for f in faces {
            let off = lean(&k, &tall, f, Vec3::Z).unwrap();
            if off > 0.5 {
                continue; // a cap
            }
            seen += 1;
            assert!((off - s).abs() < 1e-9, "{off} against {s}");
            // the fork's half-degree test took it as upright; over its height it is not
            assert!(off <= det::sin(0.5_f64.to_radians()));
            assert!(!leans_within(off, 1000.0, tol));
        }
        assert_eq!(seen, 4);
        // Its geometry is where the draft puts it: the top square's corner at
        // 10 - 1000 tan 0.3 deg = 4.764 (nothing snapped it upright).
        let corner = 10.0 - 1000.0 * det::tan(0.3_f64.to_radians());
        assert!(tall.vertex_list().iter().any(|&v| {
            let p = tall.vertex(v).unwrap().point;
            (p - Point3::new(corner, corner, 1000.0)).length() < 1e-6
        }));
        // A wall 1 tall leaning by under the tolerance over its height (9e-6 at the top): still
        // upright.
        let lateral = 0.9 * tol;
        let short = drafted_block(&mut k, 1.0, det::atan(lateral).to_degrees());
        for f in short.faces().ids() {
            let off = lean(&k, &short, f, Vec3::Z).unwrap();
            if off > 0.5 {
                continue;
            }
            assert!(leans_within(off, 1.0, tol), "{off}");
        }
    }
}
