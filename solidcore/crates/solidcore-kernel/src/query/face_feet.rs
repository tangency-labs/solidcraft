//! Where a point is straight over a trimmed face ([`face_feet`]): the places of the face the point
//! projects to square to the face and nearest to it, seen from around each place.
//!
//! The place nearest of all is the kernel's minimum-distance solve, the face's edges included. The
//! others are found by its local solve from every low spot of a grid over the face, and each is
//! tested on the exact face: it lies inside the trims or on them, the point is square over it, and
//! the principal curvatures there say that the face bends away from the point and not round it.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{Point2, EFF_ZERO};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::query::api_queries::{closest_to_members, face_parameters_at_point, Probe};
use crate::query::continuity::principal_curvatures_on_use;
use crate::query::curve_meets::outward;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::face::p2::{outer_faceuse, surface, tolerance, uv_domain};
use crate::topology::{Brep, BrepId, FaceId};

const OP: &str = "query::face_feet";

/// A place of a face a point is straight over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    /// The place.
    pub at: Point3,
    /// The face's unit normal there, out of its body.
    pub normal: Vec3,
    /// How far the point is from it.
    pub distance: f64,
    /// Where it is across the face's whole surface in its two directions, each from 0 to 1; zero
    /// along one without ends.
    pub own: [f64; 2],
}

/// Where a point is straight over a face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feet {
    /// The places the face is nearest at, seen from around each: the nearest of all first.
    pub places: Vec<Foot>,
    /// How many of them, from the first, are equally near.
    pub tied: usize,
    /// Whether some other place of the face is nearer than all of them: one on its edge, which the
    /// point is not straight over.
    pub beside: bool,
    /// Whether the face bends round the point at the nearest place, as a cylinder does round its
    /// axis: no place is nearest by itself.
    pub around: bool,
    /// Which directions of the face's surface close on themselves.
    pub round: [bool; 2],
}

/// The sides of the grid cells over one span of the surface, and the most a side of the grid has.
const CELLS: usize = 8;
const MOST: usize = 96;

/// Where point `p` is straight over face `f` of `b`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a point that is not finite or a face without a surface; those
/// of the distance solve, the evaluations and the trim test.
pub fn face_feet(k: &mut Kernel, b: &mut Brep, f: FaceId, p: Point3) -> Result<Feet> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err(SolidError::invalid_input(OP, "a point that is not finite"));
    }
    let id = BrepId::from_index(0);
    let nearest = closest_to_members(k, b, id, &[f], &[], Probe::Point(p))?;
    let k = &*k;
    let tol = zone_tol3d(k, USE_DEFAULT).max(tolerance(b, f)?);
    let mut feet = Feet::default();
    let mut places: Vec<Foot> = Vec::new();
    let mut take = |b: &mut Brep, at: Point3| -> Result<Bend> {
        if places.iter().any(|o| o.at.distance(at) <= 10.0 * tol) {
            return Ok(Bend::Away);
        }
        let Some((foot, bend)) = foot(k, b, f, p, at, tol)? else {
            return Ok(Bend::Beside);
        };
        if bend == Bend::Away {
            places.push(foot);
        }
        Ok(bend)
    };
    match take(b, nearest.on_members)? {
        Bend::Around => feet.around = true,
        Bend::Beside | Bend::Over => feet.beside = true,
        Bend::Away => {}
    }
    for at in low_spots(k, b, f, p)? {
        take(b, at)?;
    }
    places.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    if let Some(first) = places.first() {
        let near = first.distance + tol;
        feet.tied = places.iter().take_while(|o| o.distance <= near).count();
        feet.beside |= nearest.distance + tol < first.distance;
    }
    // equally near places have no order of their own: they get one that does not depend on rounding
    if let Some(tied) = places.get_mut(..feet.tied) {
        let place = |x: f64| (x / (1e3 * tol)).round();
        let key = |o: &Foot| [o.at.x, o.at.y, o.at.z].map(place);
        tied.sort_by(|a, b| {
            let ([ax, ay, az], [bx, by, bz]) = (key(a), key(b));
            ax.total_cmp(&bx)
                .then(ay.total_cmp(&by))
                .then(az.total_cmp(&bz))
        });
    }
    if let Ok(whole) = surface_of(b, f)?.natural_uv_domain_with_nurb(k) {
        let s = surface_of(b, f)?;
        for (round, param) in feet
            .round
            .iter_mut()
            .zip([SurfParamType::U, SurfParamType::V])
        {
            *round = s
                .is_closed(k, &whole, param, None, false)
                .is_ok_and(|c| c.0);
        }
        for place in &mut places {
            let [u, v] = place.own;
            place.own = [(u, whole.u_interval()), (v, whole.v_interval())]
                .map(|(t, side)| (t - side.min()) / (side.max() - side.min()))
                .map(|part| if part.is_finite() { part } else { 0.0 });
        }
    } else {
        for place in &mut places {
            place.own = [0.0; 2];
        }
    }
    feet.places = places;
    Ok(feet)
}

