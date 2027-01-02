//! A point just inside a solid cylinder, near the top of its circle, classifies as inside.
//! The classification fires a ray along +x first (another axis first where the x line grazes
//! a cylinder); from such a point the ray leaves through the side face at a shallow angle (a
//! few degrees), and that crossing must be found.
//! SolidCraft #12539: an R1 fillet beside a 1 mm chamfer round an R30.475 outline was refused
//! as cutting the part, because the middle of the round's section, 0.08 mm inside the wall,
//! classified as outside.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test
use solidcore::math::det;

mod common;

use common::built;
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::create_cylinder;
use solidcore_ops::{Body, PointClass};
use solidcore_record::brep::Brep as Record;

const R: f64 = 30.475;
const AXIS: [f64; 2] = [-8.0, 0.0];

/// The point at `angle` degrees round the axis, `radial` from it, at height `z`.
#[allow(clippy::disallowed_methods)] // the test's sample points, not ops computing geometry
fn at(angle: f64, radial: f64, z: f64) -> [f64; 3] {
    let a = angle.to_radians();
    [
        AXIS[0] + radial * det::cos(a),
        AXIS[1] + radial * det::sin(a),
        z,
    ]
}

/// The points either side of the wall round the top of the circle that classify wrongly.
fn misclassified(cyl: &Body) -> Vec<String> {
    let mut wrong = Vec::new();
    // Round the top of the circle, where a +x ray meets the wall at a shallow angle, and below
    // it, where it meets the wall steeply. 0.075 mm either side of the wall: inside exactly when
    // nearer the axis than the radius.
    for step in 0..=60 {
        let angle = 60.0 + 0.5 * f64::from(step);
        for (radial, want) in [
            (R - 0.075, PointClass::Inside),
            (R + 0.075, PointClass::Outside),
        ] {
            for z in [1.03, 10.0, 44.0] {
                let p = at(angle, radial, z);
                let got = cyl.classify_point(p).unwrap();
                if got != want {
                    wrong.push(format!(
                        "{angle} deg, {radial} from the axis, z {z}: {got:?}, want {want:?}"
                    ));
                }
            }
        }
    }
    wrong
}

/// SolidCraft's cylinder: the extruded circle, its seam at 0.6131 rad from x, its rational
/// spline in four quarter-circle spans.
#[test]
fn points_beside_an_extruded_circle_wall_classify_by_their_distance_to_its_axis() {
    let record: Record =
        serde_json::from_str(include_str!("data/extruded_circle_r30_475.json")).unwrap();
    let cyl = Body::from_record(&record, true).unwrap().0;
    let wrong = misclassified(&cyl);
    assert!(
        wrong.is_empty(),
        "{} of 366 points misclassified:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn points_beside_a_cylinder_wall_classify_by_their_distance_to_its_axis() {
    let cyl = built(|k| create_cylinder(k, Point3::new(AXIS[0], AXIS[1], 0.0), R, 45.0));
    let wrong = misclassified(&cyl);
    assert!(
        wrong.is_empty(),
        "{} of 366 points misclassified:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Points whose rays along the axes run tangent to a cylinder, along its top or bottom plane, or
/// through its axis: beside the wall on the lines y = ±R through its tangent points (the +x ray
/// grazes it), at the height of its top face (the x and y rays run in that plane), and on the
/// axis's own lines. Each classifies by its distance to the axis and its height, as any point
/// does; a ray along a grazing axis only costs more there (16 to 43 ms a point).
#[test]
fn points_whose_axis_rays_graze_a_cylinder_classify_by_where_they_are() {
    let cyl = built(|k| create_cylinder(k, Point3::new(AXIS[0], AXIS[1], 0.0), R, 45.0));
    let mut wrong = Vec::new();
    for (p, want) in [
        // on the tangent lines y = +-R, outside the wall
        ([AXIS[0] - R - 5.0, AXIS[1] + R, 10.0], PointClass::Outside),
        ([AXIS[0] - R - 5.0, AXIS[1] - R, 10.0], PointClass::Outside),
        ([AXIS[0] + 2.0 * R, AXIS[1] - R, 44.0], PointClass::Outside),
        // the same lines, just inside the wall
        ([AXIS[0], AXIS[1] + R - 0.075, 10.0], PointClass::Inside),
        ([AXIS[0], AXIS[1] - R + 0.075, 44.0], PointClass::Inside),
        // tangent lines x = +-R (the y rays graze)
        ([AXIS[0] + R, AXIS[1] - R - 5.0, 20.0], PointClass::Outside),
        ([AXIS[0] - R + 0.075, AXIS[1], 20.0], PointClass::Inside),
        // a hair inside the top and bottom faces' planes, the x and y rays in them
        (
            [AXIS[0] + 3.0, AXIS[1] + 4.0, 45.0 - 0.075],
            PointClass::Inside,
        ),
        ([AXIS[0] + 3.0, AXIS[1] + 4.0, 0.075], PointClass::Inside),
        // above the top face over the axis, the z ray along the axis
        ([AXIS[0], AXIS[1], 50.0], PointClass::Outside),
    ] {
        let got = cyl.classify_point(p).unwrap();
        if got != want {
            wrong.push(format!("{p:?}: {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A plate whose notch has a round on its bottom edge and one on its upright edge: the spline
/// patch between them runs out to a point, where whole leaves of its subdivision lie within the
/// edges' tolerance. A +x ray through the plate beside its rim leaves through that patch
/// (SolidCraft #45733: the patch was taken as outside its own face, so the ray met nothing and
/// the points were outside the plate).
#[test]
fn points_whose_ray_leaves_through_a_patch_running_out_to_a_point_classify_by_where_they_are() {
    let case = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../solidcore/tests/kernel_cases/fillets/",
        "45733-rim-round-beside-a-patch-running-out-to-a-point.bodies.json.gz"
    );
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut flate2::read::GzDecoder::new(std::fs::File::open(case).unwrap()),
        &mut text,
    )
    .unwrap();
    let records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b1"].clone()).unwrap();
    let plate = Body::from_record(&record, true).unwrap().0;
    let mut wrong = Vec::new();
    for (p, want) in [
        // in the plate, 0 < x < 64.4 and y, z > 0, on lines that end on the patch
        ([25.0, 0.38, 0.38], PointClass::Inside),
        ([60.0, 0.3, 0.4], PointClass::Inside),
        ([25.0, 0.5, 0.5], PointClass::Inside),
        ([10.0, 1.0, 1.0], PointClass::Inside),
        // past the patch: the upright round, 1.6 about (67.6, 1.6), has y < 0.051 at x = 67.2
        ([67.2, 0.3, 0.1], PointClass::Outside),
        // below the plate and beside it
        ([25.0, 0.38, -0.38], PointClass::Outside),
        ([25.0, -0.38, 0.38], PointClass::Outside),
    ] {
        let got = plate.classify_point(p).unwrap();
        if got != want {
            wrong.push(format!("{p:?}: {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
