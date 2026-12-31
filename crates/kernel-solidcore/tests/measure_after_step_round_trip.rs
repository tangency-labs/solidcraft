//! #12760: a round tube measures the same after a STEP export and import.
//!
//! The tube's cylinders have their seams on their frames' x axes; read back, each seam's angle
//! came a rounding short of a whole turn, the cylinder's NURBS form started a quarter early and
//! its last quarter was off the form: the tube measured 14 % over.

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Surface};
use solidcraft_kernel::{Body, BoolOp, boolean, cylinder, faces_closest, measure_mass, pieces_touch, step_export, step_import};

#[test]
fn a_tube_measures_the_same_after_a_step_round_trip() {
    // The report's handrail: a round tube 42.4 x 2.6 along (4274.44, 0, 2730.16).
    let d: [f64; 3] = [9079.496433 - 4805.058271, 0.0, 6471.008415 - 3740.849768];
    let len = (d[0] * d[0] + d[2] * d[2]).sqrt();
    let axis = Vec3::new(d[0] / len, 0.0, d[2] / len);
    for base in [Vec3::new(0.0, 447.0, 0.0), Vec3::new(4805.058271, 447.0, 3740.849768)] {
        let outer = cylinder(base, axis, 21.2, len).unwrap();
        let inner = cylinder(Vec3::new(base.x - axis.x, base.y, base.z - axis.z), axis, 18.6, len + 2.0).unwrap();
        let tube = boolean(&outer, &inner, BoolOp::Cut).unwrap().unwrap();
        let built = measure_mass(&tube).unwrap();
        let read = step_import(&step_export(&[&tube], "test").unwrap()).unwrap();
        let back = measure_mass(&read.bodies[0].body).unwrap();
        let exact = std::f64::consts::PI * (21.2_f64.det_powi(2) - 18.6_f64.det_powi(2)) * len;
        assert!((built.volume - exact).abs() < 1e-6 * exact, "built at {base:?}: {} against {exact}", built.volume);
        assert!((back.volume - exact).abs() < 1e-6 * exact, "read back at {base:?}: {} against {exact}", back.volume);
        assert!((back.area - built.area).abs() < 1e-6 * built.area, "read back at {base:?}: area {} against {}", back.area, built.area);
        let (c, b) = (back.centroid, built.centroid);
        let off = ((c.x - b.x).det_powi(2) + (c.y - b.y).det_powi(2) + (c.z - b.z).det_powi(2)).sqrt();
        // At the measure's accuracy (1e-6 of the tube's length); unfixed, thousands of mm off.
        assert!(off < 1e-6 * len, "read back at {base:?}: centre {:?} against {:?}", back.centroid, built.centroid);
    }
}

#[test]
fn tiny_ellipsoid_step_round_trip_far_from_origin() {
    use solidcraft_kernel::{sphere, transform_matrix};
    let expected = 4.0 / 3.0 * std::f64::consts::PI * 0.001 * 1.25;
    // The issue's own turn and move (#29923: its `solid.move` rows, here as columns), the same
    // turn kept at the origin, and a second turn 100 m out along every axis.
    let issue = [[0.6, 0.8, 0.0, 0.0], [-0.224, 0.168, 0.96, 0.0], [0.768, -0.576, 0.28, 0.0], [100_000.0, -200_000.0, 50_000.0, 1.0]];
    let at_origin = [issue[0], issue[1], issue[2], [0.0, 0.0, 0.0, 1.0]];
    let other = [[0.6, 0.8, 0.0, 0.0], [-0.48, 0.36, 0.8, 0.0], [0.64, -0.48, 0.6, 0.0], [100_000.0, 100_000.0, 100_000.0, 1.0]];
    for placed in [issue, at_origin, other] {
        let ball = sphere(Vec3::new(0.0, 0.0, 0.0), 0.1).unwrap();
        let scaled = transform_matrix(&ball, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.25, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        let body = transform_matrix(&scaled, placed).unwrap();
        let read = step_import(&step_export(&[&body], "ellipsoid").unwrap()).unwrap();
        assert_eq!(read.bodies.len(), 1);
        let mass = measure_mass(&read.bodies[0].body).unwrap();
        eprintln!("at {:?}: volume={}, expected={expected}", placed[3], mass.volume);
        assert!((mass.volume - expected).abs() <= expected * 1e-9);
    }
}

#[test]
fn touches_within_finds_a_shared_box_face_and_rejects_a_one_mm_gap() {
    use solidcraft_kernel::box_solid;

    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let touching = box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap();
    let apart = box_solid(Vec3::new(11.0, 0.0, 0.0), Vec3::new(21.0, 10.0, 10.0)).unwrap();
    let tol = a.tolerance().max(touching.tolerance());
    assert_eq!(a.touches_within(&touching, tol).unwrap(), Some(true));
    assert_eq!(a.touches_within(&apart, tol).unwrap(), Some(false));
}

#[test]
fn pieces_touch_answers_each_pair_as_touches_within() {
    let cube = |x: f64| solidcraft_kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 10.0)).unwrap();
    let pieces = [cube(0.0), cube(10.0), cube(11.0)];
    let tol = pieces.iter().map(Body::tolerance).fold(0.0, f64::max);
    let pairs = [([0, 1], tol), ([0, 2], tol), ([2, 1], tol), ([0, 2], 1.5)];
    let answers = pieces_touch(&pieces, &pairs).unwrap();
    // The first two share a face, the third stands 1 mm off the first and runs through the second;
    // 1.5 mm reaches it from the first.
    assert_eq!(answers, vec![Some(true), Some(false), Some(true), Some(true)]);
    for (([a, b], tol), answer) in pairs.into_iter().zip(answers) {
        assert_eq!(pieces[a].touches_within(&pieces[b], tol).unwrap(), answer);
    }
    assert_eq!(pieces_touch(&pieces, &[([0, 3], tol)]).unwrap(), vec![None], "there is no fourth piece");
    assert_eq!(pieces_touch(&pieces, &[([0, 0], tol), ([3, 3], tol)]).unwrap(), vec![Some(true), None], "a piece touches itself");
}

