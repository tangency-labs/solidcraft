//! Sweep options through the commands: orientation, twist and end scale on solid.sweep and
//! surface.sweep, checked against analytic values; naming, saving and hostile values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A circle `C` (radius 10, curve `c`), a square `Q` (side 10, curves `a`…`d`) on XY, and a
/// path `P`: a line 40 up the Z axis (`up`).
fn setup() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [5, -5], [5, 5], [-5, 5]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    // The XZ sketch's y runs down world Z.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -40]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn measure(s: &Session, body: &str) -> solidcraft_kernel::BodyMeasure {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(body).unwrap().body).unwrap()
}

fn sweep(s: &mut Session, sketch: &str, body: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"sketch": sketch, "path_sketch": "P", "path": ["up"], "operation": "new", "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("solid.sweep", &p).map_err(|e| e.to_string())
}

fn face_names(s: &mut Session, body: &str) -> Vec<String> {
    let f = run(s, "model.faces", json!({ "body": body }));
    let mut n: Vec<String> = f["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["name"].as_str())
        // Without the feature's own prefix (`F7:`), to compare features.
        .map(|x| x.split_once(':').map_or(x, |(_, rest)| rest).to_string())
        .collect();
    n.sort();
    n
}

/// A circle swept up a line to end scale 0.5 is a cone frustum; the surface sweep of its curve
/// is the frustum's lateral face. Saved and reopened, the design gives the same solid.
#[test]
fn scaled_sweep_is_a_frustum() {
    let mut s = setup();
    let (big, small, h) = (10.0, 5.0, 40.0);
    let volume = PI * h * (big * big + big * small + small * small) / 3.0;
    let lateral = PI * (big + small) * (h * h + (big - small) * (big - small)).sqrt();
    sweep(&mut s, "C", "Frustum", json!({"scale": 0.5})).unwrap();
    let m = measure(&s, "Frustum");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    assert!((m.area - PI * (big * big + small * small) - lateral).abs() < 2e-3 * lateral, "area {}", m.area);
    run(&mut s, "surface.sweep", json!({"sketch": "C", "curves": ["c"], "path_sketch": "P", "path": ["up"], "scale": "1/2", "body_name": "Cone"}));
    let a = measure(&s, "Cone").area;
    assert!((a - lateral).abs() < 2e-3 * lateral, "sheet {a} vs {lateral}");
    // The options are saved with the feature and evaluate the same when reopened.
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened = crate::session_new(doc);
    let again = measure(&reopened, "Frustum");
    assert!((again.volume - m.volume).abs() < 1e-9 * volume);
}

/// A path across two sketches (#16168): the sweep's path continues from the XZ sketch's line
/// into a sketch on YZ, in the order picked (the entry naming the sketch first). Each entry is
/// saved with its sketch, and the solid is the same when reopened.
#[test]
fn sweep_path_across_sketches() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "S2"}));
    // The YZ sketch's y runs along world Z: the line joins `up`'s end at world Z 40 and runs on
    // to 60, so the volume needs both sketches' curves.
    run(&mut s, "sketch.line", json!({"points": [[0, 40], [0, 60]], "ids": ["seg2"]}));
    run(&mut s, "sketch.finish", json!({}));
    let volume = 60.0 * 100.0 * PI;
    sweep(&mut s, "C", "Across", json!({"path": [{"sketch": "S2", "curve": "seg2"}, "up"]})).unwrap();
    let m = measure(&s, "Across");
    assert!((m.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", m.volume);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened = crate::session_new(doc);
    let again = measure(&reopened, "Across");
    assert!((again.volume - volume).abs() < 2e-3 * volume, "volume {} vs {volume}", again.volume);
}

/// A twisted square keeps its faces' names (each wall after its profile curve), and the twist is
/// a parameter: editing it changes the solid, a plain sweep has the same names.
#[test]
fn twisted_sweep_faces_follow_the_profile_curves() {
    let mut s = setup();
    sweep(&mut s, "Q", "Plain", json!({})).unwrap();
    sweep(&mut s, "Q", "Twisted", json!({"twist": "90 deg", "name": "Twist"})).unwrap();
    let (plain, twisted) = (face_names(&mut s, "Plain"), face_names(&mut s, "Twisted"));
    assert_eq!(plain.len(), 6, "{plain:?}");
    assert_eq!(plain, twisted);
    for curve in ["a", "b", "c", "d"] {
        assert!(twisted.iter().any(|n| n.ends_with(&format!(":{curve}"))), "{curve} in {twisted:?}");
    }
    // The end cap turns with the twist: at 90 deg a square's corners are back where they were,
    // at 45 deg its top reaches out to the corner radius along the axes.
    let reach = |s: &Session| {
        let mesh = s.world_state().unwrap().body("Twisted").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        mesh.positions.iter().filter(|p| (p.z - 40.0).abs() < 1e-6).map(|p| p.x).fold(f64::MIN, f64::max)
    };
    assert!((reach(&s) - 5.0).abs() < 1e-3, "{}", reach(&s));
    run(&mut s, "timeline.edit", json!({"feature": "Twist", "set": {"twist": "45 deg"}}));
    assert!((reach(&s) - 50f64.sqrt()).abs() < 1e-2, "{}", reach(&s));
    let v = measure(&s, "Twisted").volume;
    assert!((v - 4000.0).abs() < 0.01 * 4000.0, "{v}");
}

/// Parallel along a straight path leaning out of the profile's plane gives a sheared prism (the
/// volume of the upright one); so does a direction, along a straight path.
#[test]
fn orientations() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Lean"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, -40]], "ids": ["lean"]}));
    run(&mut s, "sketch.finish", json!({}));
    let lean = |s: &mut Session, body: &str, o: Value| {
        s.execute(
            "solid.sweep",
            &json!({"sketch": "Q", "path_sketch": "Lean", "path": ["lean"], "operation": "new", "body_name": body, "orientation": o}),
        )
    };
    lean(&mut s, "Sheared", json!("parallel")).unwrap();
    let m = measure(&s, "Sheared");
    assert!((m.volume - 4000.0).abs() < 2e-3 * 4000.0, "{}", m.volume);
    // Its ends stay level: flat at z = 0 and z = 40.
    assert!(m.bbox.min.z.abs() < 1e-6 && (m.bbox.max.z - 40.0).abs() < 1e-6, "{:?}", m.bbox);
    // Along a straight path every frame is the first: a direction changes nothing, the profile
    // keeps its relation to the path as in a plain sweep.
    lean(&mut s, "Directed", json!([0, 1, 0])).unwrap();
    let d = measure(&s, "Directed");
    assert!((d.volume - 4000.0).abs() < 2e-3 * 4000.0, "{}", d.volume);
    assert!(d.bbox.max.y <= 5.0 + 1e-6 && d.bbox.min.y >= -5.0 - 1e-6);
}

/// Hostile options are refused with an error and leave the design as it was.
#[test]
fn hostile_sweep_options_are_refused() {
    let mut s = setup();
    let before = s.doc.features.len();
    for bad in [
        json!({"twist": "NaN"}),
        json!({"twist": 1e300}),
        json!({"twist": "1e9 deg"}),
        json!({"twist": "1441 deg"}),
        json!({"twist": "nope"}),
        json!({"twist": [1, 2]}),
        json!({"scale": 0}),
        json!({"scale": -1}),
        json!({"scale": "0"}),
        json!({"scale": "1e9"}),
        json!({"scale": "1/0"}),
        json!({"orientation": "sideways"}),
        json!({"orientation": [0, 0, 0]}),
        json!({"orientation": [1e308, 0, 0]}),
        json!({"orientation": {}}),
        json!({"orientation": 7}),
        // Along the path itself: no turn about the path is defined.
        json!({"orientation": [0, 0, 1]}),
    ] {
        assert!(sweep(&mut s, "Q", "Bad", bad.clone()).is_err(), "{bad}");
        let mut p = json!({"sketch": "Q", "curves": ["a", "b"], "path_sketch": "P", "path": ["up"]});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("surface.sweep", &p).is_err(), "surface {bad}");
        assert_eq!(s.doc.features.len(), before, "{bad}");
    }
}

/// #14456: a sweep's profile can be a planar face of a body, as in Extrude and Revolve. The
/// face's edges are projected into a sketch on it, and the sweep runs from that face along the
/// path: a 10 mm square face swept up a 40 mm line is a 10 x 10 x 40 column standing on it.
#[test]
fn a_sweep_from_a_body_face_sweeps_the_face() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    // The XZ sketch's y runs down world Z: the line starts at the top face's centre.
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, -50]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"face": [0, 0, 10], "face_body": "Block", "path_sketch": "P", "path": ["up"], "operation": "new", "body_name": "Column"}),
    );
    let m = measure(&s, "Column");
    assert!((m.volume - 4000.0).abs() < 2e-3 * 4000.0, "volume {}", m.volume);
    // The column stands on the face it was swept from and ends at the path's end.
    assert!((m.bbox.min.z - 10.0).abs() < 1e-6, "{:?}", m.bbox);
    assert!((m.bbox.max.z - 50.0).abs() < 1e-6, "{:?}", m.bbox);
    assert!((m.bbox.min.x + 5.0).abs() < 1e-6 && (m.bbox.max.x - 5.0).abs() < 1e-6, "{:?}", m.bbox);
    // The face's sketch is in the timeline, and the sweep names it as its profile.
    let kind = s.doc.features.last().unwrap().kind.clone();
    let solidcraft_doc::FeatureKind::Sweep { sketch, .. } = kind else { panic!("the last feature is not a sweep") };
    assert!(
        s.doc.feature(sketch.0).is_some_and(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })),
        "the face's sketch is in the timeline"
    );
}

/// A face that is not a body's, a curved one, or a face given with a sketch is refused, and the
/// design is left as it was.
#[test]
fn a_sweep_refuses_a_face_it_cannot_sweep() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, -50]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.features.len();
    let sweep_with = |s: &mut Session, extra: Value| {
        let mut p = json!({"path_sketch": "P", "path": ["up"], "operation": "new"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s.execute("solid.sweep", &p).map_err(|e| e.to_string())
    };
    // No body face at the point.
    assert!(sweep_with(&mut s, json!({"face": [0, 0, 50]})).is_err());
    // A face that is not a point.
    assert!(sweep_with(&mut s, json!({"face": [0, 0]})).is_err());
    // A face of another body than the one named.
    assert!(sweep_with(&mut s, json!({"face": [0, 0, 10], "face_body": "Other"})).is_err());
    // A face and a sketch profile at once.
    assert!(sweep_with(&mut s, json!({"face": [0, 0, 10], "face_body": "Block", "sketch": "P"})).is_err());
    assert_eq!(s.doc.features.len(), before);
}

/// The face's boundary is the profile: it stays profile geometry even when the design
/// projects references as construction, or the sketch would have no profile to sweep.
#[test]
fn a_sweep_from_a_body_face_works_with_construction_projections() {
    let mut s = crate::session();
    s.project_construction = true;
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -10], [0, -50]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"face": [0, 0, 10], "face_body": "Block", "path_sketch": "P", "path": ["up"], "operation": "new", "body_name": "Column"}),
    );
    let m = measure(&s, "Column");
    assert!((m.volume - 4000.0).abs() < 2e-3 * 4000.0, "volume {}", m.volume);
}

