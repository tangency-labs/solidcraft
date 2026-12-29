//! #24590: a chamfered vertex is its corner cut off by the plane through the points `d` along its
//! three edges. The corner of a box with distances d1, d2, d3 along X, Y and Z loses the
//! tetrahedron of volume d1 d2 d3 / 6 and gains a triangle of area
//! ½ √((d1 d2)² + (d2 d3)² + (d3 d1)²) (√3/2 d² for equal distances); a corner that is not
//! square loses ⅙ |det| of its edge vectors to the points. The chamfer face is made in place of
//! the corner's three edges, as an edge chamfer's face is made in place of its edge.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::history::{Change, FaceOrigin};
use solidcraft_kernel::{Body, BoolOp, PointClass, boolean, box_solid, chamfer_vertices, extrude, transform};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).expect("a solid's volume")
}

/// A 10 x 20 x 30 block from the origin.
fn block() -> Body {
    box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0)).unwrap()
}

/// The faces made in place of edges alone: the chamfer faces.
fn chamfer_faces(b: &Body) -> Vec<usize> {
    let h = b.history().expect("a vertex chamfer keeps its history");
    h.faces
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            f.change == Change::Generated && f.origins.len() == 3 && f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. }))
        })
        .map(|(i, _)| i)
        .collect()
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-7 * want.abs().max(1.0), "{what}: {got} vs {want}");
}

#[test]
fn a_box_corner_loses_its_tetrahedron_and_gains_one_triangle() {
    let b = block();
    let d = 2.0;
    let made = chamfer_vertices(&b, &[Vec3::ZERO], [d; 3]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    close(volume(&b) - volume(&made), d * d * d / 6.0, "removed");
    assert_eq!(made.face_count(), 7);
    let faces = chamfer_faces(&made);
    assert_eq!(faces.len(), 1, "one chamfer face, named after the corner's edges");
    close(made.face_area(faces[0]).unwrap().unwrap(), 3f64.sqrt() / 2.0 * d * d, "area");
    assert_eq!(made.classify_point(v(0.3, 0.3, 0.3)).unwrap(), PointClass::Outside, "the corner is gone");
    assert_eq!(made.classify_point(v(1.0, 1.0, 0.5)).unwrap(), PointClass::Inside, "behind the cut stays");
}

#[test]
fn unequal_distances_go_along_x_then_y_then_z() {
    let b = block();
    let (d1, d2, d3) = (1.0, 2.0, 3.0);
    // The far corner: its edges leave along -X, -Y and -Z.
    let made = chamfer_vertices(&b, &[v(10.0, 20.0, 30.0)], [d1, d2, d3]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    close(volume(&b) - volume(&made), d1 * d2 * d3 / 6.0, "removed");
    let faces = chamfer_faces(&made);
    assert_eq!(faces.len(), 1);
    let area = 0.5 * ((d1 * d2).det_powi(2) + (d2 * d3).det_powi(2) + (d3 * d1).det_powi(2)).sqrt();
    close(made.face_area(faces[0]).unwrap().unwrap(), area, "area");
    // The points the plane passes through: 1 along X, 2 along Y, 3 along Z.
    for p in [v(9.0, 20.0, 30.0), v(10.0, 18.0, 30.0), v(10.0, 20.0, 27.0)] {
        assert_eq!(made.classify_point(p).unwrap(), PointClass::OnBoundary, "{p:?}");
    }
}

#[test]
fn every_corner_of_a_box_at_once() {
    let b = block();
    let d = 2.0;
    let mut corners = Vec::new();
    for x in [0.0, 10.0] {
        for y in [0.0, 20.0] {
            for z in [0.0, 30.0] {
                corners.push(v(x, y, z));
            }
        }
    }
    let made = chamfer_vertices(&b, &corners, [d; 3]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    close(volume(&b) - volume(&made), 8.0 * d * d * d / 6.0, "removed");
    assert_eq!(made.face_count(), 6 + 8);
    let faces = chamfer_faces(&made);
    assert_eq!(faces.len(), 8, "each corner's face named after its own edges");
    for f in faces {
        close(made.face_area(f).unwrap().unwrap(), 3f64.sqrt() / 2.0 * d * d, "area");
    }
}

/// A prism on the right triangle (0, 0), (10, 0), (0, 10), 10 high.
fn prism() -> Body {
    let segs = vec![
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
        Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(0.0, 10.0) },
        Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 0.0) },
    ];
    extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap()
}