/// The wall alone of a cylinder of `radius` and length 4 on the z axis, as a sheet's record.
fn wall_record(radius: f64) -> solidcore_record::brep::Brep {
    let cylinder = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), radius, 4.0).unwrap();
    let record = solidcraft_kernel::surfaces::copy_faces(&cylinder, &[Vec3::new(0.0, radius, 2.0)]).unwrap().record().clone();
    assert!(matches!(record.faces.as_slice(), [f] if matches!(f.surface, Surface::Cylinder { .. })));
    record
}

/// Scale an edge curve of [`wall_record`] by `out` across the z axis; its parameters stay.
fn move_out(curve: &mut Curve, out: f64) {
    match curve {
        Curve::Line { start, end } => {
            for p in [start, end] {
                p[0] *= out;
                p[1] *= out;
            }
        }
        Curve::Circle { radius, .. } => *radius *= out,
        Curve::Spline { points, .. } => {
            for p in points {
                p[0] *= out;
                p[1] *= out;
            }
        }
        Curve::RationalSpline { homogeneous, .. } => {
            for p in homogeneous {
                p[0] *= out;
                p[1] *= out;
            }
        }
        other => panic!("a wall's edge is a line, a circle, or a spline: {other:?}"),
    }
}

#[test]
fn touches_within_keeps_off_cylinder_boundary_contact() {
    // Keep the exact radius-2 boundary curves, but label their supporting wall radius 1.
    // The seam at (2, 0, z) touches the box, a full unit outside that radius band.
    let mut record = wall_record(2.0);
    let face = &mut record.faces[0];
    if let Surface::Cylinder { radius, .. } = &mut face.surface {
        *radius = 1.0;
    }
    let sheet = Body::from_record(record).unwrap();
    assert!(sheet.record().faces[0].nurbs.is_some());
    let (built, order) = solidcore_ops::Body::from_record(sheet.record(), true).unwrap();
    assert!(built.face_cylinder_band(&order, 0, 1e-5).unwrap().is_none());
    let other = solidcraft_kernel::box_solid(Vec3::new(2.0, -0.1, 3.9), Vec3::new(2.1, 0.1, 4.1)).unwrap();
    let tol = 1e-5;
    let faces: Vec<_> = (0..other.record().faces.len()).collect();
    let exact = faces_closest(&sheet, &[0], &other, &faces).unwrap().unwrap();
    assert!(exact.distance <= tol, "boundary witness: {exact:?}");
    assert_eq!(sheet.touches_within(&other, tol).unwrap(), Some(true));
    assert_eq!(other.touches_within(&sheet, tol).unwrap(), Some(true));
}