/// #3345: a 4 x 3 profile drawn at the middle of the bottom line of a closed rounded rectangle
/// (60 x 40, corners r8), swept round all of it, path picked from that line's start. The path is
/// followed from the profile: the tube stays on the path (Pappus: A L), within 2 mm of it
/// sideways, instead of standing off it by the half line the path's start lies away.
#[test]
fn a_sweep_round_a_closed_path_starts_where_the_profile_is() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[-22, -20], [22, -20]], "infer": false, "ids": ["l1"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [22, -12], "start": [22, -20], "end": [30, -12], "id": "a1"}));
    run(&mut s, "sketch.line", json!({"points": [[30, -12], [30, 12]], "infer": false, "ids": ["l2"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [22, 12], "start": [30, 12], "end": [22, 20], "id": "a2"}));
    run(&mut s, "sketch.line", json!({"points": [[22, 20], [-22, 20]], "infer": false, "ids": ["l3"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-22, 12], "start": [-22, 20], "end": [-30, 12], "id": "a3"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 12], [-30, -12]], "infer": false, "ids": ["l4"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-22, -12], "start": [-30, -12], "end": [-22, -20], "id": "a4"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -20, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [2, 1.5]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!(["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"]);
    run(&mut s, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "Path", "path": path, "operation": "new", "body_name": "Tube"}));
    let m = measure(&s, "Tube");
    let want = 12.0 * (2.0 * 44.0 + 2.0 * 24.0 + 4.0 * (PI / 2.0) * 8.0);
    assert!((m.volume - want).abs() < want * 1e-3, "{} vs {want}", m.volume);
    // Within the rig's 1e-3 of the box diagonal (the box is measured on a mesh).
    for (got, want) in [(m.bbox.min.x, -32.0), (m.bbox.min.y, -22.0), (m.bbox.max.x, 32.0), (m.bbox.max.y, 22.0)] {
        assert!((got - want).abs() < 0.08, "{:?}", m.bbox);
    }
}

/// #2216: a sweep whose path is a closed loop of a body's edges is followed from the profile,
/// like a closed sketch path: the tube stays on the loop, within the profile's half width of
/// it, instead of standing off it by the distance between the profile and the vertex the
/// first picked edge happened to be on. A body's top face is a closed loop of eight edges; a
/// 4 x 3 profile at the middle of one of them, square to it, swept round the whole loop.
#[test]
fn a_sweep_round_a_closed_body_edge_path_starts_where_the_profile_is() {
    let mut s = crate::session();
    // A rounded rectangle 60 x 40, corners r8, extruded 10: its top face is a closed loop of
    // eight edges, smooth all round.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Loop"}));
    run(&mut s, "sketch.line", json!({"points": [[-22, -20], [22, -20]], "infer": false, "ids": ["l1"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [22, -12], "start": [22, -20], "end": [30, -12], "id": "a1"}));
    run(&mut s, "sketch.line", json!({"points": [[30, -12], [30, 12]], "infer": false, "ids": ["l2"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [22, 12], "start": [30, 12], "end": [22, 20], "id": "a2"}));
    run(&mut s, "sketch.line", json!({"points": [[22, 20], [-22, 20]], "infer": false, "ids": ["l3"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-22, 12], "start": [-22, 20], "end": [-30, 12], "id": "a3"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 12], [-30, -12]], "infer": false, "ids": ["l4"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-22, -12], "start": [-30, -12], "end": [-22, -20], "id": "a4"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Loop", "distance": 10, "operation": "new", "body_name": "Slab"}));
    // A 4 x 3 profile at the middle of the loop's bottom edge, square to it.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -20, 10], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [2, 1.5]}));
    run(&mut s, "sketch.finish", json!({}));
    // The path: the loop's eight edges, one point on each, in order round it.
    let c = 8.0 * FRAC_1_SQRT_2;
    run(
        &mut s,
        "solid.sweep",
        json!({
            "sketch": "Prof",
            "path_body": "Slab",
            "path_edges": [
                [-11.0, -20.0, 10.0],
                [22.0 + c, -12.0 - c, 10.0],
                [30.0, 0.0, 10.0],
                [22.0 + c, 12.0 + c, 10.0],
                [-11.0, 20.0, 10.0],
                [-22.0 - c, 12.0 + c, 10.0],
                [-30.0, 0.0, 10.0],
                [-22.0 - c, -12.0 - c, 10.0]
            ],
            "operation": "new",
            "body_name": "Tube"
        }),
    );
    let m = measure(&s, "Tube");
    // Pappus: the profile's area (4 x 3) times the loop's length.
    let want = 12.0 * (2.0 * 44.0 + 2.0 * 24.0 + 4.0 * (PI / 2.0) * 8.0);
    assert!((m.volume - want).abs() < want * 1e-3, "{} vs {want}", m.volume);
    // The tube stays on the loop: within the profile's half width (2) of it, the loop's own
    // bounds (-30..30 by -20..20) grown by it.
    for (got, want) in
        [(m.bbox.min.x, -32.0), (m.bbox.max.x, 32.0), (m.bbox.min.y, -22.0), (m.bbox.max.y, 22.0), (m.bbox.min.z, 8.5), (m.bbox.max.z, 11.5)]
    {
        assert!((got - want).abs() < 0.08, "{:?}", m.bbox);
    }
}

#[cfg(feature = "solidcore")]
/// tangency-labs/solidcore#3450: a closed edge path begun at a profile that stands where two of
/// the edge's exact pieces meet is begun at that joint, not a hair beside it. An extruded circle's
/// rim (r60 at z30) is four quarter turns from (60, 0); a 12 x 24 rectangle on its rim at 90°,
/// 180° and 270°, square to it, swept round once; then the same model ten times larger, where the
/// crossing's error (about 2e-6 mm) is past the 1e-6 mm the edge's ends were tested at. Before,
/// the split left a piece of 2e-7 mm at the joint and SMLib's check refused the ring (9 failed
/// tests). Pappus: the rectangle's area 288 s² times the path of its centre, r 54 s,
/// V = 2π·54·288·s³, integrated on the exact faces to `solidcraft_smlib::MEASURE_ACCURACY` (1e-8);
/// the ring is two cylinders and two flat rings. Its corners are where the profile stands (the
/// path begun there, not at the rim's own start at 0°), within the joint test's distance.
#[test]
fn a_sweep_round_a_circle_edge_begun_at_a_joint_of_its_pieces_builds() {
    for scale in [1.0f64, 10.0] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 60.0 * scale}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Disc", "distance": 30.0 * scale, "operation": "new", "body_name": "Can"}));
        let want = 2.0 * PI * 54.0 * 288.0 * scale.det_powi(3);
        let near = 2.0 * PI * 60.0 * scale * 1e-6;
        // The issue's profile on YZ (at 90°, its side as the issue draws it), then the same
        // rectangle at 180° and 270°: the plane's direction from the axis, and whether its side
        // is checked.
        let cases = [
            (json!("YZ"), [0.0, 1.0], false),
            (json!({"origin": [0, 0, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}), [-1.0, 0.0], true),
            (json!({"origin": [0, 0, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}), [0.0, -1.0], true),
        ];
        for (i, (plane, [dx, dy], sided)) in cases.into_iter().enumerate() {
            let (sketch, ring) = (format!("Prof{i}"), format!("Ring{i}"));
            let (p0, p1) = if i == 0 {
                ([-60.0 * scale, 30.0 * scale], [-48.0 * scale, 54.0 * scale])
            } else {
                ([48.0 * scale, 30.0 * scale], [60.0 * scale, 54.0 * scale])
            };
            let mut params = json!({"plane": plane, "name": sketch});
            if i == 0 {
                params["flip"] = json!("y");
            }
            run(&mut s, "sketch.create", params);
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "solid.sweep",
                json!({"sketch": sketch, "path_body": "Can", "path_edges": [[-60.0 * scale, 0, 30.0 * scale]], "operation": "new", "body_name": ring}),
            );
            let what = format!("x{scale} {ring}");
            let m = measure(&s, &ring);
            assert!((m.volume - want).abs() <= want * 1e-8, "{what}: {} vs {want}", m.volume);
            assert_eq!((m.faces, m.edges, m.vertices, m.shells), (4, 8, 4, 1), "{what}");
            let state = s.world_state().unwrap();
            let body = &state.body(&ring).unwrap().body;
            let corner = body.record().vertices.iter().any(|v| {
                let [x, y, z] = v.point;
                let on_plane = (x * dy - y * dx).abs() <= near;
                let on_side = !sided || x * dx + y * dy > 0.0;
                on_plane && on_side && ((x * x + y * y).sqrt() - 60.0 * scale).abs() <= near && (z - 30.0 * scale).abs() <= near
            });
            assert!(corner, "{what}: no corner where the profile stands");
        }
    }
}

/// #3604: a path whose first curve is a spline of several exact pieces, the next curve meeting
/// it at its start, follows the spline back from its end: a curve is turned round whole, not
/// piece by piece. A 2 x 2 profile at the spline's end (20, 0), swept along the spline through
/// (20, 0), (10, 0), (0, 0) and on along the line to (-15, 0): a 35 long bar.
#[test]
fn a_path_turns_a_spline_of_several_pieces_round_whole() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 0], [20, 0]], "ids": ["s1"]}));
    run(&mut s, "sketch.line", json!({"points": [[-15, 0], [0, 0]], "infer": false, "ids": ["l1"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "Path", "path": ["s1", "l1"], "operation": "new", "body_name": "Bar"}));
    let m = measure(&s, "Bar");
    assert!((m.volume - 140.0).abs() < 140.0 * 1e-6, "{}", m.volume);
    for (got, want) in [(m.bbox.min.x, -15.0), (m.bbox.max.x, 20.0), (m.bbox.min.y, -1.0), (m.bbox.max.y, 1.0)] {
        assert!((got - want).abs() < 0.04, "{:?}", m.bbox);
    }
}

/// #17386: renaming the body a sweep's path runs along renames it in the sweep too, so the
/// sweep and what follows it keep working.
#[test]
fn renaming_the_path_body_keeps_a_sweep_along_its_edges() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Base", "distance": 10, "operation": "new", "body_name": "Slab"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-30, -20, 10], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [2, 1.5]}));
    run(&mut s, "sketch.finish", json!({}));
    let swept = run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "Prof", "path_body": "Slab", "path_edges": [[0, -20, 10]], "operation": "new", "body_name": "Rib"}),
    );
    let id = swept["feature"].as_u64().unwrap();
    let before = measure(&s, "Rib").volume;
    run(&mut s, "body.rename", json!({"body": "Slab", "name": "Plate"}));
    let feature = run(&mut s, "timeline.inspect", json!({"feature": id}));
    assert_eq!(feature["definition"]["path_body"], "Plate");
    assert!(feature["error"].is_null(), "{}", feature["error"]);
    assert!((measure(&s, "Rib").volume - before).abs() < 1e-6 * before);
}

/// Whether body `name` is a surface body, and whether it is a closed solid.
fn kind(s: &Session, name: &str) -> (bool, bool) {
    let st = s.world_state().unwrap();
    let b = st.body(name).unwrap();
    (b.is_surface(), b.is_closed())
}

