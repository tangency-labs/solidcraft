use super::*;

/// How far a corner may lie from its match, in mm.
const TOL: f64 = 1e-3;

fn block(dx: f64) -> Body {
    crate::box_solid(Vec3::new(dx, 0., 0.), Vec3::new(4. + dx, 3., 2.)).unwrap()
}

#[test]
fn a_face_has_the_corners_of_itself_and_of_the_same_face_moved_less_than_the_tolerance() {
    let (at, near) = (block(0.), block(0.5 * TOL));
    for face in 0..at.face_count() {
        assert_eq!(at.face_corners_match(face, &at, face, TOL), Some(4), "face {face} against itself");
        let found = (0..near.face_count()).filter(|other| at.face_corners_match(face, &near, *other, TOL) == Some(4)).count();
        assert_eq!(found, 1, "face {face} against the block half the tolerance away");
    }
}

#[test]
fn no_face_of_a_block_moved_by_twice_the_tolerance_has_the_corners() {
    let (at, off) = (block(0.), block(2. * TOL));
    for face in 0..at.face_count() {
        for other in 0..off.face_count() {
            assert_eq!(at.face_corners_match(face, &off, other, TOL), None, "faces {face} and {other}");
            assert_eq!(off.face_corners_match(other, &at, face, TOL), None, "faces {other} and {face}");
        }
    }
}

/// A prism whose top is an edge has two triangles for ends: three corners each, and no square face
/// of a block that shares the triangle's corners has them, whichever of the two is asked.
#[test]
fn a_triangle_and_a_square_on_the_same_points_do_not_match() {
    let prism = crate::wedge(Vec3::ZERO, Vec3::new(4., 3., 2.), [0., 0.], [0., 2.]).unwrap();
    let at = block(0.);
    let triangles: Vec<usize> = (0..prism.face_count()).filter(|face| prism.face_corners_match(*face, &prism, *face, TOL) == Some(3)).collect();
    assert_eq!(triangles.len(), 2);
    for &triangle in &triangles {
        for face in 0..at.face_count() {
            assert_eq!(prism.face_corners_match(triangle, &at, face, TOL), None, "triangle {triangle}, square {face}");
            assert_eq!(at.face_corners_match(face, &prism, triangle, TOL), None, "square {face}, triangle {triangle}");
        }
    }
    let [first, second] = triangles[..] else { panic!("two triangular ends") };
    assert_eq!(prism.face_corners_match(first, &prism, second, TOL), None, "the two ends are 2 apart");
}

#[test]
fn a_face_past_the_bodys_faces_has_no_corners() {
    let at = block(0.);
    let past = at.face_count();
    assert_eq!(at.face_corners_match(past, &at, 0, TOL), None);
    assert_eq!(at.face_corners_match(0, &at, past, TOL), None);
    assert_eq!(at.face_corners_match(past, &at, past, TOL), None);
}
