//! Sketch points snap to point-cloud samples (#14352) and to model edges (#25242).
#![allow(clippy::unwrap_used)]
use cad_values::{Vec2, Vec3};
use serde_json::json;
use solidcraft_engine::doc::point_cloud::{ColorBy, Colors, PointCloud, Points};
use solidcraft_engine::geom::prelude::*;
use solidcraft_viewport::Camera;

use crate::scenario::Harness;
use crate::viewport::Proj;

/// The traced sample, in the design. Away from the grid on purpose, so a grid snap can't land on
/// its projection by chance.
const SAMPLE: [f32; 3] = [10.37, 1.29, 12.0];
/// The sketch plane: parallel to XY, through (2, 3, 5).
const PLANE_ORIGIN: [f64; 3] = [2.0, 3.0, 5.0];
/// Where the sample projects onto the sketch plane, in sketch coordinates: (10.37 - 2, 1.29 - 3).
const PROJECTED: [f64; 2] = [8.37, -1.71];
/// How far the sample lies above the sketch plane: 12 - 5.
const OFF_PLANE: f64 = 7.0;
/// Agreement allowed for values that went through the cloud's f32 coordinates.
const F32_EPS: f64 = 1e-5;

fn cloud(visible: bool) -> PointCloud {
    cloud_of(&[SAMPLE], visible)
}

/// A cloud of `points` (design mm), placed where its file put it.
fn cloud_of(points: &[[f32; 3]], visible: bool) -> PointCloud {
    PointCloud {
        id: solidcraft_engine::doc::ids::ObjectId::numbered(1),
        name: "Scan".into(),
        file: "scan.ply".into(),
        origin: Vec3::ZERO,
        points: Points::new(points.iter().flatten().copied().collect::<Vec<f32>>().into()),
        colors: Colors::default(),
        source_points: points.len() as u64,
        units: "mm".into(),
        up: Default::default(),
        transform: solidcraft_engine::doc::IDENTITY,
        point_size: 4.0,
        color_by: ColorBy::File,
        color: None,
        height_range: None,
        visible,
        complex: Default::default(),
        color_property: None,
        filters: Vec::new(),
        source: String::new(),
        max_points: None,
    }
}

/// A sketch on the raised plane, the cloud, and a camera looking down at a slant, so the cursor's
/// ray meets the sketch plane well away from the sample's straight-down projection.
fn fixture(snap: bool, visible: bool) -> (Harness, Proj, egui::Pos2) {
    fixture_with(snap, cloud(visible))
}

/// [`fixture`] with a cloud of the test's own; the cursor is still over [`SAMPLE`].
fn fixture_with(snap: bool, cloud: PointCloud) -> (Harness, Proj, egui::Pos2) {
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.preferences.sketch_open_look_at = false;
    h.app.preferences.sketch_snap_to_point_clouds = snap;
    h.step(&json!({"call": "engine.execute", "params": {"command": "sketch.create", "params": {
        "plane": {"origin": PLANE_ORIGIN, "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}
    }}}))
    .unwrap();
    h.app.session.doc_mut().point_clouds.push(cloud);
    h.app.cam =
        Camera { target: Vec3::new(10.0, 1.0, 8.0), yaw: 0.4, pitch: 0.9, roll: 0.0, distance: 100.0, fov: 0.0, up: Default::default(), frame: None };
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(960.0, 600.0));
    let cam = h.app.cam;
    let proj = Proj { cam, vp: cam.view_proj(960.0 / 600.0, crate::viewport::scene_radius(&h.app)), rect, bounds: None };
    let sample = Vec3::new(f64::from(SAMPLE[0]), f64::from(SAMPLE[1]), f64::from(SAMPLE[2]));
    let at = proj.to_screen(sample).unwrap();
    (h, proj, at)
}

fn near(p: Vec2, want: [f64; 2]) -> bool {
    (p.x - want[0]).abs() < F32_EPS && (p.y - want[1]).abs() < F32_EPS
}