/// #36288: a 2 mm square ring swept along a cylinder's top edge (radius 10) closes, and stays a
/// surface body as it does along a sketch's circle: its walls are the cylinders of radius 11 and
/// 9, 2 high, and two annuli between them, 2π·(11 + 9)·2 + 2·π(11² − 9²) = 160π mm². A cut with
/// it asks for Stitch, which makes the solid, π(11² − 9²)·2 = 80π mm³. `stays_surface: false`
/// makes that solid at once.
#[test]
fn a_closed_surface_sweep_along_an_edge_stays_a_surface() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "body_name": "Cyl"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Prof"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [9, -21], "p1": [11, -19]}));
    run(&mut s, "sketch.finish", json!({}));
    let ring = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]]});
    for (name, stays) in [("Default", None), ("Asked", Some(true)), ("Solid", Some(false))] {
        let mut p = ring.clone();
        p["body_name"] = json!(name);
        if let Some(stays) = stays {
            p["stays_surface"] = json!(stays);
        }
        run(&mut s, "surface.sweep", p);
        let solid = stays == Some(false);
        assert_eq!(kind(&s, name), (!solid, solid), "{name}");
        let area = measure(&s, name).area;
        assert!((area - 160.0 * PI).abs() < 160.0 * PI * 1e-6, "{name}: {area}");
    }
    // A design this build saves keeps what each sweep was asked for when it opens again. A sweep
    // 0.69.0 adds to that design says `stays_surface` without `edge_path_stays` (the file keeps
    // its newer format number), and is the solid 0.69.0 showed.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for (asked_as_0_69_0, asked) in [(false, (true, false)), (true, (false, true))] {
        if asked_as_0_69_0 {
            let of_asked = |f: &&mut Value| f["body_names"].as_array().is_some_and(|n| n.contains(&json!("Asked")));
            let f = saved["features"].as_array_mut().unwrap().iter_mut().find(of_asked).unwrap();
            assert_eq!(f.as_object_mut().unwrap().remove("edge_path_stays"), Some(json!(true)));
            assert_eq!(f["stays_surface"], true);
        }
        let again = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        for (name, want) in [("Default", (true, false)), ("Asked", asked), ("Solid", (false, true))] {
            assert_eq!(kind(&again, name), want, "{name} reopened, as 0.69.0 adds it: {asked_as_0_69_0}");
        }
    }
    let volume = measure(&s, "Solid").volume;
    assert!((volume - 80.0 * PI).abs() < 80.0 * PI * 1e-6, "{volume}");
    let err = s.execute("solid.combine", &json!({"target": "Cyl", "tools": ["Default"], "operation": "cut"})).unwrap_err().to_string();
    assert!(err.contains("Default is a surface body: Stitch it into a solid first."), "{err}");
    run(&mut s, "surface.stitch", json!({"bodies": ["Default"]}));
    assert_eq!(kind(&s, "Default"), (false, true));
    let volume = measure(&s, "Default").volume;
    assert!((volume - 80.0 * PI).abs() < 80.0 * PI * 1e-6, "{volume}");
}

/// `edge-path-closed-sweep-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the ring
/// above, saved with `stays_surface: true` but built as a solid (#36288), then cut from the
/// cylinder with the ring kept. It keeps that solid, 80π mm³, and the cut after it: the groove
/// takes the part of the ring inside the cylinder (radius 9 to 10, 1 high), leaving
/// π·10²·20 − π(10² − 9²)·1 = 1981π mm³. Nothing is said to have come out differently, a rebuild
/// from the timeline alone gives the same, and a redefine keeps the solid. Asked to stay a
/// surface, the sweep does, and the cut says what to do.
#[test]
fn a_closed_sweep_along_an_edge_saved_by_0_69_0_keeps_its_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edge-path-closed-sweep-0.69.0.sc");
    let check = |s: &Session, when: &str| {
        assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_none_or(|r| r.error.is_none())), "{when}: a feature fails");
        assert_eq!(kind(s, "Ring"), (false, true), "{when}");
        for (name, want) in [("Ring", 80.0 * PI), ("Cyl", 1981.0 * PI)] {
            let got = measure(s, name).volume;
            assert!((got - want).abs() < want * 1e-6, "{when}: {name} {got} vs {want}");
        }
    };
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    check(&s, "opened");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    check(&s, "rechecked");
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()), "rebuilt from the timeline");
    let ring = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]]});
    run(&mut s, "timeline.redefine", json!({"feature": "RingSweep", "command": "surface.sweep", "params": ring}));
    check(&s, "redefined");
    let mut asked = ring;
    asked["stays_surface"] = json!(true);
    let answer = s.execute("timeline.redefine", &json!({"feature": "RingSweep", "command": "surface.sweep", "params": asked}));
    let cut = s.doc.features.iter().find(|f| f.name == "Groove").unwrap().id;
    let error = match answer {
        Ok(_) => {
            assert_eq!(kind(&s, "Ring"), (true, false), "asked to stay a surface");
            s.model.result(cut).unwrap().error.clone().unwrap_or_default()
        }
        Err(e) => e.to_string(),
    };
    assert!(error.contains("Ring is a surface body: Stitch it into a solid first."), "{error}");
}

/// The same 0.69.0 design, its sweep moved onto a sketch's circle of radius 10 at the same
/// height: along a sketch's curves the saved `stays_surface: true` was always followed, so the
/// ring is a surface body, as 0.69.0 makes it, of the same 160π mm². Redefined along the edge
/// first, with no setting or a null one, it keeps its solid and the setting it follows later.
#[test]
fn a_sweep_along_an_edge_saved_by_0_69_0_moved_onto_a_sketch_follows_its_setting() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/edge-path-closed-sweep-0.69.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.delete", json!({"feature": "Groove"}));
    run(&mut s, "timeline.delete", json!({"feature": "RingSweep"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    // The sweep again as 0.69.0 saved it, now after the sketch it moves onto.
    let ring = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]], "name": "RingSweep", "body_name": "Ring"});
    run(&mut s, "surface.sweep", ring);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let f = saved["features"].as_array_mut().unwrap().last_mut().unwrap();
    assert_eq!(f.as_object_mut().unwrap().remove("edge_path_stays"), Some(json!(true)));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(kind(&s, "Ring"), (false, true));
    let along = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]]});
    let mut null = along.clone();
    null["stays_surface"] = Value::Null;
    for params in [along, null] {
        run(&mut s, "timeline.redefine", json!({"feature": "RingSweep", "command": "surface.sweep", "params": params.clone()}));
        assert_eq!(kind(&s, "Ring"), (false, true), "{params}");
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let sweep = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "RingSweep").unwrap();
        assert_eq!((&sweep["stays_surface"], sweep.get("edge_path_stays")), (&json!(true), None), "{params}");
    }
    let onto = json!({"sketch": "Prof", "path_sketch": "Path", "path": ["c"]});
    run(&mut s, "timeline.redefine", json!({"feature": "RingSweep", "command": "surface.sweep", "params": onto}));
    assert_eq!(kind(&s, "Ring"), (true, false));
    let area = measure(&s, "Ring").area;
    assert!((area - 160.0 * PI).abs() < 160.0 * PI * 1e-6, "{area}");
    // A redefine keeps what the feature is now: moved back onto the edge, a surface body.
    let back = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]]});
    run(&mut s, "timeline.redefine", json!({"feature": "RingSweep", "command": "surface.sweep", "params": back}));
    assert_eq!(kind(&s, "Ring"), (true, false));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let sweep = saved["features"].as_array().unwrap().iter().find(|f| f["name"] == "RingSweep").unwrap();
    assert_eq!((&sweep["path_body"], sweep.get("edge_path_stays")), (&json!("Cyl"), Some(&json!(true))), "{sweep}");
}

/// A 40 x 30 x 10 block with an elliptical hole through it (half-axes 12 along X and 5 along Y,
/// so the hole's rim bends with radius 5² / 12 ≈ 2.08 at the ends of its long axis) and a circle
/// of `radius` square to the hole's top rim where it crosses the YZ plane, at (0, 5, 10).
fn holed_block(radius: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -15, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [12, 0], "minor_radius": 5, "axes": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 5, 10], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The circle of [`holed_block`] swept round the hole's top rim by `operation`.
fn rim_sweep(s: &mut Session, operation: &str) -> Result<Value, String> {
    s.execute("solid.sweep", &json!({"sketch": "Ring", "path_body": "Block", "path_edges": [[0, 5, 10]], "operation": operation}))
        .map_err(|e| e.to_string())
}

/// A circle wider than the tightest bend of the rim it is swept round folds through itself
/// towards the bend, inside the hole. As a cut it now cuts: the cut keeps only the side of the
/// swept wall away from the hole, which does not fold (it was refused, "Control Net doubles back
/// on itself"), and the block passes the kernel's check. It removes more than the circle of
/// radius 2 inside the bend does (each section of that circle lies in the wider one's), and no
/// more than the material within 2.5 of the rim: the band of the top face within 2.5 outside the
/// ellipse, 2.5 deep. By Steiner's formula the band's area is P · 2.5 + π · 2.5², with the
/// ellipse's perimeter P at most π √(2 (a² + b²)).
#[test]
fn a_circle_wider_than_a_rims_tightest_bend_cuts_round_it() {
    let whole = 12000.0 - 600.0 * PI;
    let removed = |radius: f64| {
        let mut s = holed_block(radius);
        assert!((measure(&s, "Block").volume - whole).abs() < 1e-6 * whole);
        rim_sweep(&mut s, "cut").unwrap_or_else(|e| panic!("radius {radius}: {e}"));
        assert_eq!(
            solidcraft_kernel::failing_check(&s.world_state().unwrap().body("Block").unwrap().body).unwrap(),
            solidcraft_kernel::Checked::Passed,
            "radius {radius}"
        );
        whole - measure(&s, "Block").volume
    };
    let inside = removed(2.0);
    let wider = removed(2.5);
    let perimeter = PI * (2.0 * (12.0f64 * 12.0 + 5.0 * 5.0)).sqrt();
    let reach = 2.5 * (perimeter * 2.5 + PI * 2.5 * 2.5);
    assert!(inside > 0.0 && wider > inside && wider <= reach, "radius 2 removes {inside}, radius 2.5 removes {wider}, at most {reach}");
}

/// The same circle swept round the rim as a join keeps the fold, which lies in the hole outside
/// the block. It is refused, saying where the rim bends too tightly: its
/// radius there is 5² / 12, and the circle reaches 2.5.
#[test]
fn a_join_that_keeps_a_swept_fold_is_refused_naming_the_fold() {
    let mut s = holed_block(2.5);
    let e = rim_sweep(&mut s, "join").unwrap_err();
    assert!(e.contains("the path's radius is 2.083333 mm and the profile reaches 2.5 mm towards the inside of the bend"), "{e}");
}

/// A block below the plane z = 0, and the sketches of a sweep in that plane: a closed profile `P`
/// on the plane through the origin along `x_dir` and z, drawn by `profile`, and the path `W`, a
/// spline through the control points `path`.
fn block_and_sketches(x_dir: [f64; 2], profile: (&str, Value), path: Value) -> Session {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-200, -200, -300], "length": 400, "width": 400, "height": 300, "operation": "new", "body_name": "Base"}),
    );
    let plane = json!({"origin": [0, 0, 0], "x_dir": [x_dir[0], x_dir[1], 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "P"}));
    run(&mut s, profile.0, profile.1);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": path}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// Sweeps `P` along `W` as `operation`.