/// How a face lies at a place, seen from a point.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bend {
    /// The point is not square over it.
    Beside,
    /// Away from the point: the face is nearest there.
    Away,
    /// Round the point: near places are as near.
    Around,
    /// Over the point: near places are nearer.
    Over,
}

/// How far to the side of a place, as a part of its distance, a point can be that is near the centre
/// the face bends round there, and how near: [`foot`]'s way to the next place.
const LEVEL: f64 = 1e-4;
const LEVEL_WAY: f64 = 1e-2;

/// The place `at` of face `f`, where point `p` is square over it within `tol`, and how the face
/// bends there; `None` where it is not, and off the face. `k1` is the larger curvature.
fn foot(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    p: Point3,
    at: Point3,
    tol: f64,
) -> Result<Option<(Foot, Bend)>> {
    let Some(uv) = face_parameters_at_point(k, b, f, at, tol)? else {
        return Ok(None);
    };
    let Some(normal) = outward(k, b, f, uv)? else {
        return Ok(None);
    };
    let up = (p - at).dot(normal);
    let (aside, distance) = ((p - at - normal * up).length(), p.distance(at));
    let square = aside <= tol;
    // Near the centre the face bends round, the distance hardly changes from place to place and the
    // solve stops a little beside the place that is square.
    if !square && aside > LEVEL * distance {
        return Ok(None);
    }
    // the surface's own parameters as they are: [`face_feet`] makes parts of them
    let foot = Foot {
        at,
        normal,
        distance,
        own: [uv.x, uv.y],
    };
    let outer = outer_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a face use"))?;
    let bend = match principal_curvatures_on_use(k, b, f, outer, at)? {
        // At the height `up` over the face the way to the next place is `1 + up * k` times as long.
        // It is none at the centre the face bends round, at `-1 / k`.
        Some(c) => {
            let bent = if up > 0.0 { c.k2 } else { c.k1 };
            let way = 1.0 + up * bent;
            if way.abs() <= if square { tol * bent.abs() } else { LEVEL_WAY } {
                Bend::Around
            } else if way < 0.0 {
                Bend::Over
            } else {
                Bend::Away
            }
        }
        // a pole of a sphere, or a tip: the places round it say it
        None => seen_from_around(k, b, f, p, uv, distance)?,
    };
    Ok((square || bend == Bend::Around).then_some((foot, bend)))
}

/// The step from a pole to the places round it, as a part of the surface's side.
const STEP: f64 = 1e-3;

