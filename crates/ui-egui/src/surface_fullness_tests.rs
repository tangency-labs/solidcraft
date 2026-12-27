//! Fullness in the Patch and Boundary Surface windows: when the row shows, what it sends, and saved
//! features opened and closed.

use crate::dialogs::{Dialog, Kind, apply_commands, edge_sel, face_sel};
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, kernel::Continuity};
use solidcraft_values::Vec3;

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    // An edit is applied off the UI thread: give it the frames it takes.
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?} {:?} {:?}", h.app.preview.error, h.app.dialog.as_ref().map(|d| &d.error), h.app.session.log);
}

fn start(h: &mut Harness, command: &str) {
    h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
    h.frames(3);
}

fn edit(h: &mut Harness) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Skin"}})).unwrap();
    h.frames(8);
}

fn click(h: &mut Harness, handle: &str) {
    h.step(&json!({"click":{"handle":handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    h.frames(2);
}

fn choose(h: &mut Harness, row: &str, option: &str) {
    click(h, &format!("dialog:{row}"));
    click(h, &format!("dialog:{row}:{option}"));
}

fn type_in(h: &mut Harness, row: &str, text: &str) {
    click(h, &format!("dialog:{row}"));
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":text})).unwrap();
    h.frames(2);
}

fn shown(row: &str) -> bool {
    crate::scenario::handle_at(&format!("dialog:{row}")).is_some()
}

fn dialog(h: &mut Harness) -> &mut Dialog {
    h.app.dialog.as_mut().expect("an open window")
}

/// Put `picks` in the window's pick box `input`.
fn pick(h: &mut Harness, input: usize, picks: Vec<Sel>) {
    dialog(h).inputs[input].items = picks;
    h.frames(2);
}

/// What OK would send for the feature's fullness: null when it is left out.
fn sent(h: &Harness) -> Value {
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    p.get("params").unwrap_or(&p)["crown"].clone()
}

/// The last feature's continuity and fullness, in the order the command takes them.
fn saved(h: &Harness) -> (Vec<Continuity>, Vec<f64>) {
    match &h.app.session.doc.features.last().unwrap().kind {
        FeatureKind::SurfaceBoundary { orders, crown, .. } => (orders.to_vec(), vec![*crown]),
        FeatureKind::Patch { continuity, crown, .. } => (vec![continuity.all], vec![*crown]),
        other => panic!("{other:?}"),
    }
}

/// The last body's area, and its lowest and highest z.
fn size(h: &Harness) -> [f64; 3] {
    let state = h.app.session.world_state().unwrap();
    let m = solidcraft_engine::kernel::measure(&state.bodies.last().unwrap().body).unwrap();
    [m.area, m.bbox.min.z, m.bbox.max.z]
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= 1e-6 * (1.0 + a.abs()))
}

/// Four walls 20 high round a 40 by 30 opening, as the body "Walls".
fn walls() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","distance":"20 mm","body_name":"Walls"})).unwrap();
    h.frames(2);
    h
}

const RIM: [[f64; 3]; 4] = [[20.0, 0.0, 20.0], [40.0, 15.0, 20.0], [20.0, 30.0, 20.0], [0.0, 15.0, 20.0]];

fn rim(h: &Harness) -> Vec<Sel> {
    RIM.iter().map(|p| edge_sel(&h.app.session, Vec3::new(p[0], p[1], p[2])).unwrap()).collect()
}

/// A sketch "Loop" with the sides s1 to s4 of a 40 by 30 rectangle.
fn sketched_loop() -> Harness {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Loop"})).unwrap();
    for (id, a, b) in [("s1", [0, 0], [40, 0]), ("s2", [40, 0], [40, 30]), ("s3", [40, 30], [0, 30]), ("s4", [0, 30], [0, 0])] {
        h.app.run("sketch.line", json!({"points":[a, b],"ids":[id]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h
}

fn curves(ids: &[&str]) -> Vec<Sel> {
    ids.iter().map(|id| Sel::SketchCurve { id: (*id).into(), sketch: None }).collect()
}

/// A patch on the walls' top edges: Fullness raises its middle, an edit shows it, and set back to
/// 0 it is the plain patch again and stays so.
#[test]
fn patch_fullness_raises_the_middle_and_goes_back_to_none() {
    let mut h = walls();
    let edges = rim(&h);
    start(&mut h, "surface.patch");
    assert!(!shown("ui.fullness"), "nothing picked yet");
    pick(&mut h, 0, edges);
    choose(&mut h, "Continuity", "Tangent (G1)");
    assert!(shown("ui.fullness"));
    assert_eq!(sent(&h), Value::Null, "0 is not sent");
    type_in(&mut h, "ui.fullness", "0.2");
    assert_eq!(sent(&h), json!(0.2));
    ok(&mut h);
    assert_eq!(saved(&h), (vec![Continuity::G1], vec![0.2]));
    let full = size(&h);

    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let open = |h: &mut Harness| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
        h.frames(8);
    };
    open(&mut h);
    assert!(matches!(dialog(&mut h).kind, Kind::Surface(Surf::Patch { crown: 0.2, .. })));
    type_in(&mut h, "ui.fullness", "0");
    ok(&mut h);
    assert_eq!(saved(&h), (vec![Continuity::G1], vec![0.0]));
    let plain = size(&h);
    assert!(full[2] > plain[2] + 1.0, "{full:?} is higher than {plain:?}");
    open(&mut h);
    assert_eq!(sent(&h), Value::Null, "it stays off");
    ok(&mut h);
    assert_eq!(saved(&h).1, [0.0]);
    assert!(close(size(&h), plain));
}

/// A patch shows Fullness for a loop of edges, not for a sketch's profile, and with a point to pass
/// through only where an edge is Tangent or higher. A value it already has always shows.
#[test]
fn patch_fullness_shows_where_it_shapes_the_patch() {
    let mut h = walls();
    let edges = rim(&h);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    let point = face_sel(&h.app.session, Vec3::new(20.0, 0.0, 10.0)).unwrap();
    start(&mut h, "surface.patch");
    pick(&mut h, 0, vec![Sel::Profile { sketch, index: 0 }]);
    assert!(!shown("ui.fullness"), "a profile is filled flat");
    pick(&mut h, 0, edges.clone());
    assert!(shown("ui.fullness"), "a loop of edges");
    pick(&mut h, 1, vec![point]);
    assert!(!shown("ui.fullness"), "a point to pass through, every edge at Position");
    let own = |h: &mut Harness, g: Option<Continuity>| {
        let Sel::Edge { body, point, .. } = edges[0].clone() else { panic!("{:?}", edges[0]) };
        let Kind::Surface(Surf::Patch { edges, .. }) = &mut dialog(h).kind else { panic!("patch") };
        *edges = g.map(|g| crate::dialogs_surface::PatchEdge { body, point, g }).into_iter().collect();
        h.frames(2);
    };
    own(&mut h, Some(Continuity::G1));
    assert!(shown("ui.fullness"), "one edge Tangent");
    own(&mut h, None);
    assert!(!shown("ui.fullness"));
    let Kind::Surface(Surf::Patch { crown, .. }) = &mut dialog(&mut h).kind else { panic!("patch") };
    *crown = 0.5;
    h.frames(2);
    assert!(shown("ui.fullness"), "a value in use can be seen and changed");
}

/// Boundary Surface shows Fullness for a loop of sketch curves: always for four, for two while they
/// are Tangent or higher, and not for a network, which is sent none.
#[test]
fn boundary_fullness_shows_for_a_loop_and_is_not_sent_for_a_network() {
    let mut h = sketched_loop();
    start(&mut h, "surface.boundary");
    assert!(!shown("ui.fullness"), "nothing picked yet");
    pick(&mut h, 0, curves(&["s1", "s2", "s3", "s4"]));
    assert!(shown("ui.fullness"));
    choose(&mut h, "Continuity", "Position (G0)");
    assert!(shown("ui.fullness"), "four curves at Position");
    pick(&mut h, 0, curves(&["s1", "s3"]));
    assert!(!shown("ui.fullness"), "two curves at Position");
    choose(&mut h, "Continuity", "Tangent (G1)");
    assert!(shown("ui.fullness"), "two curves at Tangent");
    type_in(&mut h, "ui.fullness", "0.4");
    assert_eq!(sent(&h), json!(0.4));
    choose(&mut h, "Continuity", "Position (G0)");
    assert!(shown("ui.fullness"), "a value in use can be seen and changed");
    // With curves across it is a network.
    pick(&mut h, 1, curves(&["s2", "s4"]));
    assert!(!shown("ui.fullness"));
    assert_eq!(sent(&h), Value::Null);
}

/// Continuities and points an edited feature keeps, because its window cannot show them, decide
/// whether Fullness shows as those in the rows do: they are what is built.
#[test]
fn fullness_follows_what_an_edited_feature_keeps_unseen() {
    // Two curves of a sketch, one at Position and one Tangent: the row says the first one's.
    for (orders, shows) in [(["g0", "g1"], true), (["g1", "g0"], true), (["g0", "g0"], false)] {
        let mut h = sketched_loop();
        h.app.run("surface.boundary", json!({"sketch":"Loop","curves":["s1","s3"],"continuity":orders,"name":"Skin"})).unwrap();
        edit(&mut h);
        assert_eq!(dialog(&mut h).extra.contains_key("continuity"), shows, "{orders:?}: kept when they differ");
        assert_eq!(shown("ui.fullness"), shows, "{orders:?}");
        if shows {
            let before = saved(&h).0;
            type_in(&mut h, "ui.fullness", "0.5");
            ok(&mut h);
            assert_eq!(saved(&h), (before, vec![0.5]), "{orders:?}");
        }
    }
    // A point to pass through that lies on no face is kept, not listed among the picks.
    for (g, shows) in [("g0", false), ("g1", true)] {
        let mut h = walls();
        let through = json!({"body":"Walls","edges":RIM,"continuity":g,"points":[[20,15,24]],"name":"Skin"});
        h.app.run("surface.patch", through).unwrap();
        // As when the face it was picked on is gone: the patch itself passes through it.
        edit(&mut h);
        let d = dialog(&mut h);
        d.inputs[1].items.clear();
        d.extra.insert("points".into(), json!([[20, 15, 24]]));
        h.frames(2);
        assert_eq!(shown("ui.fullness"), shows, "{g}");
        if !shows {
            choose(&mut h, "Continuity", "Tangent (G1)");
            assert!(shown("ui.fullness"), "every edge Tangent now");
        }
    }
}

/// A new Boundary Surface starts at the Fullness the last loop was made with, not at one typed
/// before the picks made a network, which takes none.
#[test]
fn a_network_leaves_the_remembered_fullness_of_a_loop() {
    let mut h = sketched_loop();
    h.app.preferences.remember_dialog_values = true;
    let crown_of = |d: &Dialog| match &d.kind {
        Kind::Surface(Surf::Boundary { crown, .. }) => *crown,
        other => panic!("{other:?}"),
    };
    let apply = |h: &mut Harness, value: f64, along: &[&str], across: &[&str]| {
        let mut d = Dialog::for_command(&h.app, "surface.boundary").unwrap();
        d.inputs[0].items = curves(along);
        d.inputs[1].items = curves(across);
        if let Kind::Surface(Surf::Boundary { crown, .. }) = &mut d.kind {
            *crown = value;
        }
        crate::dialogs::remember(&mut h.app, &d);
        crown_of(&Dialog::for_command(&h.app, "surface.boundary").unwrap())
    };
    assert_eq!(apply(&mut h, 0.9, &["s1", "s3"], &["s2", "s4"]), 0.0, "no loop yet");
    assert_eq!(apply(&mut h, 0.4, &["s1", "s2", "s3", "s4"], &[]), 0.4);
    assert_eq!(apply(&mut h, 0.9, &["s1", "s3"], &["s2", "s4"]), 0.4);
}

/// Fullness on a flat loop makes a dome; OK after an edit back to 0 makes it flat again.
#[test]
fn boundary_fullness_makes_a_dome_and_goes_back_to_flat() {
    let mut h = sketched_loop();
    start(&mut h, "surface.boundary");
    pick(&mut h, 0, curves(&["s1", "s2", "s3", "s4"]));
    type_in(&mut h, "ui.fullness", "0.3");
    ok(&mut h);
    assert_eq!(saved(&h).1, [0.3]);
    let [area, low, high] = size(&h);
    assert!((high - 21.209).abs() < 0.01 && low.abs() < 0.01 && (area - 1912.53).abs() < 0.1, "{area} {low} {high}");
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    type_in(&mut h, "ui.fullness", "0");
    ok(&mut h);
    assert_eq!(saved(&h).1, [0.0]);
    let [area, low, high] = size(&h);
    assert!((area - 1200.0).abs() < 1e-3 && (high - low).abs() < 1e-6, "{area} {low} {high}");
}

/// Features a script saved with a fullness, also where it shapes nothing, open showing it, and OK
/// with nothing changed saves the same.
#[test]
fn saved_fullness_shows_and_stays() {
    let patch = |g: &str, crown: f64| ("surface.patch", json!({"body":"Walls","edges":RIM,"continuity":g,"crown":crown}));
    let boundary = |ids: &[&str], g: &str, crown: f64| ("surface.boundary", json!({"sketch":"Loop","curves":ids,"continuity":g,"crown":crown}));
    let all = ["s1", "s2", "s3", "s4"];
    let cases: [(fn() -> Harness, (&str, Value)); 7] = [
        (walls, patch("g1", 0.0)),
        (walls, patch("g1", -0.2)),
        (walls, patch("g0", 0.2)),
        (walls, ("surface.patch", json!({"sketch":"Base","crown":0.5}))),
        (sketched_loop, boundary(&all, "g1", 0.0)),
        (sketched_loop, boundary(&all, "g0", -0.3)),
        (sketched_loop, boundary(&["s1", "s3"], "g0", 1.0)),
    ];
    for (model, (command, mut params)) in cases {
        params["name"] = json!("Skin");
        let what = format!("{command} {params}");
        let mut h = model();
        h.app.run(command, params).unwrap_or_else(|e| panic!("{what}: {e}"));
        let before = (saved(&h), size(&h));
        edit(&mut h);
        assert!(shown("ui.fullness"), "{what}");
        assert!(!dialog(&mut h).extra.contains_key("crown"), "{what}: the row has it");
        ok(&mut h);
        assert_eq!(saved(&h), before.0, "{what}");
        assert!(close(size(&h), before.1), "{what}: {:?} became {:?}", before.1, size(&h));
    }
}