fn sweep_as(s: &mut Session, operation: &str) -> Result<Value, String> {
    s.execute("solid.sweep", &json!({"sketch": "P", "path_sketch": "W", "path": ["s1"], "operation": operation})).map_err(|e| e.to_string())
}

/// The reason in the refusal `e` of a sweep too wide for its path: the place, the radius there,
/// how far the profile reaches, and what the sweep's own check says.
fn reason(e: &str) -> &str {
    let at = e.find("the profile reaches too far into a bend in the path").unwrap_or_else(|| panic!("no reason: {e}"));
    &e[at..]
}

/// #38767. The quadratic with control points (0, 0), (10, -20), (20, 0) is the parabola
/// y = (x - 10)² / 10 - 10: its tightest bend is at (10, -10), radius 1 / y'' = 5. A disc of
/// radius 6 square to its start reaches 6 towards the inside: refused in the same words whether
/// it makes a body of its own or works on the block.
#[test]
fn a_sweep_too_wide_for_its_path_says_so_whatever_its_operation() {
    let across = [2.0 / 5f64.sqrt(), 1.0 / 5f64.sqrt()];
    let disc = |r: f64| ("sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    let path = json!([[0, 0], [10, -20], [20, 0]]);
    let of = |operation: &str| sweep_as(&mut block_and_sketches(across, disc(6.0), path.clone()), operation).unwrap_err();
    let new = of("new");
    assert!(new.contains("at (10, -10, 0) the path's radius is 5 mm and the profile reaches 6 mm towards the inside"), "{new}");
    for operation in ["join", "cut", "intersect"] {
        let e = of(operation);
        assert_eq!(reason(&e), reason(&new), "{operation}: {e}");
    }
    // A disc just inside the bend's radius is joined and cut as before. Its path lies in the
    // block's top face, so half of the tube, pi r² L / 2 by symmetry, is outside the block and
    // half inside; the path's length is 10 (sqrt 5 + asinh(2) / 2).
    let half = PI * 4.99 * 4.99 * 29.578_857_151 / 2.0;
    let block = 400.0 * 400.0 * 300.0;
    for (operation, want) in [("join", half), ("cut", -half)] {
        let mut s = block_and_sketches(across, disc(4.99), path.clone());
        sweep_as(&mut s, operation).unwrap();
        let got = measure(&s, "Base").volume - block;
        assert!((got - want).abs() < 1e-3 * half, "{operation}: {got} for {want}");
    }
}

/// #38767. Sweeps too wide for their path that the boolean takes, or that fail it, or whose result
/// is refused by the check at the end of the feature: each gives the reason a new body gives. The
/// first is the issue's disc.
#[test]
fn a_sweep_too_wide_gives_its_reason_wherever_the_operation_stops() {
    let disc = |r: f64| ("sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    let strip = json!({"points": [[-4.960_221, -2], [4.305_341, -2], [4.305_341, 2], [-4.960_221, 2]], "closed": true});
    let cases = [
        (
            [-0.352_769_836_667_152_5, 0.935_710_127_303_231_9],
            disc(18.142_392_421_852_07),
            json!([[0, 0], [23.66, 8.92], [10.02, -8.11], [34.03, -11.42]]),
        ),
        (
            [0.165_074_931_220_060_12, -0.986_281_028_451_167_4],
            disc(1.491_925_085_482_176_4),
            json!([[0, 0], [-11.83, -1.98], [30.64, -10.68], [2.67, -27.4]]),
        ),
        ([0.507_197_616_901_908, 0.861_829_784_475_464_3], ("sketch.line", strip), json!([[0, 0], [33.95, -19.98], [20.65, -0.92], [28.71, 17.14]])),
    ];
    for (i, (x_dir, profile, path)) in cases.into_iter().enumerate() {
        let of = |operation: &str| sweep_as(&mut block_and_sketches(x_dir, profile.clone(), path.clone()), operation).unwrap_err();
        let new = of("new");
        for operation in ["join", "cut"] {
            let e = of(operation);
            assert_eq!(reason(&e), reason(&new), "case {i}, {operation}: {e}");
        }
    }
}

/// #17828: a design saved by 0.43.0, a line swept along a closed 3D spline (eight fit points round
/// a circle of radius 25, up and down by 4 in turn) and a surface offset of one face of it. 0.43.0
/// swept the line along the spline's 192 sample lines, a face along each, and saved the offset's
/// pick on the 38th of them. Opened now, the saved sweep keeps those faces (the format step marks
/// it), so the offset still finds its face and builds the same strip; saved and reopened, it
/// stays so. A new sweep along the same spline is one face along the spline itself.
#[test]
fn an_older_sweep_along_a_3d_spline_keeps_its_faces_for_what_refers_to_them() {
    let fit: Vec<[f64; 3]> = (0..=8)
        .map(|i| {
            let t = PI + std::f64::consts::TAU * f64::from(i % 8) / 8.0;
            [25.0 * t.det_cos(), 25.0 * t.det_sin(), if i % 2 == 0 { 10.0 } else { 6.0 }]
        })
        .collect();
    let on_plane = json!({"feature": 1, "type": "construction"});
    let saved = json!({
        "format": "solidcraft/57",
        "name": "Old",
        "units": "mm",
        "params": [],
        "next_id": 6,
        "features": [
            {"id": 1, "name": "Plane1", "plane": {"base": {"name": "XY", "type": "origin"}, "distance": "10.00 mm", "type": "offset"}, "type": "construction_plane"},
            {"id": 2, "name": "Sketch1", "plane": on_plane, "type": "sketch", "sketch": {
                "constraints": [], "counters": {"w": 1}, "curves": [], "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}], "view": {"three_d": true},
                "wires": [{"fit": fit, "id": "w1", "pts": fit, "space": "component"}]}},
            {"id": 3, "name": "Sketch2", "plane": on_plane, "type": "sketch", "sketch": {
                "constraints": [], "counters": {"l": 1, "p": 2}, "curves": [{"a": 1, "b": 2, "id": "l1", "type": "line"}],
                "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": true, "id": "p1", "pos": [-25.0, 0.0]}, {"fixed": true, "id": "p2", "pos": [-31.0, 0.0]}]}},
            {"id": 4, "name": "SurfaceSweep1", "type": "surface_sweep", "body_names": ["Body1"], "curves": ["l1"], "path": ["w1"], "path_sketch": 2, "sketch": 3},
            {"id": 5, "name": "OffsetSurface1", "type": "surface_offset", "body": "Body1", "body_names": ["Skin"], "distance": "1 mm", "face_names": [""],
                "faces": [[-9.29397203630335, -26.191947234484033, 8.372395833333334]], "param_names": ["d2"]}
        ]
    });
    let mut s = crate::session_new(solidcraft_doc::format::read(&saved.to_string()).unwrap());
    let check = |s: &Session| {
        let errors: Vec<(&str, &str)> = s.model.results.iter().filter_map(|r| Some((r.name.as_str(), r.error.as_deref()?))).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = s.model.state();
        assert_eq!((state.body("Body1").unwrap().body.face_count(), state.body("Skin").unwrap().body.face_count()), (192, 1));
        // The offset is of the one strip the pick lies on, as 0.43.0 built it.
        let strip = measure(s, "Skin").area;
        assert!(strip < measure(s, "Body1").area / 100.0, "offset {strip}");
    };
    check(&s);
    check(&crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap()));
    // A new sweep along the spline follows it: one face.
    run(&mut s, "surface.sweep", json!({"sketch": "Sketch2", "curves": ["l1"], "path_sketch": "Sketch1", "path": ["w1"], "body_name": "New"}));
    assert_eq!(s.model.state().body("New").unwrap().body.face_count(), 1);
}

/// A sweep along each edge of a coil (centre line radius 20, a round section 4 across, 3
/// turns of pitch 8) builds the solid its closed form gives, or is refused with the reason. The
/// coil's edges are its seam, a helix of radius R = 22 from (22, 0, 0) to (22, 0, 24), and its
/// two end sections, circles of radius 2 in the XZ plane round (20, 0, 0) and (20, 0, 24).
///
/// A circle of radius r = 0.5 centred on the path, its plane at the angle g to the path's normal
/// plane, sweeps A L cos g (the volume swept by a moving plane region is its area times the
/// normal component of its centroid's velocity when the centroid stays on the path; the tube does
/// not overlap itself: r is far under the helix's radius of curvature, about 22.07, and under
/// half the pitch). The helix is L = n sqrt((2 pi R)^2 + p^2) long. Square to it the circle is a
/// pipe, pi r^2 L. Drawn on XZ it leans by g = atan(p / 2 pi R) = 3.3 deg (about
/// -0.16%), giving pi r^2 L cos g = pi r^2 n 2 pi R. The bound 1e-4 tells the two apart: they
/// differ by 1 - cos g = 1.7e-3.
///
/// Round an end section, a circle across it makes a torus, 2 pi^2 (2) r^2. A circle drawn on XZ
/// lies along that section all the way round and sweeps no volume: a refusal naming that.
#[test]
fn a_sweep_along_each_edge_of_a_coil_is_its_closed_form_or_refused() {
    let (r, big_r, p, n) = (0.5, 22.0, 8.0, 3.0);
    let length = n * ((2.0 * PI * big_r).det_powi(2) + p * p).sqrt();
    let mut s = crate::session();
    run(&mut s, "solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 3, "pitch": 8, "body_name": "Spring"}));
    // A profile drawn on XZ.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "OnXZ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [22, 0], "radius": r}));
    run(&mut s, "sketch.finish", json!({}));
    // Square to the helix where it starts: its direction there is (0, 2 pi R, p).
    let t = (2.0 * PI * big_r).det_hypot(p);
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [22, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, p / t, -2.0 * PI * big_r / t]}, "name": "Square"}),
    );
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    run(&mut s, "sketch.finish", json!({}));
    // Across the start section at (22, 0, 0), where it runs along Z.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [22, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Across"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    run(&mut s, "sketch.finish", json!({}));
    let along = |s: &mut Session, sketch: &str, pick: [f64; 3], body: &str| {
        s.execute("solid.sweep", &json!({"sketch": sketch, "path_body": "Spring", "path_edges": [pick], "operation": "new", "body_name": body}))
            .map_err(|e| e.to_string())
    };
    let close = |got: f64, want: f64, what: &str| assert!((got - want).abs() < want * 1e-4, "{what}: {got} vs {want}");
    along(&mut s, "Square", [22.0, 0.0, 0.0], "Pipe").unwrap();
    close(measure(&s, "Pipe").volume, PI * r * r * length, "pipe");
    along(&mut s, "OnXZ", [22.0, 0.0, 0.0], "Leaning").unwrap();
    close(measure(&s, "Leaning").volume, PI * r * r * n * 2.0 * PI * big_r, "leaning");
    along(&mut s, "Across", [18.0, 0.0, 0.0], "Ring").unwrap();
    close(measure(&s, "Ring").volume, 2.0 * PI * PI * 2.0 * r * r, "ring");
    // [20, 0, 0] is as near the seam as the section; the section is taken.
    let before = s.doc.features.len();
    for pick in [[18.0, 0.0, 0.0], [20.0, 0.0, 0.0], [22.0, 0.0, 4.0], [18.0, 0.0, 4.0]] {
        let e = along(&mut s, "OnXZ", pick, "Flat").unwrap_err();
        assert!(e.contains("the profile lies along the path") && !e.contains("SMLib"), "{pick:?}: {e}");
        assert_eq!(s.doc.features.len(), before, "{pick:?}");
    }
}