/// Acceptance criterion 2 of #14352: the point lands on the sample's straight projection onto
/// the plane, with the right offset, not where the cursor's ray meets the plane.
#[test]
fn a_sketch_point_snaps_to_the_projection_of_a_cloud_sample_not_the_cursor_ray() {
    let (h, proj, at) = fixture(true, true);
    // Where the ray under the cursor meets the sketch plane: the point without the snap.
    let (o, d) = proj.ray(at);
    let plane = cad_values::Plane { origin: Vec3::new(PLANE_ORIGIN[0], PLANE_ORIGIN[1], PLANE_ORIGIN[2]), x: Vec3::X, y: Vec3::Y };
    let ray_point = plane.to_local(plane.intersect_ray(o, d).unwrap());
    assert!(ray_point.dist(Vec2::new(PROJECTED[0], PROJECTED[1])) > 1.0, "the slanted view must separate the two: {ray_point:?}");

    let (p, arg) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(near(p, PROJECTED), "snapped to {p:?}, want {PROJECTED:?}");
    // No snap argument: nothing ties the point to the cloud.
    assert_eq!(arg, None);
    let snap = crate::sketch_tools::cloud_snap().expect("the snap names the sample it took");
    assert!(near(snap.local, PROJECTED), "{snap:?}");
    assert!((snap.off_plane - OFF_PLANE).abs() < F32_EPS, "{snap:?}");
}

/// The off-plane label is a reading: float noise from the cloud's f32 samples never shows, and
/// it follows the Length decimals preference and the design's unit (found in the #14352 demo,
/// where a sample 20 mm up read "20.0000000011 mm").
#[test]
fn the_off_plane_label_is_rounded_to_the_length_decimals() {
    let mut h = Harness::new();
    h.app.preferences.length_decimals = 2;
    let label = crate::sketch_tools::cloud_snap_label(&h.app, -20.000_000_001_1);
    assert!(label.starts_with("20.00 mm") && !label.contains("0000000011"), "{label}");
    h.app.preferences.length_decimals = 0;
    assert!(crate::sketch_tools::cloud_snap_label(&h.app, 20.4).starts_with("20 mm"));
}

