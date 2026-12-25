//! A chamfered vertex's cut (`vertex_chamfer::plan`, #24590), in closed form: the points `d`
//! along the corner's edges, the plane through them facing the vertex, the tetrahedron's volume
//! ⅙ |det| and the triangle's area; the distances going to the edges most along X, then Y, then
//! the last; the tool holding the corner's tetrahedron with its base on the plane; and every
//! refusal.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // test helpers
use solidcore::geom::vector3d::Vec3;
use solidcore::vertex_chamfer::{plan, Corner, CornerEdge, Cut, Refusal};

const TOL: f64 = 1e-12;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn len(p: Vec3) -> f64 {
    p.dot(p).sqrt()
}

/// The corner at `at` with straight edges to `fars` (numbered 10, 11, …).
fn corner(vertex: usize, at: Vec3, fars: &[Vec3], distances: [f64; 3]) -> Corner {
    Corner {
        vertex,
        pick: at,
        at,
        edges: fars
            .iter()
            .enumerate()
            .map(|(i, f)| CornerEdge {
                edge: 10 + i,
                far: Some(*f),
            })
            .collect(),
        distances,
    }
}

fn one(c: Corner) -> Cut {
    plan(&[c], 1e-6).unwrap().pop().unwrap()
}

fn near(a: Vec3, b: Vec3) -> bool {
    len(a - b) < 1e-12
}

/// The cut's tool holds the corner's tetrahedron: the vertex inside, the points on its base.
fn holds(cut: &Cut, at: Vec3) {
    for (i, (n, d)) in cut.tool.iter().enumerate() {
        assert!(n.dot(at) < *d - 1e-9, "the vertex is inside side {i}");
        for p in cut.points {
            let s = n.dot(p) - d;
            if i == 0 {
                assert!(s.abs() < 1e-9, "the points lie on the base");
            } else {
                assert!(s < -1e-9, "the points are inside side {i}");
            }
        }
    }
    // The base is the cutting plane, its normal turned the other way.
    assert!(near(cut.tool[0].0, -cut.plane.0));
    assert!((cut.tool[0].1 + cut.plane.1).abs() < TOL);
}

#[test]
fn a_box_corner_with_one_distance() {
    let d = 2.0;
    let at = Vec3::new(0.0, 0.0, 0.0);
    let c = one(corner(
        0,
        at,
        &[v(10.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 30.0)],
        [d; 3],
    ));
    assert_eq!(c.edges, [10, 11, 12]);
    assert!(near(c.points[0], v(d, 0.0, 0.0)));
    assert!(near(c.points[1], v(0.0, d, 0.0)));
    assert!(near(c.points[2], v(0.0, 0.0, d)));
    // x + y + z = d, facing the vertex.
    let n = -1.0 / 3f64.sqrt();
    assert!(near(c.plane.0, v(n, n, n)));
    assert!((c.plane.1 - n * d).abs() < TOL);
    assert!((c.volume - d * d * d / 6.0).abs() < TOL);
    assert!((c.area - 3f64.sqrt() / 2.0 * d * d).abs() < TOL);
    holds(&c, at);
}

#[test]
fn three_distances_go_along_x_then_y_then_z() {
    let (d1, d2, d3) = (1.0, 2.0, 3.0);
    let at = v(10.0, 20.0, 30.0);
    // Given Z, X, Y: the distances still go to X, Y, Z.
    let c = one(corner(
        0,
        at,
        &[v(10.0, 20.0, 0.0), v(0.0, 20.0, 30.0), v(10.0, 0.0, 30.0)],
        [d1, d2, d3],
    ));
    assert_eq!(c.edges, [11, 12, 10]);
    assert!(near(c.points[0], v(10.0 - d1, 20.0, 30.0)));
    assert!(near(c.points[1], v(10.0, 20.0 - d2, 30.0)));
    assert!(near(c.points[2], v(10.0, 20.0, 30.0 - d3)));
    assert!((c.volume - d1 * d2 * d3 / 6.0).abs() < TOL);
    let area = 0.5 * ((d1 * d2) * (d1 * d2) + (d2 * d3) * (d2 * d3) + (d3 * d1) * (d3 * d1)).sqrt();
    assert!((c.area - area).abs() < TOL, "{} vs {area}", c.area);
    assert!((area - 3.5).abs() < TOL, "½ √49");
    holds(&c, at);
}

#[test]
fn a_corner_that_is_not_square() {
    // A prism's corner at (10, 0, 0): edges along -X, (-1, 1, 0)/√2 and +Z.
    let at = v(10.0, 0.0, 0.0);
    let d = 2.0;
    let c = one(corner(
        0,
        at,
        &[v(10.0, 0.0, 10.0), v(0.0, 10.0, 0.0), v(0.0, 0.0, 0.0)],
        [d; 3],
    ));
    // Most along X: the -X edge; of the others most along Y: the diagonal; last: Z.
    assert_eq!(c.edges, [12, 11, 10]);
    let s = 2f64.sqrt();
    assert!(near(c.points[1], v(10.0 - s, s, 0.0)));
    // ⅙ |det((-2, 0, 0), (-√2, √2, 0), (0, 0, 2))| = 4√2 / 6.
    assert!((c.volume - 2.0 * s / 3.0).abs() < TOL);
    assert!((c.area - 0.5 * (40.0 - 16.0 * s).sqrt()).abs() < TOL);
    holds(&c, at);
}