/// The path: a 40 x 20 rounded rectangle about the origin on XY, corner radius 2, as lines
/// `l1`..`l4` and corner arcs `a1`..`a4` from (-18, -10); and a profile `Prof` across its bottom
/// line at x = 0, `2 w` wide (`w` each side of the path) and 1 high.
fn rounded_rectangle_and_profile(s: &mut Session, w: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(s, "sketch.line", json!({"points": [[-18.0, -10.0], [18.0, -10.0]], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [18.0, -8.0], "start": [18.0, -10.0], "end": [20.0, -8.0]}));
    run(s, "sketch.line", json!({"points": [[20.0, -8.0], [20.0, 8.0]], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [18.0, 8.0], "start": [20.0, 8.0], "end": [18.0, 10.0]}));
    run(s, "sketch.line", json!({"points": [[18.0, 10.0], [-18.0, 10.0]], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [-18.0, 8.0], "start": [-18.0, 10.0], "end": [-20.0, 8.0]}));
    run(s, "sketch.line", json!({"points": [[-20.0, 8.0], [-20.0, -8.0]], "infer": false}));
    run(s, "sketch.arc.center_point", json!({"center": [-18.0, -8.0], "start": [-20.0, -8.0], "end": [-18.0, -10.0]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, -10.0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(s, "sketch.line", json!({"points": [[-w, 0], [w, 0], [w, 1], [-w, 1]], "closed": true, "infer": false}));
    run(s, "sketch.finish", json!({}));
}

fn sweep_along(s: &mut Session, path: &[&str], name: &str) -> Result<Value, String> {
    s.execute("solid.sweep", &json!({"sketch": "Prof", "path_sketch": "Path", "path": path, "operation": "new", "name": name}))
        .map_err(|e| e.to_string())
}

/// The volume of the one body the session holds.
fn only_volume(s: &Session) -> f64 {
    let w = s.world_state().unwrap();
    assert_eq!(w.bodies.len(), 1, "one body");
    solidcraft_kernel::measure(&w.bodies[0].body).unwrap().volume
}

/// The 4 x 1 profile swept round the closed rounded rectangle with
/// its inner edge on the corner arcs' centres, so each corner's inside wall closes to that edge.
/// A solid of the profile's area times the path's length (its centroid on the path, Pappus):
/// `4 (2 (40 - 4) + 2 (20 - 4) + 4 pi)` = 466.26548 mm³.
#[test]
fn a_closed_sweep_whose_inner_edge_lies_on_the_corner_centres_builds() {
    let mut s = crate::session();
    rounded_rectangle_and_profile(&mut s, 2.0);
    sweep_along(&mut s, &["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"], "S").unwrap();
    let want = 4.0 * (2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0) + 4.0 * PI);
    assert!((want - 466.265_48).abs() < 1e-5);
    let got = only_volume(&s);
    assert!((got - want).abs() <= 1e-6 * want, "volume {got} vs {want}");
}

/// the same closed sweep with `w = 2 - 1e-6`, so the profile's inner edge lies `1e-6` mm
/// inside the corner centres. Still a solid, and still the Pappus volume: profile area times the
/// centreline, `(2 w) (104 + 4 pi)`.
#[test]
fn a_closed_sweep_whose_inner_edge_lies_1e_6_inside_the_corner_centres_builds() {
    let mut s = crate::session();
    let w = 2.0 - 1e-6;
    rounded_rectangle_and_profile(&mut s, w);
    let built = sweep_along(&mut s, &["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"], "S");
    assert!(built.is_ok(), "sweep refused: {built:?}");
    let want = (2.0 * w) * (104.0 + 4.0 * PI);
    let got = only_volume(&s);
    assert!((got - want).abs() <= 1e-9 * want, "volume {got} vs {want}");
}

/// the same closed sweep with the inner edge `delta` mm inside the corner centres,
/// `delta` from `6e-6` to `1.5e-5` (`w = 2 - delta`). Still a solid, and still the Pappus
/// volume: profile area times the centreline, `(2 w) (104 + 4 pi)`.
#[test]
fn a_closed_sweep_whose_inner_edge_lies_8e_6_to_1_2e_5_inside_the_corner_centres_builds() {
    let mut failed = String::new();
    for delta in [6e-6, 8e-6, 9e-6, 1e-5, 1.2e-5, 1.5e-5] {
        let mut s = crate::session();
        let w = 2.0 - delta;
        rounded_rectangle_and_profile(&mut s, w);
        match sweep_along(&mut s, &["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"], "S") {
            Ok(_) => {
                let want = (2.0 * w) * (104.0 + 4.0 * PI);
                let got = only_volume(&s);
                if !((got - want).abs() <= 1e-9 * want) {
                    failed.push_str(&format!("delta={delta}: volume {got} vs {want}\n"));
                }
            }
            Err(err) => failed.push_str(&format!("delta={delta}: {err}\n")),
        }
    }
    assert!(failed.is_empty(), "{failed}");
}

/// The same profile along the open run `l1`..`l3` (two corners, the inner edge on their centres
/// too) is still the exact piecewise sweep: `4 (36 + 16 + 36 + 2 pi)`.
#[test]
fn an_open_sweep_whose_inner_edge_lies_on_the_corner_centres_builds() {
    let mut s = crate::session();
    rounded_rectangle_and_profile(&mut s, 2.0);
    sweep_along(&mut s, &["l1", "a1", "l2", "a2", "l3"], "S").unwrap();
    let want = 4.0 * (36.0 + 16.0 + 36.0 + 2.0 * PI);
    let got = only_volume(&s);
    assert!((got - want).abs() <= 1e-6 * want, "volume {got} vs {want}");
}

/// A round hole tangent to the floor of a swept round groove is cut from the block, one
/// shell, at the closed-form volume. Saved and reopened, the volume and the area are unchanged.
///
/// The block is the rectangle (-20, 0)–(20, 40) extruded 20 the negative way: 40 × 40 × 20 = 32000.
/// The profile is the lower semicircle of radius R = 4 centred at (0, 16.8) (clockwise from
/// (4, 16.8) to (-4, 16.8), closed on the diameter). Its bottom point is the path's start. The
/// path runs straight for L = 6 along -Z, then a quarter circle of radius R about the semicircle's
/// centre, so the profile turns 90° about its diameter. One circular copy about the Z axis through
/// that centre puts the other semicircle opposite the first.
///
/// On the straight run the two semicylinders are one cylinder, π R² L. On the quarter turn each
/// semicircular disk spins 90° about its diameter: area π R² / 2, centroid 4R/(3π) from the
/// diameter, so the centroid's quarter circle is 2R/3 long and the volume is π R³ / 3. The pair is
/// the hemisphere (2/3) π R³. They meet on the diameter's plane and on z = -L, so the union removes
/// each point once.
///
/// The hole is a cylinder of radius r = 3.1 and length H - L = 14, from the bottom face up to the
/// hemisphere's equator. Its axis is d = R - r from the sphere's centre, so the cylinder sits
/// inside the sphere and touches it at the groove's floor. The straight run is z ≥ -L and the hole
/// is z ≤ -L, so they share no volume. The overlap is the half-ball inside the cylinder: the ball
/// and the cylinder are symmetric in z, and the ball meets the cylinder only for |z| ≤ R, inside
/// the hole's length, so the half is half of ∬_D 2 sqrt(R² - x² - y²) dA over the cylinder's
/// section D (that disk lies inside the equator, tangent at one point). With b = asin(√(r/R)),
/// so sin² b = r/R and cos² b = d/R, the half-integral is (32/3) R³ K,
/// K = b/8 - sin(4b)/32 - sin³(2b)/24. It was subtracted with both solids, so it is added back:
/// V = 32000 - π R² L - (2/3) π R³ - π r² (H - L) + (32/3) R³ K = 31236.592990994.
///
/// `measure` integrates at `solidcraft_smlib::MEASURE_ACCURACY` (1e-8 relative), about 3e-4 mm³
/// on this volume, which is coarser than 1e-6 absolute, so the bound is 1e-3.
#[test]
fn hole_touches_the_floor_of_a_swept_groove() {
    let (big_r, radius, straight, height) = (4.0_f64, 3.1_f64, 6.0_f64, 20.0_f64);
    let b = (radius / big_r).sqrt().det_asin();
    let k = b / 8.0 - (4.0 * b).det_sin() / 32.0 - (2.0 * b).det_sin().det_powi(3) / 24.0;
    let want = 32_000.0 - PI * big_r * big_r * straight - (2.0 / 3.0) * PI * big_r.det_powi(3) - PI * radius * radius * (height - straight)
        + (32.0 / 3.0) * big_r.det_powi(3) * k;
    // The expression above, not a measured volume.
    assert!((want - 31_236.592_990_994).abs() < 1e-9, "closed form {want}");

    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Block"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20.0, 0.0], "p1": [20.0, 40.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 20, "direction": "negative", "operation": "new", "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Prof"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.0, 16.8], "start": [4.0, 16.8], "end": [-4.0, 16.8], "clockwise": true, "id": "cap"}));
    run(&mut s, "sketch.line", json!({"points": [[-4.0, 16.8], [4.0, 16.8]], "infer": false, "ids": ["dia"]}));
    run(&mut s, "sketch.finish", json!({}));
    // Sketch x is world -Z, sketch y is world Y: the path's (u, v) is world (0, v, -u).
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0.0, 0.0, 0.0], "x_dir": [0.0, 0.0, -1.0], "y_dir": [0.0, 1.0, 0.0]}, "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 12.8], [6.0, 12.8]], "infer": false, "ids": ["leg"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [6.0, 16.8], "start": [6.0, 12.8], "end": [10.0, 16.8], "id": "bend"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({
            "sketch": "Prof",
            "path_sketch": "Path",
            "path": ["leg", "bend"],
            "operation": "cut",
            "targets": ["B"],
            "name": "Groove"
        }),
    );
    run(&mut s, "solid.pattern.circular", json!({"features": ["Groove"], "axis": {"origin": [0.0, 16.8, 0.0], "dir": [0.0, 0.0, 1.0]}, "count": 2}));
    let drilled = s.execute(
        "solid.cylinder",
        &json!({
            "radius": radius,
            "height": height - straight,
            "base": [0.0, 15.9, -20.0],
            "axis": "Z",
            "operation": "cut",
            "targets": ["B"]
        }),
    );
    assert!(drilled.is_ok(), "hole tangent to the groove floor: {drilled:?}");
    let m = measure(&s, "B");
    assert!((m.volume - want).abs() < 1e-3, "volume {} vs {want}", m.volume);
    assert_eq!(m.shells, 1, "shells {}", m.shells);
    assert!(m.area.is_finite(), "area {}", m.area);
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let again = measure(&reopened, "B");
    assert!((again.volume - m.volume).abs() < 1e-9 * m.volume, "reopened volume {} vs {}", again.volume, m.volume);
    assert!(again.area.is_finite(), "reopened area {}", again.area);
    assert!((again.area - m.area).abs() < 1e-9 * m.area, "reopened area {} vs {}", again.area, m.area);
}