/// [`Bend`] at the pole `uv` of face `f`, `distance` from `p`, by the distances of places round it.
fn seen_from_around(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    uv: Point2,
    distance: f64,
) -> Result<Bend> {
    let s = surface_of(b, f)?;
    let domain = uv_domain(b, f)?;
    let size = domain.max() - domain.min();
    // the pole is one point along the whole of this side: each place of it leads another way out
    let along_u = s.is_singularity(k, uv, EFF_ZERO, false)?.direction == SurfParamType::U;
    let round = 1e-12 * (1.0 + distance);
    let mut bend = Bend::Away;
    for turn in 0..=CELLS {
        let part = turn as f64 / CELLS as f64;
        for step in [-STEP, STEP] {
            let at = if along_u {
                Point2::new(domain.min().x + size.x * part, uv.y + size.y * step)
            } else {
                Point2::new(uv.x + size.x * step, domain.min().y + size.y * part)
            };
            if !domain.contains_point(at, 0.0) {
                continue;
            }
            let further = p.distance(s.evaluate_point(k, at)?) - distance;
            if further < -round {
                return Ok(Bend::Over);
            }
            if further <= round {
                bend = Bend::Around;
            }
        }
    }
    Ok(bend)
}

fn surface_of(b: &Brep, f: FaceId) -> Result<&Surface> {
    surface(b, f)?.ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))
}

/// The places the local solve finds from each spot of a grid over face `f` that is nearer to `p`
/// than those beside it.
fn low_spots(k: &Kernel, b: &Brep, f: FaceId, p: Point3) -> Result<Vec<Point3>> {
    let s = surface_of(b, f)?.clone_for_evaluation()?;
    let domain = uv_domain(b, f)?;
    let us = side(k, &s, &domain, SurfParamType::U)?;
    let vs = side(k, &s, &domain, SurfParamType::V)?;
    let mut rows = Vec::new();
    for &u in &us {
        k.check_cancelled(OP)?;
        let row = vs
            .iter()
            .map(|&v| Ok(s.evaluate_point(k, Point2::new(u, v))?.distance(p)))
            .collect::<Result<Vec<f64>>>()?;
        rows.push(row);
    }
    let at = |i: usize, j: usize| rows.get(i).and_then(|r| r.get(j)).copied();
    let mut found = Vec::new();
    for (i, &u) in us.iter().enumerate() {
        for (j, &v) in vs.iter().enumerate() {
            let Some(own) = at(i, j) else { continue };
            let beside = [-1_isize, 0, 1].into_iter().flat_map(|di| {
                [-1_isize, 0, 1].map(|dj| (i.checked_add_signed(di), j.checked_add_signed(dj)))
            });
            let low = beside
                .filter_map(|(i, j)| at(i?, j?))
                .all(|other| own <= other);
            if !low {
                continue;
            }
            let solved = s.local_point_solve::<NoObject>(
                k,
                &domain,
                SolverOperation::Minimize,
                p,
                Point2::new(u, v),
            )?;
            if solved.found {
                let end = solved.solution.start;
                let uv = Point2::new(end.param(0)?, end.param(1)?);
                found.push(s.evaluate_point(k, uv)?);
            }
        }
    }
    Ok(found)
}