#[test]
fn two_corners_on_one_edge_overlap_only_when_their_distances_exceed_its_length() {
    let a = |d: f64| {
        corner(
            0,
            v(0.0, 0.0, 0.0),
            &[v(10.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 30.0)],
            [d, 1.0, 1.0],
        )
    };
    // The X edge is the same edge (10) at both ends.
    let b = |d: f64| Corner {
        vertex: 1,
        pick: v(10.0, 0.0, 0.0),
        at: v(10.0, 0.0, 0.0),
        edges: vec![
            CornerEdge {
                edge: 10,
                far: Some(v(0.0, 0.0, 0.0)),
            },
            CornerEdge {
                edge: 20,
                far: Some(v(10.0, 20.0, 0.0)),
            },
            CornerEdge {
                edge: 21,
                far: Some(v(10.0, 0.0, 30.0)),
            },
        ],
        distances: [d, 1.0, 1.0],
    };
    let cuts = plan(&[a(4.0), b(5.9)], 1e-6).unwrap();
    assert_eq!(cuts.len(), 2);
    assert!((cuts[0].volume + cuts[1].volume - (4.0 + 5.9) / 6.0).abs() < TOL);
    // Meeting at one point on the shared edge (4 + 6 == 10) is valid: both points coincide at (4, 0, 0).
    let meeting = plan(&[a(4.0), b(6.0)], 1e-6).unwrap();
    assert_eq!(meeting.len(), 2);
    assert!(near(meeting[0].points[0], v(4.0, 0.0, 0.0)));
    assert!(near(meeting[1].points[0], v(4.0, 0.0, 0.0)));
    assert!((meeting[0].volume + meeting[1].volume - 10.0 / 6.0).abs() < TOL);
    match plan(&[a(4.0), b(6.1)], 1e-6) {
        Err(Refusal::Overlap {
            distances, length, ..
        }) => {
            assert_eq!(distances, [4.0, 6.1]);
            assert!((length - 10.0).abs() < TOL);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_is_not_a_corner_of_three_straight_edges_is_refused() {
    let at = v(0.0, 0.0, 0.0);
    let box_edges = [v(10.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 30.0)];
    let refusal = |c: Corner| plan(&[c], 1e-6).unwrap_err();
    // Distances out of range.
    for d in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            refusal(corner(0, at, &box_edges, [1.0, d, 1.0])),
            Refusal::Distance { .. }
        ));
    }
    assert!(matches!(
        refusal(corner(0, at, &box_edges, [10.0 + 1e-6, 1.0, 1.0])),
        Refusal::TooLong { .. }
    ));
    // Two edges, and four.
    assert!(matches!(
        refusal(corner(0, at, &box_edges[..2], [1.0; 3])),
        Refusal::NotThreeEdges { count: 2, .. }
    ));
    let four = [box_edges[0], box_edges[1], box_edges[2], v(-10.0, 0.0, 0.0)];
    assert!(matches!(
        refusal(corner(0, at, &four, [1.0; 3])),
        Refusal::NotThreeEdges { count: 4, .. }
    ));
    // A curved edge.
    let mut curved = corner(0, at, &box_edges, [1.0; 3]);
    curved.edges[2].far = None;
    assert!(matches!(refusal(curved), Refusal::Curved { .. }));
    // Three edges in one plane.
    let flat = [v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(-10.0, -10.0, 0.0)];
    assert!(matches!(
        refusal(corner(0, at, &flat, [1.0; 3])),
        Refusal::Flat { .. }
    ));
    // A pick away from its vertex, and a vertex picked twice.
    let mut away = corner(0, at, &box_edges, [1.0; 3]);
    away.pick = v(1.0, 0.0, 0.0);
    assert!(matches!(refusal(away), Refusal::NoVertex { .. }));
    let c = corner(0, at, &box_edges, [1.0; 3]);
    assert!(matches!(
        plan(&[c.clone(), c], 1e-6).unwrap_err(),
        Refusal::Twice { .. }
    ));
}