#[test]
fn a_corner_of_45_degrees_loses_a_sixth_of_its_determinant() {
    // At (10, 0, 0) the edges leave along -X, along (-1, 1, 0)/√2 and along +Z. With d = 2 the
    // points are (8, 0, 0), (10 - √2, √2, 0) and (10, 0, 2): the vectors (-2, 0, 0), (-√2, √2, 0)
    // and (0, 0, 2) have |det| = 2 · √2 · 2 = 4√2, so the corner loses 4√2 / 6 = 2√2 / 3.
    let b = prism();
    let d = 2.0;
    let made = chamfer_vertices(&b, &[v(10.0, 0.0, 0.0)], [d; 3]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    let s = 2f64.sqrt();
    let (o, p0, p1, p2) = (v(10.0, 0.0, 0.0), v(8.0, 0.0, 0.0), v(10.0 - s, s, 0.0), v(10.0, 0.0, 2.0));
    let (a, b2, c) = (p0 - o, p1 - o, p2 - o);
    let det = a.x * (b2.y * c.z - b2.z * c.y) - a.y * (b2.x * c.z - b2.z * c.x) + a.z * (b2.x * c.y - b2.y * c.x);
    close(det.abs() / 6.0, 2.0 * s / 3.0, "the closed form");
    close(volume(&b) - volume(&made), 2.0 * s / 3.0, "removed");
    // The triangle (8, 0, 0), (10 - √2, √2, 0), (10, 0, 2): half the length of
    // (2√2, 2√2 - 4, -2√2), ½ √(40 - 16√2).
    let faces = chamfer_faces(&made);
    assert_eq!(faces.len(), 1);
    close(made.face_area(faces[0]).unwrap().unwrap(), 0.5 * (40.0 - 16.0 * s).sqrt(), "area");
}

#[test]
fn what_is_not_a_plain_corner_is_refused() {
    let b = block();
    let refused = |picks: &[Vec3], d: [f64; 3]| chamfer_vertices(&b, picks, d).unwrap_err().to_string();
    // No vertex there.
    assert!(refused(&[v(5.0, 10.0, 15.0)], [1.0; 3]).contains("no vertex"));
    // A distance that is not positive or not finite.
    assert!(refused(&[Vec3::ZERO], [0.0, 1.0, 1.0]).contains("more than 0"));
    assert!(refused(&[Vec3::ZERO], [-1.0; 3]).contains("more than 0"));
    assert!(refused(&[Vec3::ZERO], [f64::NAN; 3]).contains("more than 0"));
    // Longer than the X edge (10).
    assert!(refused(&[Vec3::ZERO], [10.1, 1.0, 1.0]).contains("longer than"));
    // The same vertex twice.
    assert!(refused(&[Vec3::ZERO, Vec3::ZERO], [1.0; 3]).contains("twice"));
    // Two corners whose cuts overlap on the 10 long X edge between them: 5.1 + 5.1 exceeds it.
    assert!(refused(&[Vec3::ZERO, v(10.0, 0.0, 0.0)], [5.1, 1.0, 1.0]).contains("overlap on the edge"));
    // 5.0 + 5.0 meets at the midpoint (valid), and 4.9 + 4.9 leaves a segment.
    let meeting = chamfer_vertices(&b, &[Vec3::ZERO, v(10.0, 0.0, 0.0)], [5.0, 1.0, 1.0]).unwrap();
    assert!(meeting.validity().is_empty(), "{:?}", meeting.validity());
    close(volume(&b) - volume(&meeting), 2.0 * 5.0 / 6.0, "two corners meeting on an edge");
    assert_eq!(chamfer_faces(&meeting).len(), 2);
    let both = chamfer_vertices(&b, &[Vec3::ZERO, v(10.0, 0.0, 0.0)], [4.9, 1.0, 1.0]).unwrap();
    close(volume(&b) - volume(&both), 2.0 * 4.9 / 6.0, "two corners sharing an edge");
    // No vertex picked.
    assert!(chamfer_vertices(&b, &[], [1.0; 3]).is_err());
}

#[test]
fn a_concave_corner_and_a_curved_edge_are_refused() {
    // An L: the block with the quarter x > 5, y > 10 cut away. At (5, 10, 30) the inner upright
    // edge meets the two top edges of the notch: the corner is concave.
    let b = block();
    let notch = box_solid(v(5.0, 10.0, -1.0), v(11.0, 21.0, 31.0)).unwrap();
    let l = boolean(&b, &notch, BoolOp::Cut).unwrap().unwrap();
    assert!(chamfer_vertices(&l, &[v(5.0, 10.0, 30.0)], [1.0; 3]).is_err());
    // A cylinder's vertex is on its circles.
    let c = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let rec = c.record();
    let p = rec.vertices.first().expect("a cylinder has a vertex on its circles").point;
    let err = chamfer_vertices(&c, &[v(p[0], p[1], p[2])], [1.0; 3]).expect_err("a vertex on a circle is no corner of three straight edges");
    assert!(err.to_string().contains("Vertex Chamfer"), "{err}");
}

/// A 100 x 100 x 40 plate from the origin with a pocket 40 x 40 x 20 open at the top, from
/// (30, 30, 20) to (70, 70, 40).
fn pocketed_plate() -> Body {
    let plate = box_solid(Vec3::ZERO, v(100.0, 100.0, 40.0)).unwrap();
    let pocket = box_solid(v(30.0, 30.0, 20.0), v(70.0, 70.0, 41.0)).unwrap();
    boolean(&plate, &pocket, BoolOp::Cut).unwrap().unwrap()
}

#[test]
fn a_concave_corner_is_refused_on_a_large_body_too() {
    // The pocket's top corner (30, 30, 40) is concave: its edges leave along +X and +Y on the
    // rim and down -Z into the pocket. Whatever the tool takes there is not the tetrahedron of
    // d = 1 (1/6 mm³), however large the body (400000 mm³ of plate, 1e-6 of it is 0.4 mm³).
    let plate = pocketed_plate();
    close(volume(&plate), 100.0 * 100.0 * 40.0 - 40.0 * 40.0 * 20.0, "the plate");
    assert!(chamfer_vertices(&plate, &[v(30.0, 30.0, 40.0)], [1.0; 3]).is_err());
}

#[test]
fn a_convex_corner_of_a_large_body_loses_exactly_d_cubed_over_six() {
    // The plate's corner (0, 0, 0) is convex: d = 1 takes 1 * 1 * 1 / 6 mm³ from 400000 mm³; with
    // the pocket in the body the same corner is still the one tetrahedron.
    let plate = pocketed_plate();
    let made = chamfer_vertices(&plate, &[Vec3::ZERO], [1.0; 3]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    close(volume(&plate) - volume(&made), 1.0 / 6.0, "removed");
    assert_eq!(chamfer_faces(&made).len(), 1);
}

/// #32077: a distance equal to an edge's length places the cutting plane through the edge's far
/// vertex, cutting away the full tetrahedron of volume `d1 * d2 * d3 / 6` and leaving one valid
/// solid whose chamfer triangle meets the far vertex.
#[test]
fn issue_32077_distance_equal_to_edge_length_cuts_the_corner_to_its_far_vertex() {
    // Rotate a point around `axis` (unit) by `angle` using Rodrigues' formula, matching `transform`.
    let rot = |p: Vec3, axis: Vec3, angle: f64| -> Vec3 {
        let c = angle.det_cos();
        let s = angle.det_sin();
        let k_dot_p = axis.x * p.x + axis.y * p.y + axis.z * p.z;
        let k_cross_p = Vec3::new(axis.y * p.z - axis.z * p.y, axis.z * p.x - axis.x * p.z, axis.x * p.y - axis.y * p.x);
        Vec3::new(
            p.x * c + k_cross_p.x * s + axis.x * k_dot_p * (1.0 - c),
            p.y * c + k_cross_p.y * s + axis.y * k_dot_p * (1.0 - c),
            p.z * c + k_cross_p.z * s + axis.z * k_dot_p * (1.0 - c),
        )
    };
    let axis_len = 3f64.sqrt();
    let axis = Vec3::new(1.0 / axis_len, 1.0 / axis_len, 1.0 / axis_len);
    // 0.25 rad (~14.3 deg) keeps the box's X, Y, Z edges strictly most along world X, Y, Z.
    let angle = 0.25;

    for (label, scale, turned, shift) in [
        ("scale 0.01 turned", 0.01, true, Vec3::ZERO),
        ("scale 1 origin", 1.0, false, Vec3::ZERO),
        ("scale 1 turned+far", 1.0, true, v(100_000.0, -200_000.0, 50_000.0)),
        ("scale 1000 origin", 1000.0, false, Vec3::ZERO),
    ] {
        let (a, b, c) = (60.0 * scale, 40.0 * scale, 25.0 * scale);
        let (d1, d2, d3) = (6.0 * scale, 4.0 * scale, 25.0 * scale);
        let mut body = box_solid(Vec3::ZERO, v(a, b, c)).unwrap();
        let mut corner = v(a, b, c);
        let mut far_z = v(a, b, 0.0);
        if turned {
            body = transform(&body, shift, Vec3::ZERO, axis, angle).unwrap();
            corner = rot(corner, axis, angle) + shift;
            far_z = rot(far_z, axis, angle) + shift;
        }
        let made = chamfer_vertices(&body, &[corner], [d1, d2, d3]).unwrap_or_else(|e| panic!("{label}: chamfer failed: {e}"));
        assert!(made.validity().is_empty(), "{label}: {:?}", made.validity());
        let expected_removed = d1 * d2 * d3 / 6.0;
        let expected_vol = a * b * c - expected_removed;
        let got_vol = volume(&made);
        assert!((got_vol - expected_vol).abs() <= 1e-6 * expected_vol, "{label}: volume {got_vol} vs {expected_vol}");
        assert_eq!(made.face_count(), 7, "{label}: 6 box faces + 1 chamfer triangle");
        let faces = chamfer_faces(&made);
        assert_eq!(faces.len(), 1, "{label}: one chamfer face");
        let expected_area = 0.5 * ((d1 * d2).det_powi(2) + (d2 * d3).det_powi(2) + (d3 * d1).det_powi(2)).sqrt();
        let got_area = made.face_area(faces[0]).unwrap().unwrap();
        assert!((got_area - expected_area).abs() <= 1e-6 * expected_area, "{label}: area {got_area} vs {expected_area}");
        assert_eq!(made.classify_point(far_z).unwrap(), PointClass::OnBoundary, "{label}: far vertex lies on the chamfer triangle");
    }

    // All three edges cut to their far vertices on a unit-scale block (removes a*b*c/6).
    let cube = block();
    let made = chamfer_vertices(&cube, &[Vec3::ZERO], [10.0, 20.0, 30.0]).unwrap();
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    close(volume(&cube) - volume(&made), 10.0 * 20.0 * 30.0 / 6.0, "all three full edges");
    assert_eq!(made.face_count(), 7);
    assert_eq!(chamfer_faces(&made).len(), 1);

    // All 8 corners of a 10x10x10 cube cut by d = 5 (every edge split 5 + 5): a cuboctahedron
    // with 6 square faces + 8 triangular chamfer faces = 14 faces and volume 1000 * 5/6.
    let unit_cube = box_solid(Vec3::ZERO, v(10.0, 10.0, 10.0)).unwrap();
    let mut all_eight = Vec::new();
    for x in [0.0, 10.0] {
        for y in [0.0, 10.0] {
            for z in [0.0, 10.0] {
                all_eight.push(v(x, y, z));
            }
        }
    }
    let cuboctahedron = chamfer_vertices(&unit_cube, &all_eight, [5.0; 3]).unwrap();
    assert!(cuboctahedron.validity().is_empty(), "{:?}", cuboctahedron.validity());
    close(volume(&cuboctahedron), 1000.0 * 5.0 / 6.0, "cuboctahedron volume");
    assert_eq!(cuboctahedron.face_count(), 14);
    assert_eq!(chamfer_faces(&cuboctahedron).len(), 8);

    // Two corners meeting at the midpoint of a shared edge on a turned+far block.
    let far_shift = v(100_000.0, -200_000.0, 50_000.0);
    let moved = transform(&cube, far_shift, Vec3::ZERO, axis, angle).unwrap();
    let c0 = rot(Vec3::ZERO, axis, angle) + far_shift;
    let c1 = rot(v(10.0, 0.0, 0.0), axis, angle) + far_shift;
    let met = chamfer_vertices(&moved, &[c0, c1], [5.0, 1.0, 1.0]).unwrap();
    assert!(met.validity().is_empty(), "{:?}", met.validity());
    close(volume(&moved) - volume(&met), 2.0 * 5.0 / 6.0, "turned+far two corners meeting");
    assert_eq!(chamfer_faces(&met).len(), 2);
}
