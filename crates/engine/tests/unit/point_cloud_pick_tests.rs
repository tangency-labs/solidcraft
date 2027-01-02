use solidcraft_doc::IDENTITY;
use solidcraft_doc::point_cloud::{ColorBy, Colors, PointCloud, Points, Up};

use super::*;
use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;

const EPS: f64 = 1e-9;

/// A cloud with the given points (mm, from `origin`), placed by `transform`.
fn cloud(points: &[[f32; 3]], origin: Vec3, transform: solidcraft_doc::Mat) -> PointCloud {
    let flat: Vec<f32> = points.iter().flatten().copied().collect();
    PointCloud {
        id: solidcraft_doc::ids::ObjectId::numbered(1),
        name: "Scan".into(),
        file: "scan.ply".into(),
        origin,
        points: Points::new(flat.into()),
        colors: Colors::default(),
        source_points: points.len() as u64,
        units: "mm".into(),
        up: Up::Z,
        transform,
        point_size: 2.0,
        color_by: ColorBy::File,
        color: None,
        height_range: None,
        visible: true,
        complex: Default::default(),
        color_property: None,
        filters: Vec::new(),
        source: String::new(),
        max_points: None,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < EPS
}

#[test]
fn a_sample_above_a_raised_top_plane_projects_straight_down() {
    let plane = Plane { origin: Vec3::new(10.0, 20.0, 5.0), x: Vec3::X, y: Vec3::Y };
    let p = project_onto_sketch(Vec3::new(13.0, 24.0, 8.0), &plane).expect("finite");
    assert!(close(p.local.x, 3.0) && close(p.local.y, 4.0), "{p:?}");
    assert!(close(p.off_plane, 3.0), "{p:?}");
}

#[test]
fn a_sample_below_the_plane_has_a_negative_offset() {
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 5.0), x: Vec3::X, y: Vec3::Y };
    let p = project_onto_sketch(Vec3::new(1.0, 2.0, 1.5), &plane).expect("finite");
    assert!(close(p.local.x, 1.0) && close(p.local.y, 2.0), "{p:?}");
    assert!(close(p.off_plane, -3.5), "{p:?}");
}

/// Acceptance criterion 1 of #14352: a known sample on a moved and turned cloud lands on the
/// expected local coordinates of a sketch plane away from the origin.
#[test]
fn a_sample_of_a_moved_and_turned_cloud_lands_where_expected_on_an_off_origin_plane() {
    // A quarter turn about Z ((x, y, z) -> (-y, x, z)), then 100 mm along X.
    let turn_and_move = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
    let c = cloud(&[[0.0, 0.0, 0.0], [1.0, 2.0, 3.0]], Vec3::new(5.0, 0.0, 0.0), turn_and_move);
    // The point sits at (5 + 1, 2, 3) = (6, 2, 3) in the cloud's frame, (-2, 6, 3) turned and
    // (98, 6, 3) moved.
    let sample = c.world_point(1).expect("point 1");
    assert!(close(sample.x, 98.0) && close(sample.y, 6.0) && close(sample.z, 3.0), "{sample:?}");
    // A plane facing +X through x = 90: sketch x is world Y, sketch y is world Z.
    let plane = Plane { origin: Vec3::new(90.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let p = project_cloud_point(&c, 1, &plane).expect("projects");
    assert!(close(p.local.x, 6.0) && close(p.local.y, 3.0), "{p:?}");
    assert!(close(p.off_plane, 8.0), "{p:?}");
    assert_eq!(p.sample, sample);
}

#[test]
fn projection_and_offset_rebuild_the_sample_on_a_tilted_plane() {
    let plane = Plane::new(Vec3::new(-3.0, 7.0, 2.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 1.0)).expect("plane");
    let sample = Vec3::new(4.0, -2.5, 9.0);
    let p = project_onto_sketch(sample, &plane).expect("finite");
    let back = plane.to_world(p.local) + plane.normal() * p.off_plane;
    assert!(close(back.x, sample.x) && close(back.y, sample.y) && close(back.z, sample.z), "{back:?} != {sample:?}");
}

#[test]
fn a_point_the_cloud_does_not_have_projects_to_nothing() {
    let c = cloud(&[[1.0, 2.0, 3.0]], Vec3::ZERO, IDENTITY);
    assert!(project_cloud_point(&c, 1, &Plane::XY).is_none());
}

#[test]
fn a_point_that_is_not_finite_projects_to_nothing() {
    assert!(project_onto_sketch(Vec3::new(f64::NAN, 0.0, 0.0), &Plane::XY).is_none());
    assert!(project_onto_sketch(Vec3::new(0.0, f64::INFINITY, 0.0), &Plane::XY).is_none());
}

/// `view.pick` with `sketch` (#14352): a point-cloud hit says where it projects onto that sketch
/// and how far off its plane it lies, as the sketch snap places it, without the UI. Without
/// `sketch` the hit is as before; a sketch the design lacks is refused.
#[test]
fn view_pick_gives_a_cloud_hit_its_projection_onto_a_sketch() {
    use serde_json::json;
    let mut s = crate::session();
    s.execute("sketch.create", &json!({"plane": {"origin": [2, 3, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    let sketch = s.active_sketch.expect("the new sketch is active");
    s.doc_mut().point_clouds.push(cloud(&[[10.37, 1.29, 12.0]], Vec3::ZERO, IDENTITY));
    let ray = json!({"origin": [10.37, 1.29, 50.0], "dir": [0, 0, -1]});

    let r = s.execute("view.pick", &json!({"rays": [ray], "cloud_radius": 0.5, "sketch": sketch})).unwrap();
    let hit = &r["hits"][0];
    assert_eq!(hit["point_index"], 0, "{r}");
    let at = |i: usize| hit["sketch_point"][i].as_f64().unwrap_or(f64::NAN);
    // The cloud's coordinates are f32: 10.37 and 1.29 come back within about 1e-6.
    assert!((at(0) - 8.37).abs() < 1e-5 && (at(1) + 1.71).abs() < 1e-5, "{r}");
    assert!((hit["off_plane"].as_f64().unwrap_or(f64::NAN) - 7.0).abs() < 1e-9, "{r}");

    let r = s.execute("view.pick", &json!({"rays": [ray], "cloud_radius": 0.5})).unwrap();
    assert!(r["hits"][0].get("sketch_point").is_none() && r["hits"][0].get("off_plane").is_none(), "{r}");

    let e = s.execute("view.pick", &json!({"rays": [ray], "cloud_radius": 0.5, "sketch": sketch + 1000})).unwrap_err().to_string();
    assert!(e.contains("no sketch"), "{e}");
}