/// #26077: a stacking lip with a 0.5 mm arc swept round a 40x40 rounded-square block must keep
/// exact analytic/low-span walls (no 162–240 control-point degree-2 splines on the pocket face's
/// projected sketch) so later pocket extrudes and fillets stay fast.
#[test]
fn swept_lip_with_arc_keeps_exact_edges_and_fast_pocket_fillet() {
    let mut s = crate::session();
    let r = 4.0_f64;
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [[r, 0.0], [40.0 - r, 0.0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40.0 - r, r], "start": [40.0 - r, 0.0], "end": [40.0, r]}));
    run(&mut s, "sketch.line", json!({"points": [[40.0, r], [40.0, 40.0 - r]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40.0 - r, 40.0 - r], "start": [40.0, 40.0 - r], "end": [40.0 - r, 40.0]}));
    run(&mut s, "sketch.line", json!({"points": [[40.0 - r, 40.0], [r, 40.0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [r, 40.0 - r], "start": [r, 40.0], "end": [0.0, 40.0 - r]}));
    run(&mut s, "sketch.line", json!({"points": [[0.0, 40.0 - r], [0.0, r]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [r, r], "start": [0.0, r], "end": [r, 0.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "profiles": [0], "operation": "new", "body_name": "Bin", "distance": "28 mm"}));

    let a = [0.25, -28.0];
    let b = [2.85, -28.0];
    let c = [2.15, -28.7];
    let d = [2.15, -30.5];
    let e = [1.103_553_390_593_274_2, -31.546_446_609_406_708];
    let f = [0.25, -31.192_893_218_813_445];
    run(&mut s, "sketch.create", json!({"plane": {"origin": [r, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, -1.0]}, "name": "Lip"}));
    run(&mut s, "sketch.line", json!({"points": [a, b, c, d, e]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0.75, -31.192_893_218_813_435], "start": e, "end": f}));
    run(&mut s, "sketch.line", json!({"points": [f, a]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "Lip", "profiles": [0], "path_sketch": "P", "path": ["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"], "operation": "join", "targets": ["Bin"]}),
    );
    run(
        &mut s,
        "solid.extrude",
        json!({"face": [20.0, 20.0, 28.0], "face_body": "Bin", "operation": "cut", "targets": ["Bin"], "distance": "21 mm", "direction": "negative", "name": "Pocket"}),
    );

    // Inspect the auto-projected face sketch (`Sketch1`) created by `Pocket`: no dense spline.
    let pocket_sketch = s
        .doc
        .features
        .iter()
        .find_map(|feat| match &feat.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } if feat.name == "Sketch1" => Some(sketch),
            _ => None,
        })
        .expect("Pocket's projected sketch");
    let mut arcs = 0usize;
    let mut lines = 0usize;
    let mut splines = 0usize;
    let mut max_spline_pts = 0usize;
    for curve in &pocket_sketch.curves {
        match &curve.kind {
            solidcraft_sketch::CurveKind::Arc { .. } => arcs += 1,
            solidcraft_sketch::CurveKind::Line { .. } => lines += 1,
            solidcraft_sketch::CurveKind::Spline { pts, .. } => {
                splines += 1;
                max_spline_pts = max_spline_pts.max(pts.len());
            }
            _ => {}
        }
    }
    assert_eq!(lines, 12, "expected 12 straight lines on Pocket's projected face sketch");
    assert_eq!(arcs, 12, "expected 12 exact arcs (no dense splines) on Pocket's projected face sketch");
    assert_eq!(splines, 0, "expected zero splines on Pocket's projected face sketch (max_spline_pts={max_spline_pts})");

    // Pocket floor fillets at both 10 mm and 2 mm now succeed cleanly on the exact geometry.
    let before_vol = measure(&s, "Bin").volume;
    run(&mut s, "solid.fillet", json!({"edges": [[20.0, 0.25, 7.0]], "radius": "10 mm", "body": "Bin"}));
    let after_10 = measure(&s, "Bin");
    assert_eq!(after_10.shells, 1);
    assert!(after_10.volume > before_vol, "internal pocket floor fillet adds material: {} > {before_vol}", after_10.volume);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.fillet", json!({"edges": [[20.0, 0.25, 7.0]], "radius": "2 mm", "body": "Bin"}));
    let after_2 = measure(&s, "Bin");
    assert_eq!(after_2.shells, 1);
    assert!(after_2.volume > before_vol, "internal pocket floor fillet adds material: {} > {before_vol}", after_2.volume);
}

/// A profile closed by a fit spline through five points and three lines, swept up the path: one
/// wall over the spline, named after it, where it made one per span (four); `whole_curves: false`
/// keeps a wall per span; a sweep saved before (no field) keeps its walls through a reopening and
/// an Edit Feature; the solid is the same either way.
#[test]
fn a_sweep_makes_one_wall_over_a_spline_in_its_profile() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SP"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [-5, 4], [0, -2], [5, 3], [10, 0]], "ids": ["s1"]}));
    run(&mut s, "sketch.line", json!({"points": ["s1.end", [10, -8], [-10, -8], "s1.start"], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    let faces = |s: &Session, body: &str| s.world_state().unwrap().body(body).unwrap().body.face_count();
    sweep(&mut s, "SP", "Whole", json!({"name": "WholeSweep"})).unwrap();
    assert_eq!(faces(&s, "Whole"), 1 + 3 + 2, "one wall over the spline, the lines', the caps");
    assert_eq!(face_names(&mut s, "Whole").iter().filter(|n| n.contains("side:s1")).count(), 1);
    sweep(&mut s, "SP", "Spans", json!({"whole_curves": false})).unwrap();
    assert_eq!(faces(&s, "Spans"), 4 + 3 + 2, "a wall per span when asked");
    let (w, a) = (measure(&s, "Whole").volume, measure(&s, "Spans").volume);
    assert!((w - a).abs() < 1e-6 * a, "{w} vs {a}");
    // A design saved before the field: its sweep has none, and keeps a wall per span.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for feature in old["features"].as_array_mut().unwrap() {
        if feature["type"] == "sweep" {
            feature.as_object_mut().unwrap().remove("whole_curves");
        }
    }
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(faces(&reopened, "Whole"), 4 + 3 + 2, "a sweep saved before keeps its walls");
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": "WholeSweep", "command": "solid.sweep", "params": {"sketch": "SP", "path_sketch": "P", "path": ["up"], "operation": "new", "body_name": "Whole"}}),
    );
    assert_eq!(faces(&reopened, "Whole"), 4 + 3 + 2, "Edit Feature keeps the walls the sweep has");
    let cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(faces(&cold, "Whole"), 1 + 3 + 2);
}

/// A feature after the sweep that picked an edge of the spline's wall (a fillet of the edge where
/// it meets the first line) still finds that edge when the spline changes shape: the wall is named
/// after its curve, not after a span.
#[test]
fn an_edge_picked_on_a_swept_spline_wall_survives_a_change_of_the_spline() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SP"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [-5, 4], [0, -2], [5, 3], [10, 0]], "ids": ["s1"]}));
    run(&mut s, "sketch.line", json!({"points": ["s1.end", [10, -8], [-10, -8], "s1.start"], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.finish", json!({}));
    sweep(&mut s, "SP", "Swept", json!({})).unwrap();
    run(&mut s, "solid.fillet", json!({"edges": [[10, 0, 20]], "radius": 1, "body": "Swept", "name": "Round1"}));
    let round = s.doc.find_feature("Round1").unwrap().id;
    let ok = |s: &Session| s.model.results.iter().find(|r| r.id == round).is_some_and(|r| r.error.is_none());
    assert!(ok(&s));
    let before = s.world_state().unwrap().body("Swept").unwrap().body.face_count();
    // Move the middle fit point: the spline changes shape, its spans with it.
    let sketch = s.doc.find_feature("SP").unwrap().id;
    let sk = s.model.state().sketch(sketch).unwrap().sketch.clone();
    let solidcraft_sketch::CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index("s1").unwrap()].kind else { panic!("a spline") };
    let middle = sk.points[pts[2]].id.clone();
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.move_point", json!({"point": middle, "to": [0, -5]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(ok(&s), "the fillet still finds its edge");
    assert_eq!(s.world_state().unwrap().body("Swept").unwrap().body.face_count(), before, "the same faces, one of them the round");
}

/// A circle on the XZ plane (radius 2, its centre 30 from the Z axis) swept along an equation
/// curve that is a helix about Z from that centre (pitch 8, 1.5 turns), its turn fixed by Z: the
/// circle carried by the helix's screw motion, which keeps it in a plane through the axis, so a
/// coil of volume 2π · turns · area · 30 (Pappus). Its faces are named as the same sweep's that
/// turns with the path.
#[test]
fn a_sweep_along_a_helix_keeping_its_turn_to_the_axis_is_the_screw_sweep() {
    let mut s = crate::session();
    run(&mut s, "sketch.create3d", json!({"name": "H"}));
    run(
        &mut s,
        "sketch.equation_curve",
        json!({"sketch": "H", "x": "30 * cos(t * 360)", "y": "30 * sin(t * 360)", "z": "8 * t", "start": 0, "end": 1.5}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "C"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 2, "id": "c"}));
    run(&mut s, "sketch.finish", json!({}));
    let coil = |s: &mut Session, body: &str, orientation: Value| {
        run(
            s,
            "solid.sweep",
            json!({"sketch": "C", "path_sketch": "H", "path": [{"curve": "w1", "sketch": "H"}], "operation": "new", "body_name": body, "orientation": orientation}),
        )
    };
    coil(&mut s, "Coil", json!([0, 0, 1]));
    let body = &s.world_state().unwrap().body("Coil").unwrap().body.clone();
    let v = solidcraft_kernel::validity(body);
    assert!(v.ok(), "{v:?}");
    let want = 2.0 * PI * 1.5 * PI * 4.0 * 30.0;
    let got = measure(&s, "Coil").volume;
    assert!((got - want).abs() < 1e-4 * want, "{got} vs {want}");
    coil(&mut s, "Turning", json!("perpendicular"));
    assert_eq!(face_names(&mut s, "Coil"), face_names(&mut s, "Turning"));
}