/// With the preference off (the default) a cloud takes no snap, as before #14352.
#[test]
fn with_the_preference_off_a_cloud_takes_no_snap() {
    assert!(!crate::prefs::Prefs::default().sketch_snap_to_point_clouds);
    let (h, proj, at) = fixture(false, true);
    let (p, arg) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(arg, None);
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// A hidden cloud's samples can't take the snap.
#[test]
fn a_hidden_cloud_takes_no_snap() {
    let (h, proj, at) = fixture(true, false);
    let (p, _) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// The active sketch's point nearest `want`, if one is within the f32 agreement.
fn point_near(h: &Harness, want: [f64; 2]) -> Option<Vec2> {
    let st = crate::open_meshing::session_world(&h.app.session);
    let sk = &st.sketch(h.app.session.active_sketch?)?.sketch;
    sk.points.iter().map(|p| p.pos).find(|p| near(*p, want))
}

/// The whole flow of #14352 through the app: the Point tool over the sample shows how far off the
/// plane it is, the click places the point at the projection, undo and redo keep it there, saving
/// and opening keep it there, and reloading, moving and then deleting the cloud leave it where it is.
#[test]
fn a_traced_point_shows_its_offset_and_stays_put_when_the_cloud_moves_or_goes() {
    let (mut h, _, _) = fixture(true, true);
    h.app.home.open = false;
    let sample = json!({"world": [f64::from(SAMPLE[0]), f64::from(SAMPLE[1]), f64::from(SAMPLE[2])]});
    for s in [
        json!({"camera": {"yaw": 0.4, "pitch": 0.9}}),
        json!({"frames": 3}),
        json!({"start": "sketch.point"}),
        json!({"move": sample}),
        json!({"expect": {"count": {"name": "sketch_cloud_snap_off_plane_mm", "value": OFF_PLANE}}}),
        json!({"click": sample}),
        json!({"frames": 2}),
    ] {
        h.step(&s).unwrap();
    }
    let placed = point_near(&h, PROJECTED).expect("the click placed the point at the sample's projection");

    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(point_near(&h, PROJECTED), None, "undo takes the point away");
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(point_near(&h, PROJECTED), Some(placed), "redo puts it back where it was");

    // Saved and opened again, the point is where it was placed.
    let dir = std::env::temp_dir().join(format!("solidcraft-cloud-snap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("traced.solidcraft");
    h.app.run("file.save_as", json!({"path": path})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    let mut reopened = solidcraft_engine::Session::default();
    reopened.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let st = reopened.world_state().unwrap();
    let points = &st.sketch(sketch).expect("the sketch is saved").sketch.points;
    assert!(points.iter().any(|p| p.pos == placed), "{placed:?} in {:?}", points.iter().map(|p| p.pos).collect::<Vec<_>>());

    // Reloaded from a file whose samples are elsewhere, the cloud leaves the point.
    let ply = dir.join("scan.ply");
    std::fs::write(
        &ply,
        "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nend_header\n40 40 40\n41 40 40\n",
    )
    .unwrap();
    h.app.session.doc_mut().point_clouds[0].source = ply.to_string_lossy().into_owned();
    let r = h.app.run("pointcloud.reload", json!({"cloud": 1})).unwrap();
    assert_eq!(r["points"].as_u64(), Some(2), "{r}");
    assert_eq!(point_near(&h, PROJECTED), Some(placed), "reloading the cloud leaves the point");
    let _ = std::fs::remove_dir_all(&dir);

    h.app.run("pointcloud.edit", json!({"cloud": 1, "matrix": [[1, 0, 0, 50], [0, 1, 0, -20], [0, 0, 1, 3]]})).unwrap();
    assert_eq!(point_near(&h, PROJECTED), Some(placed), "moving the cloud leaves the point");
    h.app.run("pointcloud.delete", json!({"cloud": 1})).unwrap();
    assert_eq!(point_near(&h, PROJECTED), Some(placed), "deleting the cloud leaves the point");
}

/// A sample a cloud's filter hides can't take the snap (#14352).
#[test]
fn a_filtered_sample_takes_no_snap() {
    use solidcraft_engine::doc::point_cloud::{Column, Complex, Filter, Floats, Keep, On};
    let mut c = cloud(true);
    c.complex = Complex {
        columns: vec![Column { name: "intensity".into(), on: On::Point, integer: false, values: Floats(vec![0.2].into()) }],
        ..Default::default()
    };
    c.filters.push(Filter { property: "intensity".into(), keep: Keep::Range { range: [0.5, 1.0] } });
    let (h, proj, at) = fixture_with(true, c);
    let (p, _) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// A sample a section cuts away can't take the snap (#14352).
#[test]
fn a_sample_the_section_cuts_away_takes_no_snap() {
    let (mut h, proj, at) = fixture(true, true);
    // Keeps z <= 10: the sketch plane (z = 5) stays, the sample (z = 12) is cut away.
    h.app.run("inspect.section", json!({"plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}})).unwrap();
    let (p, _) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// A sample out of reach of the cursor on screen can't take the snap (#14352).
#[test]
fn a_sample_out_of_reach_on_screen_takes_no_snap() {
    let (h, proj, at) = fixture(true, true);
    let (p, _) = crate::viewport::sketch_point_at(&h.app, &proj, at + egui::vec2(40.0, 0.0)).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// Of two samples within reach of the cursor, the one nearer the cursor takes the snap, every
/// time, and the one its feedback shows is the one the point goes to (#14352).
#[test]
fn of_two_samples_at_the_cursor_the_nearer_takes_the_snap_and_shows() {
    // The cursor is over SAMPLE; the other sample is 0.3 mm along X, a few pixels off, and listed
    // first, so neither the order nor a tie picks the winner.
    let other = [SAMPLE[0] + 0.3, SAMPLE[1], SAMPLE[2]];
    let (h, proj, at) = fixture_with(true, cloud_of(&[other, SAMPLE], true));
    let sp = proj.to_screen(Vec3::new(f64::from(other[0]), f64::from(other[1]), f64::from(other[2]))).unwrap();
    assert!((1.0..7.0).contains(&sp.distance(at)), "the other sample must be within reach yet apart: {} px", sp.distance(at));
    for _ in 0..3 {
        let p = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap().0;
        assert!(near(p, PROJECTED), "the sample under the cursor wins: {p:?}");
        let shown = crate::sketch_tools::cloud_snap().expect("a sample took the snap");
        assert_eq!(shown.local, p, "the sample the feedback shows is the one used");
    }
}

/// After a sample took the snap, a query that ends on an existing sketch point (before the snap
/// is refined) leaves no sample behind for the feedback to show (#14352).
#[test]
fn a_query_that_ends_on_a_sketch_point_forgets_the_sample() {
    let (mut h, proj, at) = fixture(true, true);
    // A line whose first end is well away from the sample on screen.
    h.app.run("sketch.line", json!({"points": [[-20.0, -20.0], [-30.0, -20.0]]})).unwrap();
    assert!(crate::viewport::sketch_point_at(&h.app, &proj, at).is_some());
    assert!(crate::sketch_tools::cloud_snap().is_some(), "the sample took the snap");
    let end = proj.to_screen(Vec3::new(PLANE_ORIGIN[0] - 20.0, PLANE_ORIGIN[1] - 20.0, PLANE_ORIGIN[2])).unwrap();
    let (p, id) = crate::viewport::sketch_point_at(&h.app, &proj, end).unwrap();
    assert!(id.is_some() && p.dist(Vec2::new(-20.0, -20.0)) < 1e-9, "the sketch's own point: {p:?} {id:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None, "no stale sample");
}

/// The sketch's own line midpoint near the cursor wins over a sample there (#14352), so a traced
/// outline still closes on its own points.
#[test]
fn a_line_midpoint_wins_over_a_sample() {
    let (mut h, proj, at) = fixture(true, true);
    let (o, d) = proj.ray(at);
    let plane = cad_values::Plane { origin: Vec3::new(PLANE_ORIGIN[0], PLANE_ORIGIN[1], PLANE_ORIGIN[2]), x: Vec3::X, y: Vec3::Y };
    let under = plane.to_local(plane.intersect_ray(o, d).unwrap());
    // A 30 mm line whose midpoint is where the cursor's ray meets the plane; its ends are far off.
    h.app.run("sketch.line", json!({"points": [[under.x - 15.0, under.y + 0.01], [under.x + 15.0, under.y + 0.01]]})).unwrap();
    let (p, arg) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(arg.as_deref().is_some_and(|a| a.starts_with("mid:")), "the midpoint took the snap: {p:?} {arg:?}");
    assert!(p.dist(Vec2::new(under.x, under.y + 0.01)) < 1e-6, "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None, "the sample took no snap");
}

/// A line end on a sample goes to the sample's projection: the Line tool's axis snap doesn't move
/// it off the sample the view marks (#14352). The line runs just off horizontal, so the axis snap
/// would otherwise put the end level with its start.
#[test]
fn a_line_end_on_a_sample_is_not_moved_by_the_axis_snap() {
    let (h, proj, at) = fixture(true, true);
    let mut line = crate::tools::Tool::for_command("sketch.line").unwrap();
    line.pts = vec![(Vec2::new(PROJECTED[0] - 10.0, PROJECTED[1] + 0.2), None)];
    let hover = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(near(hover.0, PROJECTED), "{hover:?}");
    let placed = crate::sketch_dims::placed(&h.app, &line, &hover);
    assert!(near(placed.0, PROJECTED), "the end stays on the sample: {placed:?}");
    // Without the sample, the same point is pulled level with the start: the case is real.
    crate::sketch_tools::clear_cloud_snap();
    let level = crate::sketch_dims::placed(&h.app, &line, &hover);
    assert!((level.0.y - (PROJECTED[1] + 0.2)).abs() < 1e-9, "{level:?}");
}

/// Placing a dimension's text or pasted geometry takes no sample: the preference is for drawing
/// (#14352). The Dimension tool's hover takes none either.
#[test]
fn a_sample_takes_no_snap_outside_drawing() {
    let (mut h, proj, at) = fixture(true, true);
    let (p, _) = crate::sketch_tools::without_cloud_snap(|| crate::viewport::sketch_point_at(&h.app, &proj, at)).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
    // Drawing again afterwards still takes it.
    assert!(near(crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap().0, PROJECTED));
    h.app.tool = crate::tools::Tool::for_command("sketch.dimension");
    assert!(h.app.tool.is_some());
    let (p, _) = crate::viewport::sketch_point_at(&h.app, &proj, at).unwrap();
    assert!(!near(p, PROJECTED), "{p:?}");
    assert_eq!(crate::sketch_tools::cloud_snap(), None);
}

/// The snap is a drawing mode, so it is switched in the Sketch Palette under Snap while a sketch
/// is open, not on a Preferences page, and it is kept as a preference (#14352). A design with no
/// point cloud doesn't show the row.
#[test]
fn the_sketch_palette_switches_the_snap_under_snap() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    assert!(crate::scenario::rect_of("sketch_palette:toggle:snap").is_some());
    assert!(crate::scenario::rect_of("sketch_palette:toggle:snap_to_point_clouds").is_none(), "no cloud, no row");
    h.app.session.doc_mut().point_clouds.push(cloud(true));
    h.settle();
    assert!(!h.app.preferences.sketch_snap_to_point_clouds);
    let snap = crate::scenario::rect_of("sketch_palette:toggle:snap").expect("palette's Snap row");
    let row = crate::scenario::rect_of("sketch_palette:toggle:snap_to_point_clouds").expect("palette's Snap to point clouds row");
    assert!(row.top() >= snap.bottom(), "row {row:?} must come under Snap {snap:?}");
    for on in [true, false] {
        h.step(&json!({"click": {"handle": "sketch_palette:toggle:snap_to_point_clouds"}})).unwrap();
        h.settle();
        assert_eq!(h.app.preferences.sketch_snap_to_point_clouds, on);
    }
}

/// A plate with a step on it, a sketch on the plate's top face with none of its edges projected,
/// seen from above, and Snap to model edges as given (#25242).
fn stepped_plate(snap: bool) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.preferences.sketch_snap_to_model_edges = snap;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 10, "body_name": "Base"})).unwrap();
    h.app.run("solid.box", json!({"corner": [30, 0, 10], "length": 30, "width": 40, "height": 10, "operation": "new", "body_name": "Step"})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"face": [10, 20, 10]}, "project_edges": false})).unwrap();
    h.settle();
    h.app.cam = Camera {
        target: Vec3::new(30.0, 20.0, 10.0),
        yaw: 0.0,
        pitch: 1.5,
        roll: 0.0,
        distance: 110.0,
        fov: 0.0,
        up: Default::default(),
        frame: None,
    };
    h.settle();
    h
}

/// Clicks a line from the plate's bare part to `end`, a place in the design; the line's curves,
/// projections and point-on-curve constraints, and its two ends, in the design.
fn line_to(h: &mut Harness, end: [f64; 3]) -> (usize, usize, [Vec3; 2]) {
    for s in
        [json!({"start": "sketch.line"}), json!({"click": {"world": [13.0, 27.0, 10.0]}}), json!({"click": {"world": end}}), json!({"frames": 2})]
    {
        h.step(&s).unwrap();
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let ss = st.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let line = ss.sketch.curves.iter().find(|c| c.link.is_none()).expect("the line is drawn");
    let solidcraft_engine::sketch::CurveKind::Line { a, b, .. } = line.kind else { panic!("{line:?}") };
    let on = ss.sketch.constraints.iter().filter(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::PointOnCurve { .. })).count();
    (ss.sketch.links.len(), on, [a, b].map(|p| ss.plane.to_world(ss.sketch.points[p].pos)))
}

/// #25242: with the snap on, a line's end on an edge of another body lands on the edge, which is
/// projected into the sketch and holds it, in one undo step. Off, as it is by default, the end is
/// a free point and nothing is projected.
#[test]
fn a_line_end_on_a_model_edge_lands_on_it_and_projects_it() {
    // A little off the edge, and well off level with the line's start.
    let end = [30.3, 11.0, 20.0];
    assert!(!crate::prefs::Prefs::default().sketch_snap_to_model_edges);
    let (links, on, _) = line_to(&mut stepped_plate(false), end);
    assert_eq!((links, on), (0, 0), "off: nothing is projected");

    let mut h = stepped_plate(true);
    let (links, on, [_, at]) = line_to(&mut h, end);
    assert_eq!((links, on), (1, 1), "the edge is projected and holds the end");
    assert!((at.x - 30.0).abs() < 1e-9 && (at.y - 11.0).abs() < 0.5, "{at:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(sk.links.is_empty() && sk.curves.is_empty(), "one undo takes the line and the projection back");
}

/// A line drawn nearly level meets a straight model edge exactly level with its start (#25242).
#[test]
fn a_level_line_meets_a_model_edge_level() {
    let (links, on, [start, at]) = line_to(&mut stepped_plate(true), [30.2, 27.2, 20.0]);
    assert_eq!((links, on), (1, 1));
    assert!((at.x - 30.0).abs() < 1e-9 && (at.y - start.y).abs() < 1e-6, "{start:?} {at:?}");
}

/// Snap to model edges is switched in the Sketch Palette under Snap, and kept as a preference
/// (#25242).
#[test]
fn the_sketch_palette_switches_the_model_edge_snap() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    let snap = crate::scenario::rect_of("sketch_palette:toggle:snap").expect("palette's Snap row");
    let row = crate::scenario::rect_of("sketch_palette:toggle:snap_to_model_edges").expect("palette's Snap to model edges row");
    assert!(row.top() >= snap.bottom(), "row {row:?} must come under Snap {snap:?}");
    for on in [true, false] {
        h.step(&json!({"click": {"handle": "sketch_palette:toggle:snap_to_model_edges"}})).unwrap();
        h.settle();
        assert_eq!(h.app.preferences.sketch_snap_to_model_edges, on);
    }
}
