//! A geodesic carried on where several faces meet at one point.

use super::*;
use crate::math::det;
use crate::primitive::api_primitives::create_plane;

/// The square panel 10 on a side with its corner nearest the origin at `at` (z = 0), and its box.
fn panel(k: &mut Kernel, at: [f64; 2]) -> (Surface, Extent2d) {
    let b = create_plane(k, Point3::new(at[0], at[1], 0.0), 10.0, 10.0).unwrap();
    let face = b.face(b.face_list()[0]).unwrap();
    (face.surface.clone().unwrap(), face.uv_domain)
}

/// Four panels of one plane round the vertex (10, 10): A (x and y in [0, 10]), B beside it (x in
/// [10, 20]), C above it (y in [10, 20]) and D across the vertex from it, each joined to the two it
/// shares an edge with. The geodesic from (5, 5) on A along (1, 1) meets the vertex 5 √2 on. B and C
/// hold it but the way on leaves both at once, whichever face comes first in each one's list, and
/// only D takes it on: 10 √2 from its start it ends at (15, 15). With D gone it leaves the faces
/// there, and is refused as leaving, not as running over too many.
#[test]
fn a_geodesic_through_a_vertex_goes_on_into_the_face_across_it() {
    let mut k = Kernel::default();
    let made: Vec<(Surface, Extent2d)> = [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0], [10.0, 10.0]]
        .into_iter()
        .map(|at| panel(&mut k, at))
        .collect();
    let faces: Vec<(&Surface, Extent2d)> = made.iter().map(|(s, d)| (s, *d)).collect();
    let holds = |i: usize, p: Point3| {
        let (x, y) = ([0.0, 10.0, 0.0, 10.0][i], [0.0, 0.0, 10.0, 10.0][i]);
        p.x >= x - 1e-9 && p.x <= x + 10.0 + 1e-9 && p.y >= y - 1e-9 && p.y <= y + 10.0 + 1e-9
    };
    let diagonal = det::sqrt(0.5);
    // the source through (5, 5) square to the diagonal; its left is (1, 1)'s side
    let line = Curve::from(
        crate::curve::line::Line::create_line_segment(
            3,
            Point3::new(6.0, 4.0, 0.0),
            Point3::new(4.0, 6.0, 0.0),
            None,
        )
        .unwrap(),
    );
    for joined in [
        vec![vec![1, 2], vec![0, 3], vec![0, 3], vec![1, 2]],
        vec![vec![2, 1], vec![3, 0], vec![3, 0], vec![2, 1]],
    ] {
        let walk = |joined: &[Vec<usize>]| {
            let across = Across {
                k: &k,
                curve: &line,
                faces: &faces,
                on_face: &holds,
                max_legs: MAX_LEGS,
                joined,
                distance: 20.0 * diagonal,
                side: Side::Left,
                tolerance: 1e-4,
                straight: None,
            };
            let along = Vec3::new(diagonal, diagonal, 0.0);
            let carried = Vec3::new(-diagonal, diagonal, 0.0);
            across.legs(
                Point3::new(5.0, 5.0, 0.0),
                along,
                carried,
                across.distance,
                &mut false,
            )
        };
        let (end, tangent, on) = walk(&joined).unwrap();
        assert_eq!(on, 3, "it ends on D");
        assert!(
            end.distance(Point3::new(15.0, 15.0, 0.0)) <= 1e-6,
            "{end:?}"
        );
        assert!(
            tangent.distance(Vec3::new(-diagonal, diagonal, 0.0)) <= 1e-6,
            "{tangent:?}"
        );
        let without_d: Vec<Vec<usize>> = joined
            .iter()
            .map(|l| l.iter().copied().filter(|&g| g != 3).collect())
            .collect();
        let refused = walk(&without_d).unwrap_err();
        assert!(refused.is_leaving(), "{refused}");
    }
}