/// A circle on the plane square to an equation curve's start, swept along it: the curve is a
/// helix (radius 30, pitch 8, 1.5 turns), drawn as a spline that starts a degree or two off the
/// helix's direction, and the plane leans as far. The coil is that of a circle square to the
/// helix all the way (area · the helix's length, by Pappus), as the sweep that turns with the
/// path makes it. On the helix's own normal plane, the circle is swept as drawn.
#[test]
fn a_profile_on_a_plane_square_to_an_equation_curve_is_swept_square_to_its_helix() {
    let rise = 8.0 / (2.0 * PI);
    let slant = 30f64.det_hypot(rise);
    let want = PI * 4.0 * 1.5 * 2.0 * PI * slant;
    let square =
        json!({"origin": [30, 0, 0], "normal": [0, -30.0 / slant, -rise / slant], "x_dir": [1, 0, 0], "y_dir": [0, -rise / slant, 30.0 / slant]});
    for (plane, orientation, within) in
        [(json!("p0"), json!([0, 0, 1]), 1e-6), (square, json!([0, 0, 1]), 1e-6), (json!("p0"), json!("perpendicular"), 1e-5)]
    {
        let mut s = crate::session();
        run(&mut s, "sketch.create3d", json!({"name": "H"}));
        run(
            &mut s,
            "sketch.equation_curve",
            json!({"sketch": "H", "x": "30 * cos(t * 360)", "y": "30 * sin(t * 360)", "z": "8 * t", "start": 0, "end": 1.5}),
        );
        run(&mut s, "construct.plane.along_path", json!({"name": "p0", "path": {"curve": "w1", "sketch": "H"}, "t": 0}));
        run(&mut s, "sketch.create", json!({"plane": plane, "name": "C"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.sweep",
            json!({"sketch": "C", "path_sketch": "H", "path": [{"curve": "w1", "sketch": "H"}], "operation": "new", "body_name": "Coil", "orientation": orientation}),
        );
        let got = measure(&s, "Coil").volume;
        assert!((got - want).abs() < within * want, "{plane} {orientation}: {got} vs {want}");
    }
}

/// #29376: a bead swept along a helix of an equation curve, its turn fixed by the axis, joined to
/// the cylinder the helix winds on. The equation curve is a spline through the formulas' points
/// that strays from them by up to 0.01 mm, so the bead's walls skinned along it wove about the
/// cylinder by up to 8e-3 mm, and the join failed ("the vertex related to the other edge use's
/// vertex is not an end of the primary edge", or an intersection loop left open). Along the
/// helix the formulas trace, the bead is its screw sweep and joins to one valid solid, more than
/// the cylinder by less than the bead (half the bead's depth is sunk in the cylinder).
#[test]
fn a_bead_swept_along_a_helix_equation_curve_joins_the_cylinder_it_winds_on() {
    for (radius, height) in [(30.0, 8.0), (28.0, 8.0)] {
        let build = |operation: &str| {
            let mut s = crate::session();
            let parameter = |s: &mut Session, name: &str, expression: String| {
                run(s, "parameters.add", json!({"name": name, "expression": expression}));
            };
            parameter(&mut s, "height", format!("{height} mm"));
            parameter(&mut s, "core_r", format!("{radius} mm"));
            for (name, expression) in [
                ("pitch", "4 mm"),
                ("width", "2.7 mm"),
                ("r2", "0.6 mm"),
                ("depth", "1.35 mm"),
                ("r1", "0.366 * width"),
                ("span", "sqrt((r1 + r2)^2 - (depth - r1 - r2)^2)"),
                ("embed", "0.5 mm"),
            ] {
                parameter(&mut s, name, expression.to_string());
            }
            run(&mut s, "solid.cylinder", json!({"radius": "core_r", "height": "height", "operation": "new", "name": "core"}));
            run(&mut s, "sketch.create3d", json!({"name": "helix"}));
            run(
                &mut s,
                "sketch.equation_curve",
                json!({"sketch": "helix", "x": "core_r * cos(t * 360)", "y": "core_r * sin(t * 360)", "z": "span + pitch * t", "start": 0, "end": "(height - 2 * span) / pitch", "tolerance": 0.01}),
            );
            run(&mut s, "construct.plane.along_path", json!({"name": "p0", "path": {"curve": "w1", "sketch": "helix"}, "t": 0}));
            run(&mut s, "sketch.create", json!({"plane": "p0", "name": "profile"}));
            let at = |u: &str, v: &str| json!([format!("-depth * {u}"), format!("span * {v}")]);
            run(
                &mut s,
                "sketch.arc.three_point",
                json!({"start": at("0", "-1"), "through": at("0.10743053", "-0.75089313"), "end": at("0.37778617", "-0.62221383"), "connect": true}),
            );
            run(
                &mut s,
                "sketch.arc.three_point",
                json!({"start": at("0.37778617", "-0.62221383"), "through": at("1", "0"), "end": at("0.37778617", "0.62221383"), "connect": true}),
            );
            run(
                &mut s,
                "sketch.arc.three_point",
                json!({"start": at("0.37778617", "0.62221383"), "through": at("0.10743053", "0.75089313"), "end": at("0", "1"), "connect": true}),
            );
            run(
                &mut s,
                "sketch.line",
                json!({"points": [at("0", "1"), ["embed", "span"], ["embed", "-span"], at("0", "-1")], "closed": false, "connect": true}),
            );
            run(&mut s, "sketch.finish", json!({}));
            run(
                &mut s,
                "solid.sweep",
                json!({"sketch": "profile", "path_sketch": "helix", "path": [{"curve": "w1", "sketch": "helix"}], "operation": operation, "orientation": [0, 0, 1], "name": "bead"}),
            );
            s
        };
        let joined = build("join");
        let state = joined.model.state();
        assert_eq!(state.bodies.len(), 1, "r{radius} h{height}");
        let body = &state.bodies[0].body;
        let v = solidcraft_kernel::validity(body);
        assert!(v.ok(), "r{radius} h{height}: {v:?}");
        let joined_volume = solidcraft_kernel::measure(body).unwrap().volume;
        let apart = build("new");
        let bead = apart.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).fold(f64::NAN, f64::min);
        let core = PI * radius * radius * height;
        assert!(joined_volume > core + 0.5 * bead && joined_volume < core + bead, "r{radius} h{height}: {joined_volume} (core {core}, bead {bead})");
    }
}

/// A sweep along a helix equation curve that the screw sweep does not make is the sweep along the
/// curve as drawn, from the plane as given: the same as along a drawn 3D spline through the
/// curve's own points. A profile with a hole, a turn fixed by a direction off the axis or across
/// it, and a profile reaching past the axis, which a screw motion would sweep over itself.
#[test]
fn a_sweep_the_screw_sweep_does_not_make_follows_the_equation_curve_as_drawn() {
    let axis = json!([0, 0, 1]);
    for (name, helix_radius, turns, circles, orientation) in [
        ("a hole", 20.0, 1.5, vec![2.0, 1.0], axis.clone()),
        ("a hole, off the axis", 20.0, 1.5, vec![2.0, 1.0], json!([0, 0.176, 1])),
        ("off the axis", 20.0, 1.5, vec![2.0], json!([0, 0.176, 1])),
        ("a hair off the axis", 20.0, 1.5, vec![2.0], json!([0, 1e-4, 1])),
        ("across the axis", 20.0, 1.5, vec![2.0], json!([1, 0, 0])),
        ("past the axis", 3.0, 2.0, vec![4.0], axis),
    ] {
        let mut s = crate::session();
        run(&mut s, "sketch.create3d", json!({"name": "H"}));
        run(
            &mut s,
            "sketch.equation_curve",
            json!({"sketch": "H", "x": format!("{helix_radius} * cos(t * 360)"), "y": format!("{helix_radius} * sin(t * 360)"), "z": "8 * t", "start": 0, "end": turns}),
        );
        let fit = s.world_state().unwrap().sketches.iter().flat_map(|k| &k.sketch.wires).find(|w| w.id == "w1").unwrap().fit.clone();
        run(&mut s, "sketch.create3d", json!({"name": "D"}));
        let points: Vec<[f64; 3]> = fit.iter().map(|p| [p.x, p.y, p.z]).collect();
        let drawn = run(&mut s, "sketch.spline3d", json!({"sketch": "D", "points": points}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "construct.plane.along_path", json!({"name": "p0", "path": {"curve": "w1", "sketch": "H"}, "t": 0}));
        run(&mut s, "sketch.create", json!({"plane": "p0", "name": "C"}));
        for radius in &circles {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        }
        run(&mut s, "sketch.finish", json!({}));
        let mut along = |sketch: &str, curve: &str, body: &str| {
            let p = json!({"sketch": "C", "path_sketch": sketch, "path": [{"curve": curve, "sketch": sketch}], "operation": "new", "body_name": body, "orientation": orientation.clone(), "profiles": [0]});
            run(&mut s, "solid.sweep", p);
            measure(&s, body).volume
        };
        let (equation, drawn) = (along("H", "w1", "Equation"), along("D", &drawn, "Drawn"));
        assert!((equation - drawn).abs() < 1e-12 * drawn, "{name}: {equation} vs {drawn}");
    }
}

/// Parts from the review of #36997: a bead of exactly one turn, taller than its pitch, so its
/// first and last sections overlap in one plane, joined to a cylinder on the axis. The turns are
/// read back from the drawn path (SolidCraft's own Helix, or an equation curve started a few turns
/// on) and came out a hair short of one, which put the two end faces in planes that were almost
/// one: the first part came back open without a word, the others were refused. The profile is a
/// trapezoid with two sides along the axis, on a plane through it, so the joined volume is the
/// cylinder and 2π ∫ r · its height dr outside it, a quadratic Simpson's rule gives exactly.
#[test]
fn a_bead_of_one_turn_taller_than_its_pitch_joins_its_cylinder() {
    // The path's radius, start and pitch; the profile's inner and outer sides (radius, from, to); the core's radius and height.
    let detached = ((8.039, 2.857, 1.425912), [(9.72671711165552, 1.541, 1.541), (10.88071711165552, 1.541, 4.173)], (8.039, 6.831));
    let across = ((5.11, 2.282, 1.135158), [(4.147, 1.324, 3.24), (6.073, 2.1862, 2.3778)], (5.341, 6.638));
    let level = ((5.618, 2.438, 1.135), [(5.205, 1.719, 3.157), (6.032, 2.0785, 2.7975)], (5.618, 6.011));
    for (name, started, ((radius, from, pitch), [inner, outer], (core, height))) in [
        ("apart from the core", None, detached),
        ("across the core's wall", None, across),
        ("on the core's wall", None, level),
        ("on the core's wall, its curve from t = 7", Some(7), level),
        ("apart from the core, its curve from t = 0", Some(0), detached),
    ] {
        let mut s = crate::session();
        if let Some(t0) = started {
            run(&mut s, "sketch.create3d", json!({"name": "H"}));
            run(
                &mut s,
                "sketch.equation_curve",
                json!({"sketch": "H", "x": format!("{radius} * cos(t * 360)"), "y": format!("{radius} * sin(t * 360)"), "z": format!("{from} + {pitch} * (t - {t0})"), "start": t0, "end": t0 + 1}),
            );
        } else {
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, from], "radius": radius, "height": pitch, "operation": "new", "body_name": "Bar"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
            run(&mut s, "sketch.helix", json!({"face": [radius, 0, from + 0.5 * pitch], "input": "turns", "turns": 1}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(
            &mut s,
            "sketch.create",
            json!({"plane": {"origin": [0, 0, 0], "normal": [0, -1, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "C"}),
        );
        let mut points = vec![[inner.0, inner.1], [outer.0, outer.1], [outer.0, outer.2]];
        if inner.2 > inner.1 {
            points.push([inner.0, inner.2]);
        }
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.cylinder", json!({"radius": core, "height": height, "operation": "new", "body_name": "Core"}));
        run(
            &mut s,
            "solid.sweep",
            json!({"sketch": "C", "path_sketch": "H", "path": [{"curve": "w1", "sketch": "H"}], "operation": "join", "orientation": [0, 0, 1], "targets": ["Core"]}),
        );
        let body = &s.world_state().unwrap().body("Core").unwrap().body.clone();
        let v = solidcraft_kernel::validity(body);
        assert!(v.ok(), "{name}: {v:?}");
        let ring = |r: f64| {
            let along = (r - inner.0) / (outer.0 - inner.0);
            r * ((inner.2 - inner.1) * (1.0 - along) + (outer.2 - outer.1) * along)
        };
        let a = f64::max(core, inner.0);
        let want = PI * core * core * height + 2.0 * PI * (outer.0 - a) / 6.0 * (ring(a) + 4.0 * ring(0.5 * (a + outer.0)) + ring(outer.0));
        let got = measure(&s, "Core").volume;
        assert!((got - want).abs() < 1e-8 * want, "{name}: {got} vs {want}");
    }
}

/// A bead 2 mm square at radius 15, `turns` of pitch 5 from height 5 up, swept along the helix of an
/// equation curve or the Helix of a cylinder's face.
fn bead_on_a_helix(equation: bool, turns: f64) -> Session {
    let mut s = crate::session();
    if equation {
        run(&mut s, "sketch.create3d", json!({"name": "H"}));
        run(
            &mut s,
            "sketch.equation_curve",
            json!({"sketch": "H", "x": "15 * cos(t * 360)", "y": "15 * sin(t * 360)", "z": "5 + 5 * t", "start": 0, "end": turns}),
        );
    } else {
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 5], "radius": 15, "height": 5.0 * turns, "operation": "new", "body_name": "Bar"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
        let end = json!({"angle": 360.0 * turns.fract()});
        run(&mut s, "sketch.helix", json!({"face": [15, 0, 5.0 + 2.5 * turns], "input": "turns", "turns": turns, "end": end}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "normal": [0, -1, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "C"}));
    run(&mut s, "sketch.line", json!({"points": [[14, 4], [16, 4], [16, 6], [14, 6]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "C", "path_sketch": "H", "path": [{"curve": "w1", "sketch": "H"}], "operation": "new", "orientation": [0, 0, 1], "body_name": "Bead"}),
    );
    s
}

/// `command` on [`bead_on_a_helix`]: the bead's own volume first, then a valid body and what it
/// adds, within `within` of `adds`.
fn next_step_adds(equation: bool, turns: f64, what: &str, command: &str, params: &Value, adds: f64, within: f64) {
    let mut s = bead_on_a_helix(equation, turns);
    let bead = 4.0 * 2.0 * PI * 15.0 * turns;
    let before = measure(&s, "Bead").volume;
    let case = format!("equation curve {equation}, {turns} turns, {what}");
    assert!((before - bead).abs() < 1e-8 * bead, "{case}: {before} vs {bead}");
    s.execute(command, params).unwrap_or_else(|e| panic!("{case}: {e}"));
    let v = solidcraft_kernel::validity(&s.world_state().unwrap().body("Bead").unwrap().body);
    assert!(v.ok(), "{case}: {v:?}");
    let got = measure(&s, "Bead").volume - before;
    assert!((got - adds).abs() < within, "{case}: adds {got} vs {adds}");
}

/// How long the helix of [`bead_on_a_helix`] is at radius `r`, over one radian of turn.
fn helix_slant(r: f64) -> f64 {
    r.det_hypot(5.0 / (2.0 * PI))
}

/// The area of a flank of [`bead_on_a_helix`]: 2π · `turns` · ∫ √(r² + (5/2π)²) dr.
fn flank_area(turns: f64) -> f64 {
    2.0 * PI * turns * 2.0 / 6.0 * (helix_slant(14.0) + 4.0 * helix_slant(15.0) + helix_slant(16.0))
}

/// Three turns of [`bead_on_a_helix`]. Each flank is one face, so the next feature takes it whole, as
/// on a sweep along any other path: moved out 0.1 mm it adds 0.1 times its area. The start's face,
/// pulled 0.5 mm, adds 0.5 times its area; a round of 0.2 mm along its four edges takes off (1 − π/4)
/// · 0.2² times their length, but for its corners, and one of 0.1 mm along a flank's edges as much of
/// theirs. In half turns, the flank was refused ("a blend on a moved face whose section is no circle",
/// #36997).
#[test]
fn a_flank_and_an_end_of_a_bead_swept_along_a_helix_take_the_next_feature() {
    let turns = 3.0;
    let flank = flank_area(turns);
    let rounded = |radius: f64, length: f64| -(1.0 - PI / 4.0) * radius * radius * length;
    let flank_edges = 2.0 * PI * turns * (helix_slant(14.0) + helix_slant(16.0)) + 4.0;
    // On the bead 1.25 turns up, at angle 90°, outside the cylinder: its lower and its upper flank.
    let on_flank = |z: f64| json!([[0, 15.5, 5.0 + 5.0 * 1.25 + z]]);
    let steps = [
        ("the lower flank", "solid.offset_face", json!({"faces": on_flank(-1.0), "distance": 0.1}), 0.1 * flank, 1e-3 * flank),
        ("the upper flank", "solid.offset_face", json!({"faces": on_flank(1.0), "distance": 0.1}), 0.1 * flank, 1e-3 * flank),
        ("the start", "solid.press_pull", json!({"face": [15.5, 0, 5.5], "distance": 0.5}), 2.0, 1e-2),
        ("the start's edges", "solid.fillet", json!({"faces": [[15.5, 0, 5.5]], "radius": 0.2}), rounded(0.2, 8.0), 1e-2),
        ("the upper flank's edges", "solid.fillet", json!({"faces": on_flank(1.0), "radius": 0.1}), rounded(0.1, flank_edges), 1e-2),
    ];
    for equation in [true, false] {
        for (what, command, params, adds, within) in &steps {
            next_step_adds(equation, turns, what, command, params, *adds, *within);
        }
    }
}

/// [`bead_on_a_helix`] of turns that are no multiple of a half. The spans of the last part of a turn
/// were narrower than the half turns' and met them at a small kink, a crease in the middle of the
/// flank: Offset Face refused it ("the face can't be moved by this amount", #36997). Now every span
/// is as wide, and the flank moved out 0.1 mm adds 0.1 times its area, to the tolerance of the
/// offset; a round along its edges takes off what it takes off whole turns.
#[test]
fn a_flank_of_a_bead_of_part_turns_moves_and_rounds() {
    let on_flank = |z: f64| json!([[0, 15.5, 5.0 + 5.0 * 1.25 + z]]);
    for (equation, turns) in [(true, 2.6), (false, 2.6), (true, 5.1)] {
        let flank = flank_area(turns);
        let params = json!({"faces": on_flank(1.0), "distance": 0.1});
        next_step_adds(equation, turns, "the upper flank", "solid.offset_face", &params, 0.1 * flank, 1e-6 * flank);
    }
    let turns = 2.6;
    let edges = 2.0 * PI * turns * (helix_slant(14.0) + helix_slant(16.0)) + 4.0;
    let params = json!({"faces": on_flank(1.0), "radius": 0.1});
    next_step_adds(true, turns, "the upper flank's edges", "solid.fillet", &params, -(1.0 - PI / 4.0) * 0.01 * edges, 1e-2);
}

/// The issue's command path: a one-sided square reaches the radius-2 fillet's axis.
#[test]
fn sweep_profile_touching_round_centre_cuts() {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 100, "height": 20,
        "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 10]], "radius": 2, "body": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 18], "p1": [2, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": 3, "profiles": [0], "operation": "cut",
        "path_body": "Base", "path_edges": [[50, 0, 20], [99.414, 0.586, 20], [100, 50, 20]],
        "exact_regions": true, "all_bodies_touched": true}),
    );
    // Filleted base: 100*100*20 - (2*2 - pi*2*2/4)*20.
    // Removed: two disjoint 98*2*2 straight prisms, plus a quarter disk of radius 2
    // and height 2: 784 + 2*pi. Remaining volume: 199136 + 18*pi mm³.
    let want = 199_136.0 + 18.0 * PI;
    let got = only_volume(&s);
    assert!((got - want).abs() < 1e-5, "volume {got}, expected {want}");
}

/// The issue's 1.9 mm square stays short of the axis and keeps main's body (Pappus).
#[test]
fn sweep_profile_short_of_round_centre_keeps_main_body() {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 100, "height": 20,
        "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 10]], "radius": 2, "body": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 18.1], "p1": [1.9, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": 3, "profiles": [0], "operation": "cut",
        "path_body": "Base", "path_edges": [[50, 0, 20], [99.414, 0.586, 20], [100, 50, 20]],
        "exact_regions": true, "all_bodies_touched": true}),
    );
    // Base = 200000 - 80 + 20*pi. Two 98*1.9*1.9 bars are removed.
    // Pappus: the bend's area 1.9² travels a quarter circle at centroid radius
    // 2 - 1.9/2 = 1.05, removing 1.9² * 1.05 * pi/2.
    let want = 200_000.0 - 80.0 + 20.0 * PI - 2.0 * 98.0 * 1.9 * 1.9 - 1.9 * 1.9 * 1.05 * PI / 2.0;
    let got = only_volume(&s);
    assert!((got - want).abs() < 1e-5, "volume {got}, expected {want}");
}

#[test]
fn sweep_profile_past_round_centre_makes_union() {
    let mut s = crate::session();
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 100, "height": 20,
        "corner": [0, 0, 0], "operation": "new", "body_name": "Base"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[100, 0, 10]], "radius": 2, "body": "Base"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 18], "p1": [3, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": 3, "profiles": [0], "operation": "new",
        "path_body": "Base", "path_edges": [[50, 0, 20], [99.414, 0.586, 20], [100, 50, 20]],
        "exact_regions": true, "all_bodies_touched": true}),
    );
    // Two 98 x 3 x 2 bars share a 1 x 1 x 2 corner. The bend adds a
    // quarter disc of radius 2, 2 mm high. Its inner quarter disc of radius 1
    // lies inside the shared corner: 2*98*3*2 - 1*1*2 + pi*2*2/4*2.
    let want = 1176.0 + 2.0 * PI - 2.0;
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 2);
    let got = solidcraft_kernel::measure(&world.bodies[1].body).unwrap().volume;
    assert!((got - want).abs() < 1e-5, "volume {got}, expected {want}");
}