#[test]
fn touches_within_keeps_tolerant_cylinder_boundary_contact() {
    // Imported edges lie 0.0005 outside the supporting radius, inside their
    // 0.001 tolerance. The box touches the edge, not the wall's own surface, so the
    // band must count the edge where it lies.
    let radius = 2.0;
    let offset = 5e-4;
    let tolerance = 1e-3;
    let mut record = wall_record(radius);
    // Only the edges and vertices move out from the z axis; every parameter range stays.
    let out = (radius + offset) / radius;
    for edge in &mut record.edges {
        move_out(&mut edge.curve, out);
        if let Some(form) = &mut edge.nurbs {
            move_out(form, out);
        }
        edge.tolerance = tolerance;
    }
    for vertex in &mut record.vertices {
        vertex.point[0] *= out;
        vertex.point[1] *= out;
        vertex.tolerance = tolerance;
    }
    let sheet = Body::from_record(record).unwrap();
    assert!(sheet.record().faces[0].nurbs.is_some());
    let (built, order) = solidcore_ops::Body::from_record(sheet.record(), true).unwrap();
    let band = built.face_cylinder_band(&order, 0, 1e-5).unwrap().expect("tolerant boundary must retain a band").range;
    assert!(band.hi >= radius + offset && band.hi < radius + 0.01);
    let other = solidcraft_kernel::box_solid(Vec3::new(radius + offset, -0.1, 3.9), Vec3::new(radius + offset + 0.1, 0.1, 4.1)).unwrap();
    let tol = 1e-5;
    assert!(offset > tol && offset < tolerance);
    // The surface alone, widened by the contact tolerance and the least face reach (1e-5),
    // would wrongly prune every partner.
    let narrow = radius + tol + 1e-5;
    for bounds in other.face_boxes().unwrap() {
        let radial = cad_geom::cylinder::box_axis_distances([0.0; 3], [0.0, 0.0, 1.0], bounds.min.into(), bounds.max.into()).unwrap();
        assert!(radial.lo > narrow);
    }
    let faces: Vec<_> = (0..other.record().faces.len()).collect();
    let exact = faces_closest(&sheet, &[0], &other, &faces).unwrap().unwrap();
    assert!(exact.distance <= tol, "tolerant boundary witness: {exact:?}");
    assert_eq!(sheet.touches_within(&other, tol).unwrap(), Some(true));
    assert_eq!(sheet.touches_within(&other, tol).unwrap(), Some(exact.distance <= tol));
    assert_eq!(other.touches_within(&sheet, tol).unwrap(), Some(true));
}

#[test]
fn touches_within_band_alone_rules_out_a_pair_inside_the_cylinder_box() {
    // A small box on the axis of a radius-2 wall: the face boxes overlap, so only the
    // radius band can rule the pair out, and the bodies are far from touching.
    let record = wall_record(2.0);
    let sheet = Body::from_record(record).unwrap();
    let other = solidcraft_kernel::box_solid(Vec3::new(-0.1, -0.1, 1.9), Vec3::new(0.1, 0.1, 2.1)).unwrap();
    let tol = 1e-5;
    let wall_box = sheet.face_boxes().unwrap().into_iter().next().unwrap();
    let (wall_lo, wall_hi): ([f64; 3], [f64; 3]) = (wall_box.min.into(), wall_box.max.into());
    assert!(sheet.record().faces[0].nurbs.is_some());
    let (built, order) = solidcore_ops::Body::from_record(sheet.record(), true).unwrap();
    let band = built.face_cylinder_band(&order, 0, tol).unwrap().expect("the real NURBS-backed cylinder must have a band").range;
    for bounds in other.face_boxes().unwrap() {
        let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
        let overlap = lo.iter().zip(&wall_hi).all(|(a, b)| a <= b) && wall_lo.iter().zip(&hi).all(|(a, b)| a <= b);
        assert!(overlap, "the box test alone keeps {bounds:?}");
        let radial = cad_geom::cylinder::box_axis_distances([0.0; 3], [0.0, 0.0, 1.0], bounds.min.into(), bounds.max.into()).unwrap();
        assert!(radial.hi < band.lo, "the band rules out {bounds:?}");
    }
    let faces: Vec<_> = (0..other.record().faces.len()).collect();
    let exact = faces_closest(&sheet, &[0], &other, &faces).unwrap().unwrap();
    assert!(exact.distance > 1.0, "{exact:?}");
    assert_eq!(sheet.touches_within(&other, tol).unwrap(), Some(false));
    assert_eq!(other.touches_within(&sheet, tol).unwrap(), Some(false));
}

#[test]
fn touches_within_nonunit_cylinder_frame_is_rejected_at_record_entry() {
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 1.0, 4.0).unwrap();
    let mut record = cylinder.record().clone();
    let face = record.faces.iter_mut().find(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
    if let Surface::Cylinder { frame, .. } = &mut face.surface {
        frame.x_axis = [2.0, 0.0, 0.0];
    }
    let err = Body::from_record(record).expect_err("a nonunit frame must not enter a distance query");
    assert!(err.to_string().contains("nonorthonormal frame"), "{err}");
}
