//! Not upstream (tangency-labs/solidcraft#36737): whether an inward shell whose walls end square
//! at the edges of an open face they run smoothly into kept its hollow and its walls
//! ([`square_ends_hold`]).
//!
//! Such a shell is made only where every other way was refused, so what cannot be measured here
//! is refused: nothing that built before is lost by it.

use super::{
    box_distance, edge_points, sample_wall, sharp_corners, Climbs, FaceSet, SharpCorner,
    CLEAR_OF_WALLS, CORNER_MARGIN, ONE, OP, RESOLUTION,
};
use crate::error::ignored;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::Point3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::offset::offset_executive::reach::smooth_openings;
use crate::offset::offset_geometry_creation::OffsetGeometryCreation;
use crate::query::api_queries::face_closest_point_in_shape;
use crate::query::brep::{BrepClassifier, BrepQuery, LiveBrepObjects};
use crate::topology::brep::p1 as brep_p1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::face::p2::{calculate_an_internal_point, outer_faceuse};
use crate::topology::{Brep, FaceId};
use crate::Result;
use solidcore_kernel::error::EntityRef;
use std::collections::{BTreeMap, BTreeSet};

/// Whether the inward shell `made` of the solid `b`, the faces `open` open and its walls ending
/// square at their edges, is hollow wherever its walls leave room ([`hollow_kept`],
/// [`opened_beside_ends`]) and has its walls nowhere thinner than `wall`
/// ([`walls_kept_beside_ends`]).
///
/// # Errors
/// Those of the evaluations, classifications and closest-point solves but operation failures,
/// which answer `false`.
pub(crate) fn square_ends_hold(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    for held in [walls_kept_beside_ends, opened_beside_ends, hollow_kept] {
        match held(k, b, made, open, wall) {
            Ok(true) => {}
            Err(e) if !e.is_operation_failure() => return Err(e),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Whether each open face that walls run smoothly into is open wherever no other wall reaches it:
/// a wall that ends square at the face's edge has none of its thickness over the face, so only
/// the other closed faces count, and the sharp corners of their walls ([`super::SharpCorner`]).
/// A point a wall or more from each of those (by [`CORNER_MARGIN`]) lies outside `made`.
fn opened_beside_ends(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let corners = sharp_corners(k, &mut read, open, wall, 1.0)?;
    let mut ending: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for at in smooth_openings(k, &mut read, open, tangency())? {
        ending.entry(at.open).or_default().insert(at.wall);
    }
    let mut over = Vec::new();
    for (&face, ends) in &ending {
        let mut others = FaceSet::new();
        for f in brep_p1::faces(b, None)? {
            if !open.contains(&f) && !ends.contains(&f) && !others.add(k, b, f)? {
                return Ok(false);
            }
        }
        let domain = b.face(face)?.uv_domain;
        let mut samples = Vec::new();
        sample_wall(k, &mut read, face, domain, 1.0, 0, &mut samples)?;
        over.push((others, samples));
    }
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    let zone = RESOLUTION * made.tolerance().max(b.tolerance());
    let result = made.clone_standing_for_self_keeping_definitions()?;
    let mut classifier = BrepClassifier::of_brep(&result);
    for (others, samples) in &over {
        for &(p, _, _) in samples {
            k.check_cancelled(OP)?;
            let clear = others.faces.is_empty()
                || others.clear_of(k, &objects, p, CORNER_MARGIN * wall, usize::MAX)?;
            if clear
                && !outside(k, &mut classifier, zone, p)?
                && !in_a_corner(k, b, &corners, p, wall)?
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether one of `corners` may hold `p`.
fn in_a_corner(
    k: &Kernel,
    b: &Brep,
    corners: &[SharpCorner],
    p: Point3,
    wall: f64,
) -> Result<bool> {
    for corner in corners {
        if corner.may_hold(k, b, p, wall)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The angle in degrees within which a wall runs smoothly into an open face, as the offset takes
/// it.
fn tangency() -> f64 {
    OffsetGeometryCreation::default_tangency_tol_radians().to_degrees()
}

/// Whether every point inside `b` met by the search that is [`CLEAR_OF_WALLS`] walls or more from
/// every face the shell closes lies outside `made`, but those a sharp corner of the wall may hold
/// ([`super::SharpCorner`]). The points: from samples of each closed face, two walls straight in,
/// and where that is too near another, the first point so deep on a climb ([`Climbs`]).
///
/// A hollow lost where it is nowhere that deep is not seen.
fn hollow_kept(k: &mut Kernel, b: &Brep, made: &Brep, open: &[FaceId], wall: f64) -> Result<bool> {
    if !is_manifold_solid(b)? {
        return Ok(false);
    }
    // the classifications and solves may make UV trims on the body they read
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let (mut all, mut walls) = (FaceSet::new(), FaceSet::new());
    let mut samples = Vec::new();
    for f in brep_p1::faces(b, None)? {
        let own = all.faces.len();
        if !all.add(k, b, f)? {
            return Ok(false);
        }
        if open.contains(&f) {
            continue;
        }
        if !walls.add(k, b, f)? {
            return Ok(false);
        }
        let Some(fu) = outer_faceuse(b, f)? else {
            return Ok(false);
        };
        let inward = if b.faceuse(fu)?.orientation == OrientType::Same {
            -1.0
        } else {
            1.0
        };
        let domain = b.face(f)?.uv_domain;
        sample_wall(k, &mut read, f, domain, inward, own, &mut samples)?;
    }
    let corners = {
        let mut read = b.clone_standing_for_self_keeping_definitions()?;
        sharp_corners(k, &mut read, open, wall, CLEAR_OF_WALLS)?
    };
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    all.ask_each(k, &objects)?;
    let tol = b.tolerance();
    let clear = CLEAR_OF_WALLS * wall;
    let deep = clear + RESOLUTION * tol;
    let climbs = Climbs {
        all: &all,
        walls: &walls,
        all_offset: false,
        planar: false,
        initial_seed: 1e3 * tol,
        min_seed: RESOLUTION * tol,
        found: deep,
        tol,
    };
    let zone = RESOLUTION * made.tolerance().max(tol);
    let result = made.clone_standing_for_self_keeping_definitions()?;
    let mut classifier = BrepClassifier::of_brep(&result);
    for &(s, n, _) in &samples {
        k.check_cancelled(OP)?;
        let straight = s + n * deep;
        let p = if walls.clear_of(k, &objects, straight, clear, usize::MAX)? {
            straight
        } else {
            match climbs.first(k, &objects, s, n)? {
                Some(climb) if climb.d >= clear => climb.c,
                _ => continue,
            }
        };
        if !outside(k, &mut classifier, zone, p)? && !in_a_corner(k, b, &corners, p, wall)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `p` is shown to lie outside the classifier's body and off its faces.
fn outside(
    k: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    zone: f64,
    p: Point3,
) -> Result<bool> {
    let Some(at) = ignored(classifier.point_3d_classify(k, p, zone, true))? else {
        return Ok(false);
    };
    let (PointClassType::Region, Some(EntityRef::Region(region))) = (at.point_class(), at.object())
    else {
        return Ok(false);
    };
    Ok(ignored(region_material(classifier.brep(), region))? == Some(false))
}

/// [`super::wall_kept`] for walls that end square: whether each face of `made` that is not on `b`
/// keeps `wall` from every face of `b` that is not open. The one exception is a wall that ends
/// there: one that runs smoothly into an open face, and that the face of `made` touches, as the
/// end itself does and the hollow's floor and ceiling beside it. A slot's side close to the end is
/// not one of these, so an end cut through the wall beside the slot is found.
///
/// Tested from both sides at the ends, the middle and the quarters of the edges, and at a point
/// inside each face of `made`.
fn walls_kept_beside_ends(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let ending: BTreeSet<FaceId> = smooth_openings(k, &mut read, open, tangency())?
        .into_iter()
        .map(|at| at.wall)
        .collect();
    let (mut all, mut walls) = (FaceSet::new(), FaceSet::new());
    for f in brep_p1::faces(b, None)? {
        if !all.add(k, b, f)? || !open.contains(&f) && !walls.add(k, b, f)? {
            return Ok(false);
        }
    }
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    let mut result = made.clone_standing_for_self_keeping_definitions()?;
    let on = RESOLUTION * made.tolerance().max(b.tolerance());
    let mut hollow = FaceSet::new();
    // for each face of the hollow, the walls that end at it
    let mut ended: Vec<BTreeSet<FaceId>> = Vec::new();
    for f in brep_p1::faces(made, None)? {
        k.check_cancelled(OP)?;
        let inside = calculate_an_internal_point(k, &mut result, f)?;
        if !all.clear_of(k, &objects, inside, on, usize::MAX)? {
            continue;
        }
        let mut points = edge_points(k, made, f)?;
        points.push(inside);
        let mut at_end = BTreeSet::new();
        for (i, &g) in walls.faces.iter().enumerate() {
            let mut near = false;
            for &p in &points {
                if !walls.one_nearer(k, &objects, i, p, wall - on)? {
                    continue;
                }
                near = true;
                if ending.contains(&g) && walls.one_nearer(k, &objects, i, p, on)? {
                    at_end.insert(g);
                    break;
                }
            }
            if near && !at_end.contains(&g) {
                return Ok(false);
            }
        }
        if !hollow.add(k, made, f)? {
            return Ok(false);
        }
        ended.push(at_end);
    }
    let result_query = BrepQuery::of_brep(&result);
    let result_identity = result_query.effective_identity();
    let result_objects = LiveBrepObjects::new(&mut result, &result_identity, None)?;
    for &g in &walls.faces {
        for p in edge_points(k, b, g)? {
            k.check_cancelled(OP)?;
            for (i, at_end) in ended.iter().enumerate() {
                if !at_end.contains(&g) && hollow.one_nearer(k, &result_objects, i, p, wall - on)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(!hollow.faces.is_empty())
}

impl FaceSet {
    /// Whether the set's face at index `i` is nearer to `p` than `h`.
    fn one_nearer(
        &self,
        k: &Kernel,
        live: &LiveBrepObjects<'_, '_>,
        i: usize,
        p: Point3,
        h: f64,
    ) -> Result<bool> {
        let (Some(&f), Some(shape), Some(bx)) =
            (self.faces.get(i), self.shapes.get(i), self.boxes.get(i))
        else {
            return Ok(false);
        };
        if box_distance(bx, p) >= h {
            return Ok(false);
        }
        Ok(face_closest_point_in_shape(k, shape, live, (ONE, f), p)?.distance < h)
    }
}