/// The grid's parameters along one side of `domain`: each span between knots in equal cells.
fn side(k: &Kernel, s: &Surface, domain: &Extent2d, param: SurfParamType) -> Result<Vec<f64>> {
    let interval = if param == SurfParamType::U {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    let (min, max) = (interval.min(), interval.max());
    let mut ends = vec![min];
    let (knots, _) = s.knots_with_nurb(k, param, Some(&interval))?;
    let apart = 1e-9 * (max - min);
    for t in knots.into_iter().chain([max]) {
        if ends.last().is_some_and(|last| t > last + apart) && t <= max {
            ends.push(t);
        }
    }
    let cells = CELLS.min(MOST.checked_div(ends.len()).unwrap_or(1)).max(1);
    let mut out = vec![min];
    for w in ends.windows(2) {
        if let [a, b] = w {
            out.extend((1..=cells).map(|i| a + (b - a) * i as f64 / cells as f64));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };
    use crate::primitive::api_primitives::{create_cylinder, create_sphere, create_torus};
    use crate::topology::brep::sheet::sheet_of;

    fn at(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// The face of `b` that `p` lies on.
    fn face_at(k: &Kernel, b: &mut Brep, p: Point3) -> FaceId {
        let faces = b.face_list().to_vec();
        let on = |b: &mut Brep, f| face_parameters_at_point(k, b, f, p, 1e-5).unwrap();
        faces.into_iter().find(|&f| on(b, f).is_some()).unwrap()
    }

    /// One face, `z = x² / 40` over -20 ≤ x ≤ 20 and 0 ≤ y ≤ 30: the control points of the
    /// parabola are (-20, 10), (0, -10) and (20, 10).
    fn trough(k: &mut Kernel) -> (Brep, FaceId) {
        let xz = [(-20.0, 10.0), (0.0, -10.0), (20.0, 10.0)];
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &xz.map(|(x, z)| [at(x, 0.0, z), at(x, 30.0, z)]).concat(),
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let (b, faces) = sheet_of(k, Surface::from(net), &[], &[], 1e-5).unwrap();
        (b, faces[0].0)
    }

    /// The side of x² + y² = 100, 0 ≤ z ≤ 20 (#36619).
    #[test]
    fn a_point_is_over_the_near_side_of_a_cylinder_alone() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let f = face_at(&k, &mut b, at(6.0, 8.0, 4.0));
        for (p, foot, normal, distance) in [
            // 3-4-5 in and out of the round side, on it, on its top edge and on its seam
            (at(3.0, 4.0, 8.0), at(6.0, 8.0, 8.0), at(0.6, 0.8, 0.0), 5.0),
            (
                at(12.0, 16.0, 8.0),
                at(6.0, 8.0, 8.0),
                at(0.6, 0.8, 0.0),
                10.0,
            ),
            (at(6.0, 8.0, 8.0), at(6.0, 8.0, 8.0), at(0.6, 0.8, 0.0), 0.0),
            (
                at(12.0, 16.0, 20.0),
                at(6.0, 8.0, 20.0),
                at(0.6, 0.8, 0.0),
                10.0,
            ),
            (
                at(13.0, 0.0, 8.0),
                at(10.0, 0.0, 8.0),
                at(1.0, 0.0, 0.0),
                3.0,
            ),
        ] {
            let feet = face_feet(&mut k, &mut b, f, p).unwrap();
            let [one] = feet.places[..] else {
                panic!("{p:?}: {feet:?}")
            };
            assert!(
                !feet.beside && !feet.around && feet.tied == 1,
                "{p:?}: {feet:?}"
            );
            assert!(one.at.distance(foot) < 1e-6, "{p:?}: {one:?}");
            assert!((one.normal - normal).length() < 1e-6, "{p:?}: {one:?}");
            assert!((one.distance - distance).abs() < 1e-6, "{p:?}: {one:?}");
        }
        // over the top the side is not there, though its cylinder is
        let over = face_feet(&mut k, &mut b, f, at(13.0, 0.0, 21.0)).unwrap();
        assert!(over.places.is_empty() && over.beside, "{over:?}");
        // nor over the centre of its top edge, which is as far from all of that edge
        let above = face_feet(&mut k, &mut b, f, at(0.0, 0.0, 21.0)).unwrap();
        assert!(
            above.places.is_empty() && above.beside && !above.around,
            "{above:?}"
        );
        let axis = face_feet(&mut k, &mut b, f, at(0.0, 0.0, 8.0)).unwrap();
        assert!(axis.around, "{axis:?}");
    }

    /// On the unit vector to the point, at the radius, the poles and the centre included.
    #[test]
    fn a_point_is_over_one_place_of_a_sphere() {
        let mut k = Kernel::default();
        let mut b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let f = b.face_list()[0];
        for p in [
            at(0.0, 0.0, 15.0),
            at(0.0, 0.0, -4.0),
            at(2.0, 3.0, 6.0),
            at(12.0, -16.0, 0.0),
        ] {
            let feet = face_feet(&mut k, &mut b, f, p).unwrap();
            let [one] = feet.places[..] else {
                panic!("{p:?}: {feet:?}")
            };
            let out = p * (1.0 / p.distance(Point3::ZERO));
            assert!(one.at.distance(out * 10.0) < 1e-6, "{p:?}: {one:?}");
            assert!((one.normal - out).length() < 1e-6, "{p:?}: {one:?}");
            assert!(!feet.beside && !feet.around, "{p:?}: {feet:?}");
        }
        assert!(face_feet(&mut k, &mut b, f, Point3::ZERO).unwrap().around);
    }

    /// The ring of radius 10 and tube radius 3: from (4, 0, 0), 4 off its axis, the tube's inside
    /// is nearest at (7, 0, 0), and across the axis the ring bends round the point there.
    #[test]
    fn a_point_in_a_ring_is_over_its_near_side() {
        let mut k = Kernel::default();
        let mut b = create_torus(&mut k, Point3::ZERO, 10.0, 3.0).unwrap();
        let f = b.face_list()[0];
        // 3 to the ring's circle at (6, 8, 0) along (0.6, 0.8), so 5 off the axis is 2 off the tube
        let feet = face_feet(&mut k, &mut b, f, at(3.0, 4.0, 0.0)).unwrap();
        let [one] = feet.places[..] else {
            panic!("{feet:?}")
        };
        assert!(one.at.distance(at(4.2, 5.6, 0.0)) < 1e-6, "{one:?}");
        assert!((one.distance - 2.0).abs() < 1e-6, "{one:?}");
        for round in [at(0.0, 0.0, 5.0), at(6.0, 8.0, 0.0)] {
            assert!(
                face_feet(&mut k, &mut b, f, round).unwrap().around,
                "{round:?}"
            );
        }
    }

    /// A point (a, y, c) is square over `z = x² / 40` where `x³ + (800 - 40 c) x - 800 a = 0`.
    /// From (0, 12, 22.5) that is `x (x² - 100)`: x = ±10, both `10 √5` away, and the bottom at 22.5,
    /// where the trough bends round a point only 20 up.
    #[test]
    fn a_point_over_a_trough_has_two_places_as_near() {
        let mut k = Kernel::default();
        let (mut b, f) = trough(&mut k);
        let feet = face_feet(&mut k, &mut b, f, at(0.0, 12.0, 22.5)).unwrap();
        let [low, high] = feet.places[..] else {
            panic!("{feet:?}")
        };
        assert_eq!((feet.tied, feet.beside, feet.around), (2, false, false));
        for (foot, x) in [(low, -10.0), (high, 10.0)] {
            assert!(foot.at.distance(at(x, 12.0, 2.5)) < 1e-6, "{foot:?}");
            assert!((foot.distance - 10.0 * 5.0_f64.sqrt()).abs() < 1e-6);
            let square = foot.normal.cross(at(-x / 20.0, 0.0, 1.0)).length();
            assert!(square < 1e-6, "{foot:?}");
            // x runs from -20 to 20 across the face and y from 0 to 30, both evenly
            let [u, v] = foot.own;
            assert!((u - (x + 20.0) / 40.0).abs() < 1e-6 && (v - 0.4).abs() < 1e-6);
        }
        assert_eq!(feet.round, [false; 2]);
        // 800 a = 171 has x³ - 100 x - 171 = (x + 9)(x² - 9 x - 19): x = -9 stays a place, and
        // x = (9 + √157) / 2 is now the nearer one
        let feet = face_feet(&mut k, &mut b, f, at(0.21375, 12.0, 22.5)).unwrap();
        let [near, far] = feet.places[..] else {
            panic!("{feet:?}")
        };
        assert_eq!(feet.tied, 1);
        assert!(
            (near.at.x - 0.5 * (9.0 + 157.0_f64.sqrt())).abs() < 1e-6,
            "{near:?}"
        );
        assert!(far.at.distance(at(-9.0, 12.0, 2.025)) < 1e-6, "{far:?}");
        // 20 up over the bottom is the centre it bends round there
        let centre = face_feet(&mut k, &mut b, f, at(0.0, 12.0, 20.0)).unwrap();
        assert!(centre.around, "{centre:?}");
        // past its end there is only the end
        let past = face_feet(&mut k, &mut b, f, at(0.0, 31.0, 5.0)).unwrap();
        assert!(past.places.is_empty() && past.beside, "{past:?}");
    }
}
