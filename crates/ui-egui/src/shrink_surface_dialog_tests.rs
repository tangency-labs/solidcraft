//! Shrink the surface to the face in the Trim, Extend and Split Face windows (#36722): where the
//! row shows, what each window sends, and a saved choice through Edit Feature. What the commands
//! make of it is tested with them (`edit_face_tests` in the engine).
//!
//! The wall: the cubic with control points (0, 0), (10, 10), (20, -10) and (30, 0) on XY, extruded
//! 20 mm up. Its curve is 32.748039594 mm long (the integral of its speed, by Simpson's rule).
use crate::dialogs::apply_commands;
use crate::scenario::Harness;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;

const ROW: &str = "ui.shrink_surface";
const WAVE: f64 = 32.748_039_594_318_76;

/// The wall, a flat sheet `Flat` (z = 0, x 50…70, y 0…20) and the planes `Mid` (z = 15) and `High`
/// (z = 25).
fn wall() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Curve"})).unwrap();
    let curve = h.app.run("sketch.spline.control_point", json!({"points":[[0,0],[10,10],[20,-10],[30,0]]})).unwrap()["curves"][0].clone();
    for (command, params) in [
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch":"Curve","curves":[curve],"distance":20,"body_name":"Wall"})),
        ("sketch.create", json!({"plane":"XY","name":"Floor"})),
        ("sketch.rectangle.two_point", json!({"p0":[50,0],"p1":[70,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"Floor","body_name":"Flat"})),
        ("construct.plane.offset", json!({"base":"XY","offset":15,"name":"Mid"})),
        ("construct.plane.offset", json!({"base":"XY","offset":25,"name":"High"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    h
}

fn face(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
    crate::dialogs::face_sel_on(&h.app.session, Some(body), Vec3::new(at[0], at[1], at[2])).expect("a face at the point")
}

fn edge(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
    crate::dialogs::edge_sel_on(&h.app.session, Some(body), Vec3::new(at[0], at[1], at[2])).expect("an edge at the point")
}

fn plane(h: &Harness, name: &str) -> Sel {
    Sel::Plane { name: name.into(), feature: Some(h.app.session.doc.find_feature(name).unwrap().id) }
}

/// Opens `command`'s window with `picks` in its boxes, in order.
fn open(h: &mut Harness, command: &str, picks: Vec<Vec<Sel>>) {
    h.app.dialog = None;
    h.app.session.selection.clear();
    h.app.start(command);
    h.frames(2);
    pick(h, picks);
}

fn pick(h: &mut Harness, picks: Vec<Vec<Sel>>) {
    let d = h.app.dialog.as_mut().expect("the window is open");
    for (input, items) in d.inputs.iter_mut().zip(picks) {
        input.items = items;
    }
    h.frames(2);
}

/// Extend's Extent Type, as a person chooses it.
fn extent(h: &mut Harness, option: &str) {
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": format!("dialog:Extent Type:{option}")}})).unwrap();
    h.frames(2);
}

fn shown() -> bool {
    crate::scenario::rect_of(&format!("dialog:row:{ROW}")).is_some()
}

fn press_row(h: &mut Harness) {
    h.step(&json!({"click": {"handle": format!("dialog:{ROW}")}})).unwrap();
    h.frames(2);
}

/// What OK on the open window runs: the command's own params, for a new feature or an edited one.
fn sent(h: &Harness) -> Value {
    let (command, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    if command == "timeline.redefine" { sent["params"].clone() } else { sent }
}

fn ok(h: &mut Harness) {
    h.step(&json!({"widget":"OK"})).unwrap();
    for _ in 0..200 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
}

/// The last feature as it is saved.
fn saved(h: &Harness) -> Value {
    serde_json::to_value(&h.app.session.doc.features.last().unwrap().kind).unwrap()
}

fn edit_last(h: &mut Harness) {
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
}

/// How many of the wall's faces still lie on a surface that runs past them, and the wall's area.
fn trimmed_and_area(h: &mut Harness) -> (usize, f64) {
    let (faces, area) = {
        let st = h.app.session.world_state().unwrap();
        let wall = &st.body("Wall").unwrap().body;
        (wall.face_count(), solidcraft_engine::kernel::measure(wall).unwrap().area)
    };
    let trimmed = (0..faces)
        .filter(|index| h.app.run("model.control_net", json!({"body":"Wall","face":{"index":index}})).unwrap()["trimmed"] == json!(true))
        .count();
    (trimmed, area)
}

/// Each window on the wall cut level: off and sent as off at first; turned on, every face cut gets
/// a surface that ends with it, at the same area. The feature opens with it on and OK leaves it as
/// it was; turned off, it stays off.
#[test]
fn the_choice_is_sent_saved_and_kept_by_each_window() {
    // (command, height of the wall after it, faces it cuts)
    for (command, height, cut) in [("surface.trim", 15.0, 1), ("surface.extend", 25.0, 1), ("solid.split_face", 20.0, 2)] {
        let mut h = wall();
        let foot = face(&h, "Wall", [15.0, 0.0, 5.0]);
        match command {
            "surface.trim" => {
                let tool = plane(&h, "Mid");
                open(&mut h, command, vec![vec![Sel::Body { name: "Wall".into() }], vec![tool], vec![foot]]);
            }
            "surface.extend" => {
                let top = edge(&h, "Wall", [15.0, 0.0, 20.0]);
                open(&mut h, command, vec![vec![top]]);
                extent(&mut h, "ui.to_object");
                let target = plane(&h, "High");
                h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == "To Object").expect("the To Object box").items = vec![target];
                h.frames(2);
            }
            _ => {
                let tool = plane(&h, "Mid");
                open(&mut h, command, vec![vec![foot], vec![tool]]);
            }
        }
        assert!(shown(), "{command}");
        assert_eq!(sent(&h)["shrink_surface"], false, "{command}: off at first, and said so");
        press_row(&mut h);
        assert_eq!(sent(&h)["shrink_surface"], true, "{command}");
        ok(&mut h);
        let same = |h: &mut Harness, trimmed: usize| {
            let (now, area) = trimmed_and_area(h);
            assert_eq!(now, trimmed, "{command}");
            assert!((area - height * WAVE).abs() < 1e-5, "{command}: {area} against {}", height * WAVE);
        };
        same(&mut h, 0);
        let on = saved(&h);
        assert_eq!(on["shrink_surface"], true, "{command}: {on}");

        edit_last(&mut h);
        assert!(shown(), "{command}");
        assert_eq!(sent(&h)["shrink_surface"], true, "{command}: it opens as saved");
        ok(&mut h);
        assert_eq!(saved(&h), on, "{command}: OK without a change keeps the feature");

        edit_last(&mut h);
        press_row(&mut h);
        assert_eq!(sent(&h)["shrink_surface"], false, "{command}");
        ok(&mut h);
        same(&mut h, cut);
        edit_last(&mut h);
        assert_eq!(sent(&h)["shrink_surface"], false, "{command}: turned off, it stays off");
    }
}

/// The row shows where a freeform face is cut: not with nothing picked, nor on a flat sheet, which
/// has nothing to shrink. Either sheet of a mutual trim counts. Turned on, it stays in view to be
/// turned off.
#[test]
fn the_row_shows_for_a_freeform_face_only() {
    let mut h = wall();
    let body = |name: &str| vec![Sel::Body { name: name.into() }];
    open(&mut h, "surface.trim", vec![]);
    assert!(!shown(), "nothing picked");
    pick(&mut h, vec![body("Flat")]);
    assert!(!shown(), "a flat sheet");
    pick(&mut h, vec![body("Flat"), vec![], vec![], body("Wall")]);
    assert!(shown(), "the other sheet is freeform");
    pick(&mut h, vec![body("Wall"), vec![], vec![], vec![]]);
    assert!(shown(), "the sheet itself is");
    press_row(&mut h);
    pick(&mut h, vec![body("Flat")]);
    assert!(shown(), "on, so it can be turned off");
    press_row(&mut h);
    assert!(!shown(), "off again");

    let (flat, freeform) = (face(&h, "Flat", [60.0, 10.0, 0.0]), face(&h, "Wall", [15.0, 0.0, 5.0]));
    open(&mut h, "solid.split_face", vec![]);
    assert!(!shown(), "nothing picked");
    pick(&mut h, vec![vec![flat.clone()]]);
    assert!(!shown(), "a flat face");
    pick(&mut h, vec![vec![flat, freeform]]);
    assert!(shown(), "one of the faces is freeform");

    let (flat, freeform) = (edge(&h, "Flat", [70.0, 10.0, 0.0]), edge(&h, "Wall", [15.0, 0.0, 20.0]));
    open(&mut h, "surface.extend", vec![vec![flat]]);
    assert!(!shown(), "a flat sheet");
    pick(&mut h, vec![vec![freeform]]);
    assert!(shown(), "a freeform sheet");
}

/// Back to Bounds cuts nothing: the row is not there, and is again with Distance.
#[test]
fn back_to_bounds_has_no_such_row() {
    let mut h = wall();
    let top = edge(&h, "Wall", [15.0, 0.0, 20.0]);
    open(&mut h, "surface.extend", vec![vec![top]]);
    assert!(shown());
    extent(&mut h, "ui.extend_bounds");
    assert!(!shown());
    assert_eq!(sent(&h)["shrink_surface"], false);
    extent(&mut h, "ui.distance");
    assert!(shown());
}
