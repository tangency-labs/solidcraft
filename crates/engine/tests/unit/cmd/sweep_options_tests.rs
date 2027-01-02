//! Sweep options through the commands: orientation, twist and end scale on solid.sweep and
//! surface.sweep, checked against analytic values; naming, saving and hostile values.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;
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

/// #16145: a surface sweep turns past four turns, as a thread needs. A line 5 long from the
/// path outward, swept 40 up through ten turns, is a helicoid: its area is the twist times the
/// integral of `sqrt(r^2 + c^2)` over the line, `c` the rise per radian. It is one face, and the
/// same one turned the other way has the same area.
#[test]
fn a_surface_sweep_takes_ten_turns() {
    let mut s = setup();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "R"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 0]], "ids": ["r"]}));
    run(&mut s, "sketch.finish", json!({}));
    let twist = 20.0 * PI;
    let (r, c) = (5.0f64, 40.0 / twist);
    let slant = r.det_hypot(c);
    let want = twist * 0.5 * (r * slant + c * c * ((r + slant) / c).det_ln());
    for (body, angle) in [("Right", "3600 deg"), ("Left", "-3600 deg")] {
        run(&mut s, "surface.sweep", json!({"sketch": "R", "curves": ["r"], "path_sketch": "P", "path": ["up"], "twist": angle, "body_name": body}));
        let area = measure(&s, body).area;
        assert!((area - want).abs() < 1e-7 * want, "{body}: {area} vs {want}");
        assert_eq!(face_names(&mut s, body).len(), 1, "{body}");
    }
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
    run(&mut s, "solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let before = s.doc.features.len();
    for bad in [
        json!({"twist": "NaN"}),
        json!({"twist": 1e300}),
        json!({"twist": "1e9 deg"}),
        json!({"twist": "18001 deg"}),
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
        json!({"orientation": {"faces": [[0, 0, 0]]}}),
        json!({"orientation": {"faces": [], "body": "Block"}}),
        json!({"orientation": {"faces": [[0, 0]], "body": "Block"}}),
        json!({"orientation": {"faces": [[0, 0, 1e300]], "body": "Block"}}),
        json!({"orientation": {"faces": [[0, 0, 0]], "body": "Nobody"}}),
        json!({"orientation": {"faces": {"faces": {"faces": []}}, "body": "Block"}}),
        json!({"orientation": {"faces": [[0, 0, 0]], "body": "Block", "angle": "nope"}}),
        json!({"orientation": {"faces": [[0, 0, 0]], "body": "Block", "angle": "361 deg"}}),
        json!({"orientation": {"faces": [[0, 0, 0]], "body": "Block", "angle": [1]}}),
        // Off the block's faces, and past the faces it does have.
        json!({"orientation": {"faces": [[0, 0, 50]], "body": "Block"}}),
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

/// #38472: a sketch path that closes with sharp corners gives the same body from every first curve
/// for a profile standing on a corner. A rhombus of sides 50 whose corners turn by angles with
/// cosines 0.6 and -0.6, so the tangents of half the turns, 1/2 and 2, add up to S = 5 over the
/// four corners. At its corner (50, 0), 3 high:
/// - 5 wide in the plane of the side p1 that leaves, outside: 5 x 0.8 = 4 from p0, the side it is
///   drawn across, so V = 3 (200 x 4 + 5 x 4^2) = 2640;
/// - 4 wide square to p1, inside: V = 3 (200 x 4 - 5 x 4^2) = 2160. Taken as if drawn across p0 it
///   was 4 x 0.6 = 2.4 wide, 3 (480 - 28.8) = 1353.6.
#[test]
fn a_sweep_round_a_closed_path_from_a_corner_is_one_body_from_any_first_curve() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let corners = [[0, 0], [50, 0], [80, 40], [30, 40]];
    for i in 0..4 {
        run(&mut s, "sketch.line", json!({"points": [corners[i], corners[(i + 1) % 4]], "infer": false, "ids": [format!("p{i}")]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    for (name, x_dir, from, to) in [("Beside", [0.6, 0.8, 0.0], -5, 0), ("Square", [-0.8, 0.6, 0.0], 0, 4)] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [50, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, 1]}, "name": name}));
        run(&mut s, "sketch.line", json!({"points": [[from, 0], [to, 0], [to, 3], [from, 3]], "closed": true, "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
    }
    for k in 0..4 {
        let path: Vec<String> = (0..4).map(|i| format!("p{}", (k + i) % 4)).collect();
        for (sketch, want) in [("Beside", 2640.0), ("Square", 2160.0)] {
            let body = format!("{sketch}{k}");
            run(&mut s, "solid.sweep", json!({"sketch": sketch, "path_sketch": "Path", "path": path, "operation": "new", "body_name": body}));
            let volume = measure(&s, &body).volume;
            assert!((volume - want).abs() < want * 1e-6, "{sketch} from p{k}: {volume} vs {want}");
        }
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

/// A plate 80 x 50 x 8 with its top at z = 8, and `Prof` on its end face x = -40: `w` wide from the
/// corner y = -25 and as high as the plate, less a 3 x 3 notch at that corner's top. The sweep of
/// it round the plate's four top edges, `S`.
fn notched_end_face_round_a_plate(w: f64) -> Result<Session, String> {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-40, -25, 0], "length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-40, 0, 0], "x_dir": [0, -1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    let points = json!([[25, 5], [25, 0], [25.0 - w, 0], [25.0 - w, 8], [22, 8], [22, 5]]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let edges = json!([[0, -25, 8], [40, 0, 8], [0, 25, 8], [-40, 0, 8]]);
    s.execute("solid.sweep", &json!({"sketch": "Prof", "path_body": "Plate", "path_edges": edges, "operation": "new", "body_name": "S"}))
        .map_err(|e| e.to_string())?;
    Ok(s)
}

/// #38042: a profile on a plate's end face, swept round the plate's top edges, whose nearest point
/// of the path is on the end's own edge, in the profile's plane. It is swept from the corner it
/// stands at. The body is the plate's rim `w` wide, less a 3 x 3 groove round its outer top edge:
/// `8 (80 50 - (80 - 2 w) (50 - 2 w)) - 3 (80 50 - 74 44)`, which is 20352 - 2232 = 18120 for
/// w = 12 and 9600 - 2232 = 7368 for w = 5.
#[test]
fn a_notched_end_face_sweeps_round_the_plates_top_edges() {
    for (w, want) in [(12.0, 18120.0), (5.0, 7368.0)] {
        let s = notched_end_face_round_a_plate(w).unwrap();
        let m = measure(&s, "S");
        assert!((m.volume - want).abs() < want * 1e-6, "w = {w}: {} vs {want}", m.volume);
        for (got, want) in [(m.bbox.min.x, -40.0), (m.bbox.max.x, 40.0), (m.bbox.min.y, -25.0), (m.bbox.max.y, 25.0)] {
            assert!((got - want).abs() < 1e-3, "w = {w}: {:?}", m.bbox);
        }
    }
}

/// #38042: 30 wide, the same profile reaches past the middle of the 50 mm end: a right angle's
/// mitre takes its 30 mm along each side, so an end between two needs 60 mm. Refused in words that
/// name the profile and the corners, not with a status number.
#[test]
fn a_notched_end_face_past_the_middle_of_the_plate_is_refused_in_words() {
    let e = notched_end_face_round_a_plate(30.0).err().expect("refused");
    assert!(e.contains("the profile reaches too far inside the path's corners at"), "{e}");
    assert!(e.contains("(-40, -25, 8)") && e.contains("50 mm long") && e.contains("needs 60 mm"), "{e}");
    assert!(!e.contains("status"), "{e}");
}

/// #38042: a plate with a slanted right side, its outline the path (`e0`…`e3`, `e0` the front),
/// and a 10 x 5 profile in the front's plane, outside the 116.57 degree corner at (60, 0). The
/// path is given from each curve in turn. The body is 5 high on the outline grown by
/// d = 10 sin 116.57 = 4 sqrt 5, less the outline: with the outline's length P and the tangents of
/// half the four turns adding to 2 + sqrt 5, V = 5 (d P + d^2 (2 + sqrt 5)). For 40 deep,
/// P = 180 + 20 sqrt 5 and V = 2800 + 4000 sqrt 5; for 30 deep, P = 165 + 15 sqrt 5 and
/// V = 2300 + 3700 sqrt 5.
#[test]
fn a_profile_outside_a_wide_corner_sweeps_alike_from_every_curve_of_the_path() {
    let root5 = 2.236_067_977_499_79;
    for (deep, right, want) in [(40, 80, 2800.0 + 4000.0 * root5), (30, 75, 2300.0 + 3700.0 * root5)] {
        for first in 0..4 {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pl"}));
            let points = json!([[0, 0], [60, 0], [right, deep], [0, deep]]);
            run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": ["e0", "e1", "e2", "e3"]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 8], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
            run(&mut s, "sketch.line", json!({"points": [[60, 0], [70, 0], [70, 5], [60, 5]], "closed": true, "infer": false}));
            run(&mut s, "sketch.finish", json!({}));
            let mut path = ["e0", "e1", "e2", "e3"];
            path.rotate_left(first);
            run(&mut s, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "Pl", "path": path, "operation": "new", "body_name": "S"}));
            let m = measure(&s, "S");
            assert!((m.volume - want).abs() < want * 1e-6, "{deep} deep from e{first}: {} vs {want}", m.volume);
            assert!((m.bbox.min.y + 4.0 * root5).abs() < 1e-3, "{deep} deep from e{first}: {:?}", m.bbox);
        }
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

/// `W`: a wavy fit spline on XZ (#38626's) moved along the path `P` on XY, the line `way` from
/// `from` to `to` and, with `on`, a second line from there to that point.
fn wavy_wall(from: [f64; 2], to: [f64; 2], on: Option<[f64; 2]>) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "P"}));
    run(&mut s, "sketch.line", json!({"points": [from, to], "ids": ["way"]}));
    if let Some(on) = on {
        run(&mut s, "sketch.line", json!({"points": ["way.end", on], "ids": ["on"]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-3.0, 0.763], [-1.5, -0.044], [0.0, -2.476], [1.5, 2.031], [3.0, -0.849]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = if on.is_some() { json!(["way", "on"]) } else { json!(["way"]) };
    run(
        &mut s,
        "surface.sweep",
        json!({"sketch": "S", "curves": ["s1"], "path_sketch": "P", "path": path, "orientation": "parallel", "body_name": "W"}),
    );
    s
}

/// #38626: a wavy fit spline swept along the second line of a path, half a degree off the
/// spline's plane, was refused: the check took a point of the wall's edge to the wall's next fold,
/// 0.0052 mm away. Such a sweep makes the wall one at 25 degrees makes, with the same face and
/// edge names, in the area worked out apart from the kernel (the line's length times the integral
/// of the spline's speed across it, for the natural cubic spline with chord-length knots). It is
/// the same after the design is saved and reopened.
#[test]
fn a_wavy_spline_sweeps_parallel_along_a_line_close_to_its_plane() {
    let mut names: Option<(Vec<String>, Vec<String>)> = None;
    // The path's line, from where to where, and the area.
    for (from, to, want) in [
        ([0.0, 0.0], [-19.37867310241765, 9.036423672539636], 239.219269),
        ([-2.4808, 20.2985], [-23.8619, 20.5033], 228.352440),
        ([0.0, 0.0], [-21.300635034597704, 1.863564091430427], 228.920845),
        ([0.0, 0.0], [-21.173911845832258, 2.9757992447281194], 229.750703),
        ([0.0, 0.0], [-20.914751998890235, 4.4455677730653305], 231.335921),
    ] {
        let mut s = wavy_wall(from, to, None);
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for s in [&mut s, &mut reopened] {
            let area = measure(s, "W").area;
            assert!((area - want).abs() < 1e-5, "to {to:?}: {area} vs {want}");
            let edges = run(s, "model.edges", json!({"body": "W"}));
            let mut edges: Vec<String> = edges["edges"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect();
            edges.sort();
            let got = (face_names(s, "W"), edges);
            assert_eq!((got.0.len(), got.1.len()), (1, 4), "{got:?}");
            assert_eq!(names.get_or_insert_with(|| got.clone()), &got, "to {to:?}");
        }
    }
}

/// #38626: what comes after takes such a wall too, 5 and 12 degrees off the spline's plane. A
/// second line of the path makes a second wall (the areas are each line's length times the
/// integral of the spline's speed across it); a flat sheet, 5 mm along the plane's x, is stitched
/// to it; written to STEP it comes back whole; and it is thickened by 0.0001 mm.
#[test]
fn a_shallow_wavy_wall_is_taken_by_what_comes_after() {
    for (to, both) in [([-21.300635034597704, 1.863564091430427], 602.800562), ([-20.914751998890235, 4.4455677730653305], 574.439311)] {
        let s = wavy_wall([0.0, 0.0], to, Some([-30.0, 30.0]));
        let area = measure(&s, "W").area;
        assert!((area - both).abs() < 1e-4, "to {to:?}, two lines: {area} vs {both}");

        let mut s = wavy_wall([0.0, 0.0], to, None);
        let alone = measure(&s, "W").area;
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S2"}));
        run(&mut s, "sketch.line", json!({"points": [[3.0, -0.849], [8, -0.849]], "ids": ["flat"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "surface.sweep",
            json!({"sketch": "S2", "curves": ["flat"], "path_sketch": "P", "path": ["way"], "orientation": "parallel", "body_name": "N"}),
        );
        run(&mut s, "surface.stitch", json!({"bodies": ["W", "N"]}));
        let area = measure(&s, "W").area;
        assert!((area - alone - 5.0 * to[1]).abs() < 1e-5, "to {to:?}, stitched: {area}, {alone} alone");

        let mut s = wavy_wall([0.0, 0.0], to, None);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wall.step");
        run(&mut s, "file.export", json!({"path": path.to_str().unwrap()}));
        let mut back = crate::session();
        let read = run(&mut back, "file.insert_step", json!({"path": path.to_str().unwrap()}));
        assert_eq!(read["warnings"], json!([]), "to {to:?}");
        let area = measure(&back, read["created_bodies"][0].as_str().unwrap()).area;
        assert!((area - alone).abs() < 1e-5, "to {to:?}, read back: {area}, {alone} written");

        run(&mut s, "surface.thicken", json!({"bodies": ["W"], "thickness": 0.0001, "body_name": "T"}));
        let volume = measure(&s, "T").volume;
        assert!((volume / (alone * 0.0001) - 1.0).abs() < 1e-2, "to {to:?}, thickened: {volume}");
    }
}

/// A plate outline 50.18 x 40.81 with a sharp corner at the origin and rounds of radius 6.29 at the
/// other three, and the profile `points` on the front side's plane, swept round it.
fn round_a_plate_with_three_rounds(plane: &Value, points: &Value) -> Result<Session, String> {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
    let line = |a: [f64; 2], b: [f64; 2], id: &str| ("sketch.line", json!({"points": [a, b], "ids": [id], "infer": false}));
    let arc = |a: [f64; 2], through: [f64; 2], b: [f64; 2], id: &str| {
        ("sketch.arc.three_point", json!({"start": a, "through": through, "end": b, "id": id}))
    };
    for (command, params) in [
        line([0.0, 0.0], [43.89, 0.0], "p0"),
        arc([43.89, 0.0], [48.337_701_654, 1.842_298_346], [50.18, 6.29], "p1"),
        line([50.18, 6.29], [50.18, 34.52], "p2"),
        arc([50.18, 34.52], [48.337_701_654, 38.967_701_654], [43.89, 40.81], "p3"),
        line([43.89, 40.81], [6.29, 40.81], "p4"),
        arc([6.29, 40.81], [1.842_298_346, 38.967_701_654], [0.0, 34.52], "p5"),
        line([0.0, 34.52], [0.0, 0.0], "p6"),
    ] {
        run(&mut s, command, params);
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": plane, "name": "Prof"}));
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let path = ["p0", "p1", "p2", "p3", "p4", "p5", "p6"];
    s.execute("solid.sweep", &json!({"sketch": "Prof", "path_sketch": "Path", "path": path, "operation": "new", "body_name": "S"}))
        .map_err(|e| e.to_string())?;
    Ok(s)
}

/// A plate `x` by `y` with a sharp corner at the origin and the other three rounded by `r`, going
/// round from the end of the front side, swept round by a box `w` wide (outside the plate where
/// negative) and `h` high, drawn at the sharp corner on the plane of the front side. The volume.
fn round_a_plate_from_its_corner([x, y]: [f64; 2], r: [f64; 3], w: f64, h: f64) -> Result<f64, String> {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    let q = 1.0 - FRAC_1_SQRT_2;
    let line = |s: &mut Session, id: &str, a: [f64; 2], b: [f64; 2]| {
        run(s, "sketch.line", json!({"points": [a, b], "ids": [id], "infer": false}));
    };
    let arc = |s: &mut Session, id: &str, a: [f64; 2], through: [f64; 2], b: [f64; 2]| {
        run(s, "sketch.arc.three_point", json!({"start": a, "through": through, "end": b, "id": id}));
    };
    let [a, b, c] = r;
    line(&mut s, "p0", [0.0, 0.0], [x - a, 0.0]);
    arc(&mut s, "p1", [x - a, 0.0], [x - q * a, q * a], [x, a]);
    line(&mut s, "p2", [x, a], [x, y - b]);
    arc(&mut s, "p3", [x, y - b], [x - q * b, y - q * b], [x - b, y]);
    line(&mut s, "p4", [x - b, y], [c, y]);
    arc(&mut s, "p5", [c, y], [q * c, y - q * c], [0.0, y - c]);
    line(&mut s, "p6", [0.0, y - c], [0.0, 0.0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [w, 0], [w, h], [0, h]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));
    let path = ["p0", "p1", "p2", "p3", "p4", "p5", "p6"];
    s.execute("solid.sweep", &json!({"sketch": "Prof", "path_sketch": "Path", "path": path, "operation": "new", "body_name": "S"}))
        .map_err(|e| e.to_string())?;
    Ok(measure(&s, "S").volume)
}

/// The mitre at the corner cuts nothing else away where a side beside it is short: the first
/// plate has 4 mm of straight side there, and a body 16.16 mm3 too small came out. `s` inside the plate the path
/// is `P - s (3 pi / 2 + 2)` long. On a plate hardly thicker than two profiles the far side passes
/// close by the corner: there the sweep may be refused, but never comes out wrong.
#[test]
fn a_mitre_beside_a_short_side_cuts_nothing_else() {
    for (size, r, w, h, may_refuse) in [
        ([70.0, 60.0], [8.0, 4.0, 56.0], 3.9_f64, 3.2, false),
        ([70.0, 60.0], [8.0, 4.0, 52.0], -15.0, 3.0, false),
        ([70.0, 60.0], [8.0, 4.0, 59.0], -15.0, 3.0, false),
        ([70.0, 4.5], [2.1, 2.1, 2.1], 2.0, 3.0, false),
        ([70.0, 4.3], [2.1, 2.1, 2.1], 2.0, 3.0, true),
    ] {
        let round = 2.0 * (size[0] + size[1]) - (2.0 - 0.5 * PI) * (r[0] + r[1] + r[2]);
        let want = h * (round * w.abs() - 0.5 * w * w.abs() * (1.5 * PI + 2.0));
        match round_a_plate_from_its_corner(size, r, w, h) {
            Ok(got) => assert!((got - want).abs() < want * 1e-6, "{size:?} {w}: {got} vs {want}"),
            Err(e) => assert!(may_refuse, "{size:?} {w}: {e}"),
        }
    }
}

/// A profile at the sharp corner, wider than the path's rounds: it built a body of 5129.47 mm3
/// where the same profile drawn across the front side gives 4761.53. It is refused, as before the
/// sweep could begin at the corner.
#[test]
fn a_profile_at_a_corner_wider_than_the_paths_rounds_is_refused() {
    let front = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let wide = json!([[0, 1], [0, 0], [14.284, 0], [14.284, 4.64], [6.428, 4.64], [5.714, 1]]);
    let got = round_a_plate_with_three_rounds(&front, &wide).map(|s| measure(&s, "S").volume);
    assert!(got.is_err(), "{got:?}");
}

/// A profile narrower than the rounds still sweeps from the corner, the path's only one, and is
/// mitred there, into the body the one drawn
/// across the front side gives. `s` inside the outline the path is `P - s (3 pi / 2 + 2)` long:
/// each round loses a quarter turn's, the sharp corner 2 s. The profile is 1 high to s = 2, rises to
/// 4 at 3 and ends at 6: area 16.5, first moment 2 + 6.5 + 54 = 62.5.
#[test]
fn a_profile_at_a_corner_narrower_than_the_paths_rounds_sweeps() {
    let long = 2.0 * (50.18 + 40.81) - 3.0 * (2.0 - PI / 2.0) * 6.29;
    let want = 16.5 * long - 62.5 * (1.5 * PI + 2.0);
    let narrow = json!([[0, 1], [0, 0], [6, 0], [6, 4], [3, 4], [2, 1]]);
    for plane in [
        json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}),
        json!({"origin": [21.945, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}),
    ] {
        let s = round_a_plate_with_three_rounds(&plane, &narrow).unwrap();
        let got = measure(&s, "S").volume;
        assert!((got - want).abs() < want * 1e-6, "{plane}: {got} vs {want}");
    }
}

/// #40044: sweeping a wide rectangle round a closed path with three round corners and one sharp
/// corner builds the full solid (32,401.57 mm³), not a notched one (29,725.42 mm³).
#[test]
fn sweep_round_closed_path_with_round_and_sharp_corners_keeps_full_volume() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [66.21, 0]], "ids": ["p0"], "infer": false}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [66.21, 0], "through": [71.54158513, 2.20841487], "end": [73.75, 7.54], "id": "p1"}));
    run(&mut s, "sketch.line", json!({"points": [[73.75, 7.54], [73.75, 59.69]], "ids": ["p2"], "infer": false}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [73.75, 59.69], "through": [71.54158513, 65.02158513], "end": [66.21, 67.23], "id": "p3"}));
    run(&mut s, "sketch.line", json!({"points": [[66.21, 67.23], [7.54, 67.23]], "ids": ["p4"], "infer": false}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [7.54, 67.23], "through": [2.20841487, 65.02158513], "end": [0, 59.69], "id": "p5"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 59.69], [0, 0]], "ids": ["p6"], "infer": false}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "sketch.create", json!({"plane": {"origin": [33.105, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [33.279, 0], [33.279, 6.59], [0, 6.59]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));

    run(
        &mut s,
        "solid.sweep",
        json!({"sketch": "Prof", "path_sketch": "Path", "path": ["p0", "p1", "p2", "p3", "p4", "p5", "p6"], "operation": "new", "body_name": "S"}),
    );
    let m = measure(&s, "S");
    let exact = ((73.75 * 67.23 - 3.0 * (1.0 - PI / 4.0) * 7.54 * 7.54) - (73.75 - 2.0 * 33.279) * (67.23 - 2.0 * 33.279)) * 6.59;
    assert!((m.volume - exact).abs() <= 1e-3, "got {} vs exact {exact}", m.volume);
}

/// #40044: a crooked path of a line and two tight arcs, the first of them between two sharp
/// corners, with a profile far wider than either arc. Every piece is cut on the planes that halve
/// its corners; the area those pieces cover together, added up in thin strips apart from the
/// kernel, times the height is 1019.19985 mm³.
#[test]
fn sweep_crooked_path_with_a_tight_arc_between_sharp_corners_builds() {
    let mut s = crate::session();
    let (p1, p2) = ([7.256082481621928, 0.0], [-0.9379431983842759, -4.170497724632993]);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], p1], "ids": ["p0"], "infer": false}));
    run(&mut s, "sketch.arc.three_point", json!({"start": p1, "through": [4.437546590108225, -4.597148793430828], "end": p2, "id": "p1"}));
    let (through, end) = ([-0.5607620291709718, 0.5817076998857371], [-4.62487456459602, 3.0734362827444954]);
    run(&mut s, "sketch.arc.three_point", json!({"start": p2, "through": through, "end": end, "id": "p2"}));
    run(&mut s, "sketch.finish", json!({}));

    let (v, h) = (-12.238156672114851, 4.335074135219329);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.line", json!({"points": [[v, 0], [0, 0], [0, h], [v, h]], "closed": true, "infer": false}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "Path", "path": ["p0", "p1", "p2"], "operation": "new", "body_name": "S"}));
    let m = measure(&s, "S");
    assert!((m.volume - 1019.19985).abs() <= 1e-3, "got {}", m.volume);
}