#[test]
fn edges_as_much_along_x_to_an_ulp_go_the_same_way_in_any_order() {
    // A block turned 45 degrees about Z: its X and Y edges leave the corner as much along X as
    // each other, to the rounding of the turn (one is an ulp off). The distances go to the edge
    // that was along X, then to the one that was along Y, then to Z, whatever the order the
    // corner lists its edges in.
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let s = f64::from_bits(c.to_bits() + 1);
    let at = v(0.0, 0.0, 0.0);
    let (along_x, along_y, along_z) = (
        v(10.0 * c, 10.0 * s, 0.0),
        v(-10.0 * s, 10.0 * c, 0.0),
        v(0.0, 0.0, 10.0),
    );
    let (d1, d2, d3) = (1.0, 2.0, 3.0);
    let unit = |p: Vec3| p * (1.0 / len(p));
    let expected = [unit(along_x) * d1, unit(along_y) * d2, unit(along_z) * d3];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let fars = [along_x, along_y, along_z];
    for order in orders {
        let listed = [fars[order[0]], fars[order[1]], fars[order[2]]];
        let cut = one(corner(0, at, &listed, [d1, d2, d3]));
        for (i, want) in expected.iter().enumerate() {
            assert!(
                near(cut.points[i], *want),
                "order {order:?}: point {i} is {:?}, not {want:?}",
                cut.points[i]
            );
        }
        // The edge numbers are those of the listed edges: 10 + position.
        let position = |far: Vec3| 10 + listed.iter().position(|f| near(*f, far)).unwrap();
        assert_eq!(
            cut.edges,
            [position(along_x), position(along_y), position(along_z)],
            "order {order:?}"
        );
    }
}

#[test]
fn unequal_valid_corner_with_small_distances_succeeds() {
    let at = v(0.0, 0.0, 0.0);
    let (d0, d1, d2) = (1.0, 1e-5, 1e-5);
    let cut = one(corner(
        0,
        at,
        &[v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(0.0, 0.0, 10.0)],
        [d0, d1, d2],
    ));
    assert!(near(cut.points[0], v(d0, 0.0, 0.0)));
    assert!(near(cut.points[1], v(0.0, d1, 0.0)));
    assert!(near(cut.points[2], v(0.0, 0.0, d2)));
    assert!((cut.volume - d0 * d1 * d2 / 6.0).abs() < 1e-20);
    holds(&cut, at);
}

#[test]
fn distance_equal_to_edge_length_places_cut_point_at_far_vertex() {
    let at = v(60.0, 40.0, 25.0);
    let far_x = v(0.0, 40.0, 25.0);
    let far_y = v(60.0, 0.0, 25.0);
    let far_z = v(60.0, 40.0, 0.0);
    let cut = one(corner(0, at, &[far_x, far_y, far_z], [6.0, 4.0, 25.0]));
    assert!(near(cut.points[0], v(54.0, 40.0, 25.0)));
    assert!(near(cut.points[1], v(60.0, 36.0, 25.0)));
    assert_eq!(cut.points[2], far_z, "exact far vertex when d == length");
    assert!((cut.volume - 6.0 * 4.0 * 25.0 / 6.0).abs() < TOL);
    holds(&cut, at);

    // Rounding of a rotated/shifted edge a few ULPs shorter than `d` still lands on `far`.
    let shift = v(100_000.0, -200_000.0, 50_000.0);
    let far_z_ulp = shift + v(0.0, 0.0, -25.0 + 1e-10);
    let shifted = one(corner(
        0,
        shift,
        &[
            shift + v(-60.0, 0.0, 0.0),
            shift + v(0.0, -40.0, 0.0),
            far_z_ulp,
        ],
        [6.0, 4.0, 25.0],
    ));
    assert_eq!(shifted.points[2], far_z_ulp);
    // An unrelated large coordinate along an orthogonal axis (x = 1e8 on a Z edge of length 25)
    // must not widen the Z tolerance: shorter distances still interpolate and overshoots still
    // refuse.
    let far_x_at = v(1e8, 0.0, 0.0);
    let far_x_edges = [
        v(1e8 + 60.0, 0.0, 0.0),
        v(1e8, 40.0, 0.0),
        v(1e8, 0.0, 25.0),
    ];
    let translated_short = one(corner(0, far_x_at, &far_x_edges, [6.0, 4.0, 24.999999]));
    assert!((translated_short.points[2].z - 24.999999).abs() < 1e-12);
    assert!(matches!(
        plan(
            &[corner(0, far_x_at, &far_x_edges, [6.0, 4.0, 25.000001])],
            1e-6
        ),
        Err(Refusal::TooLong { .. })
    ));
    // A genuine overshoot past the edge is still refused.
    assert!(matches!(
        plan(
            &[corner(
                0,
                at,
                &[far_x, far_y, far_z],
                [6.0, 4.0, 25.0 + 1e-6]
            )],
            1e-6
        ),
        Err(Refusal::TooLong { .. })
    ));
    // A genuinely shorter distance (1e-5 short) is not snapped to `far`.
    let short = one(corner(
        0,
        at,
        &[far_x, far_y, far_z],
        [6.0, 4.0, 25.0 - 1e-5],
    ));
    assert!((short.points[2].z - 1e-5).abs() < 1e-12);
}
