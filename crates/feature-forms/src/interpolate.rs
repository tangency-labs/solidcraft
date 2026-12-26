//! Interpolate: Form points move so that the limit surface passes through given places, for one
//! the places where the points are now. The solve is the kernel's (`solidcore-forms`:
//! `form_cage::interpolate`); here is the evaluator it asks, the one that gives a Form its surface
//! points.
use super::{Cage, Result, bad};
use solidcraft_geom::form_services::form_cage;
use solidcraft_values::Vec3;

pub use solidcraft_geom::form_services::form_cage::Interpolated;

/// The solve ends when no target is farther than this from its place on the surface, in mm.
const SOLVED: f64 = 1e-9;

/// Where the points named in `targets` have to be so that each one's place on the limit surface of
/// `cage` is its target; every other point stays. The places are [`Cage::limit_vertices`], so a
/// Form that is evaluated otherwise (Match of a higher order, a Form Surface's guides) is not
/// for this. The reply tells how far the surface is still off, which is above 1e-9 mm where the
/// solve did not arrive: the caller judges that. A cage the evaluator refuses is refused in the
/// evaluator's words.
pub fn interpolate(cage: &Cage, targets: &[(usize, Vec3)]) -> Result<Interpolated> {
    let mut placed = cage.clone();
    let mut failed = None;
    let limits = |points: &[Vec3]| {
        placed.points.clear();
        placed.points.extend_from_slice(points);
        match placed.limit_vertices() {
            Ok(places) => Some(places),
            Err(error) => {
                failed = Some(error);
                None
            }
        }
    };
    let solved = form_cage::interpolate(&cage.points, targets, SOLVED, limits);
    match failed {
        Some(error) => Err(error),
        None => solved.map_err(|error| bad(&error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Parameters;
    use crate::{EdgeCrease, VertexCrease};
    use solidcraft_geom::prelude::*;

    /// Every point of `cage` with itself as its target.
    fn own(cage: &Cage) -> Vec<(usize, Vec3)> {
        cage.points.iter().copied().enumerate().collect()
    }

    /// `cage` with the solved points where they ended.
    fn after(cage: &Cage, solved: &Interpolated) -> Cage {
        let mut cage = cage.clone();
        for &(id, to) in &solved.points {
            cage.points[id] = to;
        }
        cage
    }

    fn primitive(kind: &str, dimensions: [f64; 3], segments: [usize; 3]) -> Cage {
        Parameters { kind: kind.into(), dimensions, segments, ..Default::default() }.build().unwrap()
    }

    fn close(actual: Vec3, expected: Vec3, tolerance: f64) {
        assert!(actual.dist(expected) < tolerance, "{actual:?} is not {expected:?}");
    }

    #[test]
    fn a_box_of_one_face_a_side_grows_to_twice_its_size() {
        // A corner of a cube has its place at (9 p + 4 (sum of its three neighbours) + (sum of the
        // three points across its faces)) / 24. For the corner (6, 6, 6) of a cube of 12 mm the
        // neighbours add up to (6, 6, 6) and the points across to (-6, -6, -6): the place is half
        // the corner, (3, 3, 3). The cube of 24 mm passes through the old corners.
        let cage = primitive("box", [12.0; 3], [1; 3]);
        assert_eq!(cage.points.len(), 8);
        for (place, corner) in cage.limit_vertices().unwrap().iter().zip(&cage.points) {
            close(*place, *corner * 0.5, 1e-12);
        }
        let solved = interpolate(&cage, &own(&cage)).unwrap();
        assert!(solved.deviation <= SOLVED, "{}", solved.deviation);
        for (&(_, to), &corner) in solved.points.iter().zip(&cage.points) {
            close(to, corner * 2.0, 1e-9);
        }
        // The surface of the display levels passes through too: the corners of the cage are
        // points of every level, and their places do not change with the level.
        let surface = after(&cage, &solved).surface(2).unwrap();
        for (place, corner) in surface.vertices.iter().zip(&cage.points) {
            close(*place, *corner, 1e-9);
        }
    }

    #[test]
    fn a_flat_sheet_stays_flat_and_only_its_corners_pull_the_rim_out() {
        // On a flat, even sheet every point inside lies on the surface, and so does every point
        // of a straight side. The four corners do not: a corner's place on the rim is
        // (4 p + a + b) / 6, a sixth of the way to each of its two neighbours 10 mm away, so
        // (10/6, 10/6) inside the corner.
        let cage = primitive("plane", [40.0, 40.0, 1.0], [4, 4, 1]);
        assert_eq!(cage.points.len(), 25);
        let places = cage.limit_vertices().unwrap();
        let off: Vec<_> = (0..25).filter(|&id| places[id].dist(cage.points[id]) > 1e-12).collect();
        assert_eq!(off.len(), 4);
        for &id in &off {
            let corner = cage.points[id];
            assert_eq!((corner.x.abs(), corner.y.abs()), (20.0, 20.0));
            let sixth = 10.0 / 6.0;
            close(places[id], Vec3::new(corner.x - sixth * corner.x.signum(), corner.y - sixth * corner.y.signum(), corner.z), 1e-12);
        }
        // The points that are on the surface already are told back as they are.
        let on: Vec<_> = (0..25).filter(|id| !off.contains(id)).map(|id| (id, cage.points[id])).collect();
        assert_eq!(interpolate(&cage, &on).unwrap().points, on);
        // With every point a target the sheet stays flat to the last bit, and the surface passes
        // through all 25 places.
        let solved = interpolate(&cage, &own(&cage)).unwrap();
        assert!(solved.deviation <= SOLVED, "{}", solved.deviation);
        let moved = after(&cage, &solved);
        assert!(moved.points.iter().all(|point| point.z == cage.points[0].z));
        for (place, point) in moved.limit_vertices().unwrap().iter().zip(&cage.points) {
            close(*place, *point, 1e-9);
        }
        // The rim is a curve of its own, solved from its 16 points alone. Along x, with the sheet's
        // mirror images alike: the corner (20, 20) at c, its neighbour (10, 20) at a, (20, 10) at b
        // and (20, 0) at d, and (0, 20) stays at 0. Their places are to stay:
        //   (0 + 4 a + c) / 6 = 10,  (a + 4 c + b) / 6 = 20,  (c + 4 b + d) / 6 = 20,
        //   (b + 4 d + b) / 6 = 20.
        // So a = (60 - c) / 4, d = 30 - b / 2, b = 2 (90 - c) / 7, and
        // 7 (60 - c) + 112 c + 8 (90 - c) = 3360: c = 2220 / 97 = 22.887 mm.
        for &id in &off {
            let (from, to) = (cage.points[id], moved.points[id]);
            let corner = 2220.0 / 97.0;
            close(to, Vec3::new(corner * from.x.signum(), corner * from.y.signum(), from.z), 1e-8);
        }
    }

    #[test]
    fn a_ball_grows_until_its_surface_passes_through_its_points() {
        // The quadball's points lie on a sphere of radius 20 and its surface inside it.
        let cage = primitive("quadball", [40.0; 3], [3; 3]);
        assert!(cage.points.iter().all(|point| (point.len() - 20.0).abs() < 1e-9));
        let inside = cage.limit_vertices().unwrap().iter().map(|place| place.len()).fold(0.0, f64::max);
        assert!(inside < 19.0, "{inside}");
        let solved = interpolate(&cage, &own(&cage)).unwrap();
        assert!(solved.deviation <= SOLVED, "{}", solved.deviation);
        let moved = after(&cage, &solved);
        for (place, point) in moved.surface(2).unwrap().vertices.iter().zip(&cage.points) {
            close(*place, *point, 1e-8);
        }
        // A place is a weighted mean of cage points with weights that are not negative, so a
        // cage whose surface touches the sphere from inside reaches outside it.
        let outside = moved.points.iter().map(|point| point.len()).fold(0.0, f64::max);
        assert!(outside > 20.0, "{outside}");
    }

    #[test]
    fn creases_and_sharp_points_are_solved_as_the_surface_draws_them() {
        // A sharp point lies on the surface. A fully creased edge loop is a curve of its own: the
        // top face of a cube with its four edges creased is a square loop, and a corner's place on
        // it is (4 p + a + b) / 6 with its two neighbours along the loop. For (6, 6, 6) that is
        // (24 - 6 + 6) / 6 = 4 along x and y, at z = 6: two thirds of the corner. The loop passes
        // through the corners when they stand at 3/2 of x and y, (9, 9, 6).
        let mut cage = primitive("box", [12.0; 3], [1; 3]);
        let top: Vec<_> = (0..8).filter(|&id| cage.points[id].z > 0.0).collect();
        let face = cage.faces.iter().find(|face| face.iter().all(|id| top.contains(id))).unwrap().clone();
        for k in 0..4 {
            cage.edge_creases.push(EdgeCrease { edge: [face[k], face[(k + 1) % 4]], sharpness: 10.0 });
        }
        let targets: Vec<_> = top.iter().map(|&id| (id, cage.points[id])).collect();
        let solved = interpolate(&cage, &targets).unwrap();
        assert!(solved.deviation <= SOLVED, "{}", solved.deviation);
        for &(id, to) in &solved.points {
            let from = cage.points[id];
            close(to, Vec3::new(from.x * 1.5, from.y * 1.5, 6.0), 1e-9);
        }
        // A sharp corner is on the surface already: nothing to solve.
        let mut cage = primitive("box", [12.0; 3], [1; 3]);
        cage.vertex_creases.push(VertexCrease { vertex: 3, sharpness: 10.0 });
        assert_eq!(interpolate(&cage, &[(3, cage.points[3])]).unwrap().points, [(3, cage.points[3])]);
    }

    #[test]
    fn a_cage_the_kernel_refuses_is_refused_in_its_words() {
        let cage = primitive("box", [12.0; 3], [1; 3]);
        assert!(interpolate(&cage, &[]).is_err());
        assert!(interpolate(&cage, &[(8, Vec3::ZERO)]).is_err());
        let message = interpolate(&cage, &[(1, cage.points[1]), (1, cage.points[1])]).unwrap_err().to_string();
        assert!(message.contains("once at most"), "{message}");
        // A cage the evaluator refuses (one face given twice) is refused in the evaluator's words,
        // not in the kernel's, which only knows that it got no surface.
        let mut twice = cage.clone();
        twice.faces.push(twice.faces[0].clone());
        let evaluator = twice.limit_vertices().unwrap_err().to_string();
        let message = interpolate(&twice, &[(1, twice.points[1])]).unwrap_err().to_string();
        assert_eq!(message, evaluator);
        assert!(!message.contains("could not be evaluated"), "{message}");
    }
}