/// #40044: a profile far wider than the bends of a crooked path can leave nothing of the stretch
/// between two of its corners. The refusal says so and names the corner; the same profile a
/// quarter as large across builds, each piece cut on the planes that halve its corners (their
/// area together, added up in thin strips apart from the kernel, times the height).
#[test]
fn sweep_profile_too_wide_between_two_corners_names_the_corner() {
    let sweep = |s: &mut Session, share: f64| {
        let (p1, p2) = ([22.118202724956767, 0.0], [4.90898142423535, -29.80724565154607]);
        let (p3, p4) = ([6.622454209768548, -33.1444008239338], [10.265709694698524, -30.861628889850916]);
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Path"}));
        run(s, "sketch.line", json!({"points": [[0, 0], p1], "ids": ["p0"], "infer": false}));
        run(s, "sketch.line", json!({"points": [p1, p2], "ids": ["p1"], "infer": false}));
        run(s, "sketch.arc.three_point", json!({"start": p2, "through": [4.856388257621198, -31.942721350830965], "end": p3, "id": "p2"}));
        run(s, "sketch.arc.three_point", json!({"start": p3, "through": [7.883853647338363, -31.108902390312394], "end": p4, "id": "p3"}));
        run(s, "sketch.finish", json!({}));
        let (v0, v1, h) = (1.6241788927652672 * share, 10.92135165819702 * share, 1.6316259849062709);
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
        run(s, "sketch.line", json!({"points": [[v0, 0], [v1, 0], [v1, h], [v0, h]], "closed": true, "infer": false}));
        run(s, "sketch.finish", json!({}));
        let params = json!({"sketch": "Prof", "path_sketch": "Path", "path": ["p0", "p1", "p2", "p3"], "operation": "new", "body_name": "S"});
        s.execute("solid.sweep", &params)
    };
    let said = sweep(&mut crate::session(), 1.0).unwrap_err().to_string();
    assert!(said.contains("too wide for the path at its corner at (6.622454, -33.144401, 0) mm"), "{said}");
    assert!(!said.contains("SMLib") && !said.contains("mitre"), "{said}");

    let mut s = crate::session();
    sweep(&mut s, 0.25).unwrap();
    let m = measure(&s, "S");
    assert!((m.volume - 250.31102).abs() <= 1e-3, "got {}", m.volume);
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

/// A drum `Drum` of radius `r` (a parameter, 10) from z = 0 to 40, one turn of a helix of pitch 10
/// on it from (10, 0, 10), its sketch `Helix`, and a line `l0` in the sketch `Lip` pointing 1 mm
/// straight out of the drum there. The helix's curve id.
fn drum_with_helix(s: &mut Session) -> String {
    run(s, "parameters.add", json!({"name": "r", "expression": "10"}));
    run(s, "solid.cylinder", json!({"radius": "r", "height": 40, "body_name": "Drum"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Helix"}));
    let made = run(
        s,
        "sketch.helix",
        json!({"face": [10, 0, 20], "input": "turns_and_pitch", "turns": 1, "pitch": 10, "start": {"point": [10, 0, 10]}, "end": {"angle": 0}}),
    );
    run(s, "sketch.finish", json!({}));
    // The XZ sketch's y runs down world Z.
    run(s, "sketch.create", json!({"plane": "XZ", "name": "Lip"}));
    run(s, "sketch.line", json!({"points": [[10, -10], [11, -10]], "ids": ["l0"]}));
    run(s, "sketch.finish", json!({}));
    made["wires"][0].as_str().unwrap().to_string()
}

/// `surface.sweep` of the lip along the helix, square to the drum; `with` goes into the
/// orientation and `extra` beside it.
fn lip(s: &mut Session, wire: &str, body: &str, with: Value, extra: Value) -> Result<Value, String> {
    let mut on = json!({"faces": [[-10, 0, 15]], "body": "Drum"});
    on.as_object_mut().unwrap().extend(with.as_object().unwrap().clone());
    let mut p = json!({"sketch": "Lip", "curves": ["l0"], "path_sketch": "Helix", "path": [wire], "orientation": on, "body_name": body});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("surface.sweep", &p).map_err(|e| e.to_string())
}

/// The two long edges of a lip, the nearer the drum's axis first: their lengths and points.
fn long_edges(s: &Session, body: &str) -> [(f64, Vec<cad_values::Vec3>); 2] {
    let edges = s.world_state().unwrap().body(body).unwrap().body.edges(1e-4).unwrap();
    let mut long: Vec<_> = edges.into_iter().filter(|e| e.length > 10.0).map(|e| (e.length, e.points)).collect();
    long.sort_by(|a, b| a.0.total_cmp(&b.0));
    long.try_into().unwrap_or_else(|e: Vec<_>| panic!("{} long edges", e.len()))
}

/// How far round the drum `p` is from where the helix starts, as the height the helix climbs there.
fn climbed(p: cad_values::Vec3) -> f64 {
    let turn = p.y.det_atan2(p.x) / (2.0 * PI);
    // The first and the last point are both at 0: which is meant, their height says.
    10.0 * if turn < -1e-3 || (turn.abs() <= 1e-3 && p.z > 15.0) { turn + 1.0 } else { turn }
}

/// #40204: a 1 mm line pointing straight out of a 20 mm drum, swept along one helix turn of pitch
/// 10 on it. The helix is √((2π·10)² + 10²) = 63.623 long, the outer edge √((2π·11)² + 10²) =
/// 69.835, and the strip between them, 2π ∫ √(r² + (10/2π)²) dr from 10 to 11, holds 66.728 mm².
/// Standing on the drum's normal, each point of the outer edge is 11 from the axis and at the
/// height the helix has under it.
#[test]
fn a_lip_square_to_a_drum_stands_on_it_along_a_helix() {
    let mut s = crate::session();
    let wire = drum_with_helix(&mut s);
    lip(&mut s, &wire, "Strip", json!({}), json!({})).unwrap();
    let check = |s: &Session| {
        let area = measure(s, "Strip").area;
        assert!((area - 66.728).abs() < 0.01, "area {area}");
        let [(inner, _), (outer, points)] = long_edges(s, "Strip");
        assert!((inner - 63.623).abs() < 0.01 && (outer - 69.835).abs() < 0.01, "edges {inner} and {outer}");
        assert!(points.len() > 20);
        for p in points {
            assert!((p.x.det_hypot(p.y) - 11.0).abs() < 1e-3, "{p:?} is not 11 from the axis");
            assert!((p.z - 10.0 - climbed(p)).abs() < 1e-3, "{p:?} is not over the helix");
        }
    };
    check(&s);
    // The face is saved by its name, and the design gives the same strip when it is opened again.
    let f = s.doc.features.last().unwrap();
    assert!(f.face_names.len() == 1 && !f.face_names[0].is_empty(), "{:?}", f.face_names);
    check(&crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    // Without the faces the profile rolls about the helix: this is what the choice is for.
    run(&mut s, "surface.sweep", json!({"sketch": "Lip", "curves": ["l0"], "path_sketch": "Helix", "path": [wire], "body_name": "Rolled"}));
    let [_, (_, points)] = long_edges(&s, "Rolled");
    assert!(points.iter().any(|p| (p.x.det_hypot(p.y) - 11.0).abs() > 0.05), "a plain sweep does not stand on the drum");
}

/// The angle to the faces turns the profile about the path's start, right hand about the path, and
/// is kept: by 30 deg, the lip's end is n·cos 30° + (t × n)·sin 30° from the helix, with the
/// helix's direction t = (0, 62.832, 10) / 63.623 and the normal n = X at its start. That is
/// (10.86603, 0.07859, −0.49379) there, so 10.86631 from the axis and 0.50530 under the helix at
/// its angle about the axis (0.49379 and the 0.01151 the helix climbs in 0.00723 rad) all along.
#[test]
fn an_angle_to_the_faces_is_kept_along_the_path() {
    let mut s = crate::session();
    let wire = drum_with_helix(&mut s);
    lip(&mut s, &wire, "Leaning", json!({"angle": "30 deg"}), json!({})).unwrap();
    let [_, (_, points)] = long_edges(&s, "Leaning");
    assert!(points.len() > 20);
    for p in points {
        assert!((p.x.det_hypot(p.y) - 10.866_31).abs() < 1e-3, "{p:?}");
        // The end of the edge is past a whole turn by the same 0.00723 rad.
        let turn = p.y.det_atan2(p.x) / (2.0 * PI);
        let under = p.z + 0.505_30 - 10.0 - 10.0 * turn;
        assert!((under - 10.0 * (under / 10.0).round()).abs() < 1e-3, "{p:?} is {under} off");
    }
}

/// Twist and end scale run on top of the faces' normal: turned by 180 deg and at half size at the
/// end, the lip starts 1 mm outside the drum and ends 0.5 mm inside it.
#[test]
fn twist_and_scale_work_square_to_faces() {
    let mut s = crate::session();
    let wire = drum_with_helix(&mut s);
    lip(&mut s, &wire, "Turned", json!({}), json!({"twist": "180 deg", "scale": 0.5})).unwrap();
    let body = &s.world_state().unwrap().body("Turned").unwrap().body.clone();
    let ends: Vec<_> = body.edges(1e-4).unwrap().into_iter().filter(|e| e.length < 2.0).collect();
    assert_eq!(ends.len(), 2, "the profile at the start and at the end");
    for e in ends {
        let far = e.points.iter().map(|p| (p.x.det_hypot(p.y) - 10.0, p.z)).max_by(|a, b| a.0.abs().total_cmp(&b.0.abs())).unwrap();
        let (want, z) = if far.1 < 15.0 { (1.0, 10.0) } else { (-0.5, 20.0) };
        assert!((far.0 - want).abs() < 1e-3 && (far.1 - z).abs() < 1e-3, "{far:?}, want {want} at {z}");
    }
}

/// The picked face is found again by its name when the drum grows: the helix and the lip's
/// normal follow it to radius 12, while the lip is drawn from 10 to 11, so 2 to 1 mm inside.
#[test]
fn the_faces_of_a_sweep_follow_an_edit_before_it() {
    let mut s = crate::session();
    let wire = drum_with_helix(&mut s);
    lip(&mut s, &wire, "Strip", json!({}), json!({})).unwrap();
    let id = s.doc.features.last().unwrap().id;
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "12"}));
    assert_eq!(s.model.result(id).unwrap().error, None);
    let [(_, inner), (_, outer)] = long_edges(&s, "Strip");
    for (points, r) in [(inner, 10.0), (outer, 11.0)] {
        assert!(points.iter().all(|p| (p.x.det_hypot(p.y) - r).abs() < 1e-3), "not {r} from the axis");
    }
}

/// A new angle sends the faces again, at the points they were picked at: grown to radius 12 the drum
/// has no face there, and the lip keeps the name it found its face by. A face picked anew, or the
/// same place on another body, is named again.
#[test]
fn a_new_angle_to_the_faces_keeps_the_faces_an_earlier_change_moved() {
    let mut s = crate::session();
    let wire = drum_with_helix(&mut s);
    // The drum's twin, which has the same face at the picked point.
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Twin"}));
    lip(&mut s, &wire, "Strip", json!({}), json!({})).unwrap();
    let id = s.doc.features.last().unwrap().id;
    let names = |s: &Session| s.doc.feature(id).unwrap().face_names.clone();
    let named = names(&s);
    assert!(named.len() == 1 && !named[0].is_empty(), "{named:?}");
    let turn = |s: &mut Session, body: &str, at: Value, angle: &str| {
        run(s, "timeline.edit", json!({"feature": id, "set": {"orientation": {"faces": {"faces": [at], "body": body, "angle": angle}}}}));
        assert_eq!(s.model.result(id).unwrap().error, None, "{angle}");
    };
    turn(&mut s, "Twin", json!([-10, 0, 15]), "10 deg");
    let twins = names(&s);
    assert!(twins.len() == 1 && !twins[0].is_empty() && twins != named, "another body: {twins:?}");
    turn(&mut s, "Drum", json!([-10, 0, 15]), "20 deg");
    assert_eq!(names(&s), named);

    run(&mut s, "parameters.change", json!({"name": "r", "expression": "12"}));
    assert_eq!(s.model.result(id).unwrap().error, None);
    turn(&mut s, "Drum", json!([-10, 0, 15]), "30 deg");
    assert_eq!(names(&s), named, "the angle alone was changed");
    // Leaning 30 deg from the normal, it is no longer on the radius: the angle was taken.
    let [_, (_, points)] = long_edges(&s, "Strip");
    assert!(points.iter().all(|p| (p.x.det_hypot(p.y) - 11.0).abs() > 1e-3));
    turn(&mut s, "Drum", json!([-12, 0, 15]), "30 deg");
    assert_eq!(names(&s), named, "the same face at a point it has now");
}

/// A block 40 × 40 with its top at z = 0, a bar's 2 × 1 section `Bar` standing on it at the start
/// of an arc `arc` of radius 10 about the origin, and a line `out` that leaves the block at x = 20
/// (sketch `Paths`).
fn block_with_paths() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Paths"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10], "id": "arc"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -30]], "ids": ["out"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Bar"}));
    run(&mut s, "sketch.line", json!({"points": [[9, 0], [11, 0], [11, -1], [9, -1]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// On a flat face the choice is a fixed direction along its normal: the same quarter ring of a 2 × 1
/// section on radius 10, π/2 · 10 · 2 mm³, with the same faces and edges.
#[test]
fn square_to_a_flat_face_is_a_direction_along_its_normal() {
    let mut s = block_with_paths();
    let mut bar = |body: &str, o: Value| {
        let p = json!({"sketch": "Bar", "path_sketch": "Paths", "path": ["arc"], "operation": "new", "body_name": body, "orientation": o});
        run(&mut s, "solid.sweep", p);
        let b = s.world_state().unwrap().body(body).unwrap().body.clone();
        (solidcraft_kernel::measure(&b).unwrap(), b.faces(1e-3).unwrap(), b.edges(1e-3).unwrap())
    };
    let (m, faces, edges) = bar("Square", json!({"faces": [[15, 15, 0]], "body": "Block"}));
    let (d, d_faces, d_edges) = bar("Directed", json!([0, 0, 1]));
    assert!((m.volume - 10.0 * PI).abs() < 1e-3, "{}", m.volume);
    assert_eq!((m.volume, m.area, m.bbox), (d.volume, d.area, d.bbox));
    assert_eq!(faces.iter().map(|f| (f.area, f.centroid)).collect::<Vec<_>>(), d_faces.iter().map(|f| (f.area, f.centroid)).collect::<Vec<_>>());
    assert_eq!(edges.iter().map(|e| &e.points).collect::<Vec<_>>(), d_edges.iter().map(|e| &e.points).collect::<Vec<_>>());
}

/// A path that leaves the faces is refused with the place furthest off and how far that is, and one
/// beside them as well: nothing is swept on with the last normal.
#[test]
fn a_path_off_the_faces_is_refused_with_the_place() {
    let mut s = block_with_paths();
    let before = s.doc.features.len();
    let along = |s: &mut Session, path: &str, face: Value| {
        let p =
            json!({"sketch": "Bar", "path_sketch": "Paths", "path": [path], "operation": "new", "orientation": {"faces": [face], "body": "Block"}});
        s.execute("solid.sweep", &p).unwrap_err().to_string()
    };
    // The line runs to (10, −30, 0), 10 mm past the block's side at y = −20.
    let left = along(&mut s, "out", json!([15, 15, 0]));
    assert!(left.contains("(10.000, -30.000, 0.000)") && left.contains("10.000 mm") && left.contains("leaves the picked faces"), "{left}");
    // The bottom is 10 mm under the whole arc.
    let beside = along(&mut s, "arc", json!([15, 15, -10]));
    assert!(beside.contains("10.000 mm from them"), "{beside}");
    assert_eq!(s.doc.features.len(), before);
}

/// #43932: a helical coil whose profile is drawn at the path's start (even with many short
/// segments clustered at the top of the profile) must start at the profile's own plane, not one
/// turn lower.
#[test]
fn sweep_coil_with_short_top_segments_starts_at_profile_start() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 12.192, "height": 38.335, "operation": "new"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(
        &mut s,
        "sketch.helix",
        json!({"face": [12.192, 0, 19.1675], "input": "turns_and_pitch", "turns": 3.5, "pitch": 6.97, "start": {"point": [12.192, 0, 6.97]}}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [12.692, 0, 6.97], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(
        &mut s,
        "sketch.line",
        json!({
            "points": [[0, 0], [0.898, 0], [0.898, 5.0634], [0.88004, 5.17592], [0.82616, 5.28844], [0.73636, 5.40096], [0.61064, 5.51348], [0.449, 5.626], [0, 5.626]],
            "closed": true
        }),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Profile", "path_sketch": "Path", "path": ["w1"], "operation": "new", "body_name": "Coil"}));
    let m = measure(&s, "Coil");
    assert!((m.volume - 1301.313).abs() <= 0.1, "got volume {}", m.volume);
    assert!(m.bbox.min.z >= 6.97 - 0.05, "coil started too low: {:?}", m.bbox);
}

/// #14313: the wall 9 × 60 × 40 with a pocket 34 up from Z = 0, one side of it a cubic
/// curve with its second control point at `[x, y]`, and a path `Up` 6 long from the pocket's roof to the wall's top.
fn pocketed_wall([x, y]: [f64; 2]) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 9, "width": 60, "height": 40, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Pocket"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[2.25, -30], [x, y], [9, -18], [9, -12]]}));
    run(&mut s, "sketch.line", json!({"points": [[9, -12], [9, -30], [2.25, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "distance": 34, "operation": "cut", "targets": ["Wall"]}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [9, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Up"}));
    run(&mut s, "sketch.line", json!({"points": [[-12, 34], [-12, 40]], "ids": ["up"]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The second control point as drawn, and the middle of the curve then, on the pocket's roof.
const SECOND: [f64; 2] = [4.5, -24.0];
const ON_CURVE: [f64; 3] = [6.46875, -21.0, 34.0];

/// #14313: a body's edge picked as the profile of a surface sweep gives the sheet that the same
/// edge projected into a sketch gives, and the sheet follows the edge when the pocket's curve is
/// drawn differently. One Undo takes the sweep and its sketch away together.
#[test]
fn a_surface_sweep_takes_a_body_s_edge_as_its_profile_and_follows_it() {
    let mut s = pocketed_wall(SECOND);
    let before = s.doc.features.len();
    let along = json!({"path_sketch": "Up", "path": ["up"]});
    let sweep = |s: &mut Session, name: &str, profile: Value| {
        let mut p = along.clone();
        p.as_object_mut().unwrap().extend(profile.as_object().unwrap().clone());
        p["body_name"] = json!(name);
        run(s, "surface.sweep", p);
    };
    sweep(&mut s, "Sheet", json!({"profile_edges": [ON_CURVE], "profile_body": "Wall"}));
    assert_eq!(s.doc.features.len(), before + 2, "a sketch and the sweep");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), before, "one Undo takes both away");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.active_sketch.is_none(), "no sketch is left open");
    let st = s.world_state().unwrap();
    assert!(st.body("Sheet").unwrap().body.is_surface() && st.body("Sheet").unwrap().body.face_count() == 1);
    drop(st);
    // 6 times the length of the curve.
    let area = measure(&s, "Sheet").area;
    assert!((area - 116.213).abs() < 0.01, "{area}");

    // The same from a sketch the edge was projected into.
    run(&mut s, "sketch.create", json!({"plane": {"face": [3, 20, 40]}, "name": "Drawn", "project_edges": false}));
    let drawn = run(&mut s, "sketch.project", json!({"refs": [{"edge": ON_CURVE, "body": "Wall"}]}));
    run(&mut s, "sketch.finish", json!({}));
    sweep(&mut s, "Same", json!({"sketch": "Drawn", "curves": drawn["links"][0]["curves"], "path_sketch": "Up"}));
    let same = measure(&s, "Same").area;
    assert!((area - same).abs() < 1e-6, "{area} and {same}");

    // The sheet follows the edge.
    let mut moved = pocketed_wall(SECOND);
    sweep(&mut moved, "Sheet", json!({"profile_edges": [ON_CURVE]}));
    run(&mut moved, "sketch.edit", json!({"sketch": "Pocket"}));
    let points =
        moved.doc.find_feature("Pocket").map(|f| f.id).and_then(|id| moved.model.state().sketch(id).map(|k| k.sketch.points.clone())).unwrap();
    let second = points.iter().find(|p| (p.pos.x - SECOND[0]).abs() + (p.pos.y - SECOND[1]).abs() < 1e-9).unwrap().id.clone();
    run(&mut moved, "sketch.move_point", json!({"point": second, "to": [3.5, -22]}));
    run(&mut moved, "sketch.finish", json!({}));
    let followed = measure(&moved, "Sheet").area;
    let mut fresh = pocketed_wall([3.5, -22.0]);
    sweep(&mut fresh, "Sheet", json!({"profile_edges": [[6.09375, -20.25, 34]]}));
    let drawn_so = measure(&fresh, "Sheet").area;
    assert!((followed - area).abs() > 0.1, "the curve changed: {followed}");
    assert!((followed - drawn_so).abs() < 1e-6, "{followed}, and {drawn_so} when drawn so");
}

/// #14313: a straight edge between two flat faces takes the face the path leaves, not the one it
/// runs in; edges that lie round no one flat face are refused with what the profile takes, and so
/// is a pick beside every edge, a second profile, and a body named without edges. A refusal
/// leaves the design as it was.
#[test]
fn a_surface_sweep_s_edge_profile_lies_on_the_face_its_path_leaves() {
    let mut s = pocketed_wall(SECOND);
    let path = |more: Value| {
        let mut p = json!({"path_body": "Wall", "path_edges": [[0, -30, 3]]});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    // Up the wall's own upright edge, from the foot edge beside it: 40 × 60.
    run(&mut s, "surface.sweep", path(json!({"profile_edges": [[0, 10, 0]], "body_name": "Side"})));
    let side = measure(&s, "Side").area;
    assert!((side - 2400.0).abs() < 1e-6, "{side}");
    let count = s.doc.features.len();
    for (refused, says) in [
        (json!({"profile_edges": [[0, 10, 0], [9, 30, 20]], "profile_body": "Wall"}), "one flat face"),
        (json!({"profile_edges": [[0, 10, 0]]}), "more than one body"),
        (json!({"profile_edges": [[4, 10, 20]]}), "no body has an edge"),
        (json!({"profile_edges": []}), "`profile_edges`"),
        (json!({"profile_edges": [[0, 10, 0]], "sketch": "Pocket"}), "not both"),
        (json!({"profile_body": "Wall"}), "`profile_edges`"),
        (json!({"profile_edges": [[0, 10, 0]], "profile_body": "Nothing"}), "Nothing"),
    ] {
        let e = s.execute("surface.sweep", &path(refused.clone())).unwrap_err().to_string();
        assert!(e.contains(says), "{refused}: {e}");
        assert_eq!(s.doc.features.len(), count, "{refused} leaves nothing behind");
    }
    // Edit Feature can take other edges.
    let side = s.doc.features.last().unwrap().id;
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": side, "command": "surface.sweep", "params": path(json!({"profile_edges": [[4.5, -30, 40]], "path_edges": [[0, 0, 40]]}))}),
    );
    let top = measure(&s, "Side").area;
    assert!((top - 540.0).abs() < 1e-6, "{top}");
}

/// #14313: round a closed path, whose sketch curve has no ends, the profile lies on the face the path
/// leaves at the edge. The block's upright edge at (40, 0) goes round a circle that runs along x there,
/// and round one that runs along y: each time a tube of radius 20, 10 high. The edge is picked twice
/// and is one curve of the sketch.
#[test]
fn a_surface_sweep_s_edge_profile_lies_across_a_closed_path() {
    for (center, across) in [([40, 20], Vec3::X), ([60, 0], Vec3::Y)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
        run(&mut s, "sketch.circle.center", json!({"center": center, "radius": 20, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.sweep", json!({"profile_edges": [[40, 0, 3], [40, 0, 7]], "path_sketch": "Round", "path": ["c"], "body_name": "Tube"}));
        let area = measure(&s, "Tube").area;
        assert!((area - 400.0 * std::f64::consts::PI).abs() < 1e-3, "{center:?}: {area}");
        let made = s.doc.features[s.doc.features.len() - 2].id;
        let state = s.model.state();
        let sketch = state.sketch(made).unwrap();
        let normal = sketch.plane.normal();
        assert!(normal.dist(across) < 1e-9 || normal.dist(-across) < 1e-9, "{center:?}: {normal:?}");
        assert_eq!(sketch.sketch.curves.len(), 1, "one curve for two picks on one edge");
    }
}

/// #14313: the edge is picked where the body is shown, whichever component is active and whether or
/// not the part's move is captured: the wall's 60 long foot edge, swept up its 40 high upright one,
/// gives the wall's own side where the wall stands. So does its foot, swept up the same edge by
/// Sweep: that is the whole wall again.
#[test]
fn a_surface_sweep_takes_an_edge_of_a_moved_and_turned_part() {
    for active in ["Part", "root", "Other"] {
        for captured in [true, false] {
            let mut s = crate::session();
            run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 9, "width": 60, "height": 40, "body_name": "Wall"}));
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [37, -12, 5], "capture": captured}));
            let turn = json!({"occurrence": "Part:1", "axis": [1, 2, 3], "angle": "30 deg", "origin": [3, 4, 5], "capture": captured});
            run(&mut s, "occurrence.move", turn);
            run(&mut s, "component.activate", json!({"component": "root"}));
            if active == "Other" {
                run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
                run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [-20, 30, 7], "axis": [0, 0, 1], "angle": "45 deg"}));
            }
            if active != "root" {
                run(&mut s, "component.activate", json!({"component": active}));
            }
            let turn = solidcraft_kernel::affine::rotation([3.0, 4.0, 5.0], [1.0, 2.0, 3.0], 30f64.to_radians()).unwrap();
            // The wall's corners as shown: its side at its own x = 0 is the one the sheet lies on.
            let turned = |x: f64, y: f64, z: f64| solidcraft_doc::apply_point(&turn, Vec3::new(x + 37.0, y - 12.0, z + 5.0));
            let case = format!("{active} active, captured {captured}");
            run(
                &mut s,
                "surface.sweep",
                json!({"profile_edges": [turned(0.0, 25.0, 0.0)], "path_body": "Wall", "path_edges": [turned(0.0, 0.0, 15.0)], "body_name": "Side"}),
            );
            let area = measure(&s, "Side").area;
            assert!((area - 2400.0).abs() < 1e-6, "{case}: {area}");
            let world = s.world_state().unwrap();
            let shown = world.body("Side").unwrap().mesh();
            for corner in [turned(0.0, 0.0, 0.0), turned(0.0, 60.0, 0.0), turned(0.0, 0.0, 40.0), turned(0.0, 60.0, 40.0)] {
                let off = shown.positions.iter().map(|q| (*q - corner).len()).fold(f64::INFINITY, f64::min);
                assert!(off < 1e-6, "{case}: no corner of the sheet at {corner:?}, the nearest is {off} away");
            }
            drop(world);

            // The sheet lies on the wall's side now, so Sweep starts from the design without it.
            run(&mut s, "edit.undo", json!({}));
            let foot = json!({"face": turned(4.0, 25.0, 0.0), "path_body": "Wall", "path_edges": [turned(0.0, 0.0, 15.0)], "operation": "new", "body_name": "Again"});
            run(&mut s, "solid.sweep", foot);
            let volume = measure(&s, "Again").volume;
            assert!((volume - 21_600.0).abs() < 1e-6, "{case}: {volume}");
        }
    }
}