/// `sweep-groove-1.9-round-0.69.0.sc` was saved by SolidCraft 0.69.0: #32362's boundary case, the
/// 1.9 x 1.9 square that stops 0.1 short of the r 2 fillet's axis, cut along the same three top
/// edges as `sweep_profile_touching_round_centre_cuts`. 0.69.0 built it. With the touch test
/// switching routes it still rebuilds as saved: nothing is said to have come out differently, and
/// the body is the closed form, the filleted base `200000 - 20 (4 - π)` less two straight 98 mm
/// prisms of 1.9², and the square swept round the quarter turn, its centroid `2 - 0.95` from the
/// axis (Pappus): `1.9² (π/2) (2 - 0.95)`.
#[test]
fn a_groove_short_of_the_round_centre_saved_by_0_69_0_opens_unchanged() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-groove-1.9-round-0.69.0.sc");
    let mut s = Session::default();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let w = 1.9;
    let want = 200_000.0 - 20.0 * (4.0 - PI) - 2.0 * 98.0 * w * w - w * w * (PI / 2.0) * (2.0 - w / 2.0);
    assert!((want - 199_269.317_75).abs() < 1e-4, "{want}");
    let got = only_volume(&s);
    assert!((got - want).abs() < 1e-6, "volume {got}, expected {want}");
    assert_eq!(s.world_state().unwrap().bodies[0].body.face_count(), 13);
}
