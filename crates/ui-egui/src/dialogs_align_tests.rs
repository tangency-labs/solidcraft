use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::{Dialog, Kind, Vec3, apply_commands, edge_sel};
use crate::scenario::Harness;
use crate::viewport::Hit;

fn align_click(h: &mut Harness, name: &str) {
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("dialog:{name}")}})).unwrap();
    h.frames(3);
}

#[test]
fn cumulative_snap_keeps_the_axis_and_seat_refuses_a_bad_pair_and_places_once() {
    let mut h = plate_and_peg();
    let before = bounds_of(&h, "Peg");
    let undo = h.app.session.undo.len();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104.0, 20.0, 0.0));
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    align_click(&mut h, "action:keep_match");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let first = commands(&h).unwrap();
    assert_eq!(first[0].0, "solid.move");
    assert_eq!(first[0].1["matrix"][3], json!(-55.0));
    assert_eq!(first[0].1["matrix"][11], json!(0.0));
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    align_click(&mut h, "action:keep_match");
    let seated = commands(&h).unwrap();
    assert_eq!(seated[0].1["matrix"][11], json!(10.0));
    let d = h.app.dialog.as_mut().unwrap();
    // A pick on the original pin centre would move it ten units off the bore.
    d.inputs[1].items = vec![Sel::Vertex { body: "Peg".into(), point: Vec3::new(100., 20., 0.) }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(55., 20., 10.) }];
    assert!(commands(&h).unwrap_err().contains("match 1"));
    assert_eq!(crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), seated);
    assert_eq!(h.app.session.undo.len(), undo);
    align_click(&mut h, "action:undo_match");
    assert_eq!(commands(&h).unwrap(), first);
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    align_click(&mut h, "ok");
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_on_hole_axis(bounds_of(&h, "Peg"), [10., 16.], "retained placement");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(bounds_of(&h, "Peg"), before);
}

#[test]
fn cumulative_snap_clears_the_preview_without_changing_the_design() {
    let mut h = plate_and_peg();
    let before = bounds_of(&h, "Peg");
    let undo = h.app.session.undo.len();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    align_click(&mut h, "action:keep_match");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err().contains("already"));
    align_click(&mut h, "action:clear_matches");
    let d = h.app.dialog.as_ref().unwrap();
    assert!(crate::dialogs::preview_commands(&h.app, d).is_err());
    assert!(d.inputs[1].items.is_empty() && d.inputs[2].items.is_empty());
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(bounds_of(&h, "Peg"), before);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// The Undo or Redo key while the dialog is open.
fn undo_key(h: &mut Harness, key: &str) {
    h.step(&json!({"key": key, "cmd": true})).unwrap();
    h.frames(4);
}

/// Ctrl+Z after Keep match took the design's last step instead of the match. It goes back through
/// the dialog's own steps first, picks included, and only then through the design.
#[test]
fn undo_takes_back_a_kept_match_before_the_design() {
    let mut h = plate_and_peg();
    crate::dialogs::cancel(&mut h.app);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 60, 0], "body_name": "Extra"})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.align");
    h.frames(2);
    let depth = h.app.session.undo.len();
    let state = |h: &Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        let matches = d.align_matches.as_deref().map(|m| format!("{m:?}"));
        (matches, d.inputs[1].items.clone(), d.inputs[2].items.clone(), crate::dialogs::preview_commands(&h.app, d).ok())
    };
    align_click(&mut h, "Cumulative snap");
    let empty = state(&h);
    for rim in [[104., 20., 6.], [49., 20., 10.]] {
        h.step(&json!({"click": {"world": rim}})).unwrap();
        h.frames(3);
    }
    let picked = state(&h);
    assert!(picked.1.len() == 1 && picked.2.len() == 1 && picked.3.is_some(), "both rims are picked: {picked:?}");
    align_click(&mut h, "action:keep_match");
    let kept = state(&h);
    assert!(kept.1.is_empty() && kept.3 == picked.3, "the match is kept: {kept:?}");

    undo_key(&mut h, "Z");
    assert_eq!(state(&h), picked, "Undo takes back Keep match and the pair is as it was");
    undo_key(&mut h, "Y");
    assert_eq!(state(&h), kept, "Redo keeps it again");

    // Flip match, Undo last match and Clear matches are steps of their own.
    for button in ["flip_kept", "undo_match", "clear_matches"] {
        align_click(&mut h, &format!("action:{button}"));
        let after = state(&h);
        assert_ne!(after, kept, "{button}");
        undo_key(&mut h, "Z");
        assert_eq!(state(&h), kept, "{button} goes back");
        undo_key(&mut h, "Y");
        assert_eq!(state(&h), after, "{button} again");
        undo_key(&mut h, "Z");
    }

    // A click on empty space, a key that types and a choice for the next pair leave the kept match
    // within reach.
    h.step(&json!({"click": {"world": [150., -120., 0.]}})).unwrap();
    h.step(&json!({"text": "q"})).unwrap();
    h.frames(3);
    assert_eq!(state(&h), kept);
    pick_face(&mut h, 1, Vec3::new(100., 20., 0.));
    pick_face(&mut h, 2, Vec3::new(20., 20., 10.));
    h.frames(3);
    let seat = state(&h);
    align_click(&mut h, "Flip");
    assert_ne!(state(&h), seat);
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), seat, "the next pair's Flip goes back");
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), picked, "then Keep match");
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");

    // The picks go back one by one, and the design only after the last of them.
    undo_key(&mut h, "Z");
    assert_eq!(state(&h).1.len() + state(&h).2.len(), 1);
    undo_key(&mut h, "Z");
    assert_eq!(state(&h), empty);
    assert_eq!(h.app.session.undo.len(), depth);
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 3);
    undo_key(&mut h, "Z");
    assert_eq!(h.app.session.undo.len(), depth - 1, "nothing left in the dialog: the design's Undo, as before");
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 2);
}

/// Undo last match and Clear matches leave nothing kept. A click on empty space or a key that types
/// then forgot the steps, and Ctrl+Z could not bring the match back (review of #37748).
#[test]
fn undo_brings_removed_matches_back_after_a_click_on_empty_space() {
    for button in ["undo_match", "clear_matches"] {
        let mut h = plate_and_peg();
        align_click(&mut h, "Cumulative snap");
        click_edge(&mut h, Vec3::new(104., 20., 0.));
        click_edge(&mut h, Vec3::new(49., 20., 10.));
        align_click(&mut h, "action:keep_match");
        let design = h.app.session.undo.len();
        let matches = |h: &Harness| {
            let draft = h.app.dialog.as_ref().unwrap().align_matches.as_deref().unwrap();
            (draft.is_empty(), format!("{draft:?}"))
        };
        let harmless = |h: &mut Harness| {
            h.step(&json!({"click": {"world": [150., -120., 0.]}})).unwrap();
            h.step(&json!({"text": "q"})).unwrap();
            h.frames(3);
        };
        let kept = matches(&h);
        assert!(!kept.0);
        align_click(&mut h, &format!("action:{button}"));
        harmless(&mut h);
        assert!(matches(&h).0, "{button} leaves nothing kept");
        undo_key(&mut h, "Z");
        assert_eq!(matches(&h), kept, "{button} goes back after the click");
        // Keep match goes back too, and Redo reaches it past the same click.
        undo_key(&mut h, "Z");
        assert!(matches(&h).0);
        harmless(&mut h);
        undo_key(&mut h, "Y");
        assert_eq!(matches(&h), kept, "Redo keeps it again after the click");
        assert_eq!(h.app.session.undo.len(), design, "the design is left as it was");
    }
}

/// Hiding a body or showing it again changes no model, so the matches picked on it stay good. A
/// change to the model does make them stale, and OK is refused (review of #37748).
#[test]
fn kept_matches_outlast_hiding_a_body_but_not_a_change_to_the_model() {
    let mut h = plate_and_peg();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    click_edge(&mut h, Vec3::new(49., 20., 10.));
    align_click(&mut h, "action:keep_match");
    let commands = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
    let kept = commands(&h).unwrap();
    let revision = h.app.session.revision;
    for visible in [false, true] {
        h.app.run("browser.visibility", json!({"items": ["Plate"], "visible": visible})).unwrap();
        h.frames(3);
        assert_eq!(commands(&h).unwrap(), kept, "Plate visible: {visible}");
    }
    assert!(h.app.session.revision > revision, "the view did change");
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 60, 0], "body_name": "Extra"})).unwrap();
    assert!(commands(&h).unwrap_err().contains("model changed"));
}

#[test]
fn cumulative_snap_flips_a_kept_origin_axis_without_losing_concentricity() {
    let mut h = plate_and_peg();
    align_click(&mut h, "Cumulative snap");
    click_edge(&mut h, Vec3::new(104., 20., 0.));
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    align_click(&mut h, "action:keep_match");
    let matrix = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["matrix"].clone();
    assert_eq!(matrix(&h)[10], json!(1.0));
    align_click(&mut h, "action:flip_kept");
    assert_eq!(matrix(&h)[10], json!(-1.0));
    align_click(&mut h, "ok");
    h.settle();
    let [min, max] = bounds_of(&h, "Peg");
    assert!((min.x + max.x).abs() < 1e-6 && (min.y + max.y).abs() < 1e-6);
    assert!((min.z + 6.).abs() < 1e-6 && max.z.abs() < 1e-6);
}

#[test]
fn cumulative_snap_uses_browser_frames_and_flips_only_compatible_matches() {
    use crate::test_support::click;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    h.app.run("solid.cylinder", json!({"radius":8,"height":6,"base":[0,0,-6],"body_name":"Hub"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Pin","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10,"body_name":"Shaft","operation":"new_body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("joint.origin", json!({"name":"Index","occurrence":part,"frame":{"origin":[0,0,0],"z":[1,0,0],"x":[0,1,0]}})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[40,0,20]})).unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    let row = format!("row:occurrence:{part}");
    let matrix = |h: &Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["matrix"].clone();
    // The W axis of the component meets the hub axis. The pin can still slide and turn.
    click(&mut h, &row);
    pick_face(&mut h, 2, Vec3::new(0., -8., -3.));
    align_click(&mut h, "Axis:U");
    assert!((matrix(&h)[8].as_f64().unwrap() - 1.).abs() < 1e-7);
    align_click(&mut h, "Axis:W");
    align_click(&mut h, "action:keep_match");
    let axis = matrix(&h);
    assert!((axis[3].as_f64().unwrap() + 40.).abs() < 1e-7);
    // The joint origin's UV plane is longitudinal. It fixes roll but leaves the slide.
    click(&mut h, "row:Index");
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Plane { name: "YZ".into(), feature: None });
    align_click(&mut h, "action:keep_match");
    let indexed = matrix(&h);
    align_click(&mut h, "action:flip_kept");
    assert_ne!(matrix(&h)[10], indexed[10]);
    assert_eq!(matrix(&h)[0], indexed[0]);
    align_click(&mut h, "action:flip_kept");
    assert_eq!(matrix(&h), indexed);
    // Seat the pin. The axis now cannot flip without breaking the seat.
    click(&mut h, &row);
    pick_face(&mut h, 2, Vec3::new(6., 0., 0.));
    align_click(&mut h, "Flip");
    align_click(&mut h, "action:keep_match");
    let seated = matrix(&h);
    assert!((seated[11].as_f64().unwrap() + 20.).abs() < 1e-7);
    if crate::scenario::handle_at("dialog:action:flip_kept").is_some() {
        align_click(&mut h, "action:flip_kept");
        assert_eq!(matrix(&h), seated);
    }
    align_click(&mut h, "action:flip_kept_2");
    assert_ne!(matrix(&h)[0], seated[0]);
    assert_eq!(matrix(&h)[11], seated[11]);
    align_click(&mut h, "action:undo_match");
    assert_ne!(matrix(&h)[0], indexed[0]);
    align_click(&mut h, "action:undo_match");
    assert_eq!(matrix(&h), axis);
}

#[test]
fn cumulative_snap_requires_a_fixed_frame_and_uses_its_placed_origin() {
    use crate::test_support::{click, component_box};
    let (mut h, comp, first) = component_box();
    h.app.home.open = false;
    h.app.ui.show_browser = true;
    let copy = h.app.run("occurrence.copy", json!({"component":comp,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("joint.origin", json!({"name":"Tip","occurrence":first,"frame":{"origin":[3,1,4],"z":[0,0,1],"x":[1,0,0]}})).unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    click(&mut h, &format!("row:occurrence:{first}"));
    click(&mut h, "row:Tip");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err().contains("fixed target"));
    let body = h.app.session.occurrence_bodies(&[first], true).unwrap()[0].clone();
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 1;
    d.pick(&h.app.session, Sel::Vertex { body, point: Vec3::ZERO });
    d.active = 2;
    click(&mut h, &format!("row:occurrence:{copy}"));
    let command = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command[0].1["path"], json!([first]));
    assert_eq!(command[0].1["matrix"][3], json!(40.));
}

#[test]
fn cumulative_snap_requires_a_stationary_construction_target() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Body"})).unwrap();
    let mark = h.app.run("construct.point.vertex", json!({"point":{"point":[9,0,0]},"name":"Mark"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component":comp,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    h.frames(2);
    // Turned on and off again, it leaves From and To the points they took before (#39319).
    let takes = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[1..].iter().map(|i| i.accept).collect::<Vec<_>>();
    let before = takes(&h);
    assert!(before.iter().all(|a| a & crate::selection::CONSTRUCTION_POINTS != 0));
    align_click(&mut h, "Cumulative snap");
    assert_ne!(takes(&h), before);
    align_click(&mut h, "Cumulative snap");
    assert_eq!(takes(&h), before);
    align_click(&mut h, "Cumulative snap");
    let pair = |h: &mut Harness, x: f64, feature| {
        let st = crate::open_meshing::session_world(&h.app.session);
        let body = st.bodies.iter().find(|b| (b.mesh().bounds().min.x - x).abs() < 1e-7).unwrap().name.clone();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[1].items = vec![Sel::Vertex { body, point: Vec3::new(x, 0., 0.) }];
        d.inputs[2].items = vec![Sel::ConstructionPoint { name: "Mark".into(), feature }];
        apply_commands(&h.app, h.app.dialog.as_ref().unwrap())
    };
    for feature in [Some(mark), None] {
        assert!(pair(&mut h, 0., feature).unwrap_err().contains("fixed target"));
        // The same marker on the first instance stays put when moving the copy.
        let commands = pair(&mut h, 40., feature).unwrap();
        assert_eq!(commands[0].1["path"], json!([copy]));
        assert_eq!(commands[0].1["matrix"][3], json!(-31.0));
    }
}

#[test]
fn cumulative_snap_moves_only_the_picked_occurrences_in_one_undo_step() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy =
        |h: &mut Harness, x| h.app.run("occurrence.copy", json!({"component":comp,"translate":[x,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let (second, third) = (copy(&mut h, 40), copy(&mut h, 80));
    let origins = |h: &Harness| {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mut xs: Vec<_> = st.bodies.iter().map(|b| b.mesh().bounds().min.x).collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    assert_eq!(origins(&h), [0., 40., 80.]);
    let undo = h.app.session.undo.len();
    h.app.session.selection.clear();
    h.app.start("occurrence.align");
    align_click(&mut h, "Cumulative snap");
    pick_face(&mut h, 1, Vec3::new(40., 4., 3.));
    pick_face(&mut h, 2, Vec3::new(10., 4., 3.));
    let first = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].0, "occurrence.move");
    assert_eq!(first[0].1["path"], json!([second]));
    assert_eq!(first[0].1["matrix"][3], json!(-30.0));
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Occurrence { path: vec![second] }, Sel::Occurrence { path: vec![third] }];
    align_click(&mut h, "action:keep_match");
    let d = h.app.dialog.as_ref().unwrap();
    let preview = crate::dialogs::preview_commands(&h.app, d).unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].1["bodies"].as_array().unwrap().len(), 2);
    assert_eq!(apply_commands(&h.app, d).unwrap().len(), 2);
    align_click(&mut h, "ok");
    h.settle();
    assert_eq!(origins(&h), [0., 10., 50.]);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(origins(&h), [0., 40., 80.]);
}

/// A 60 x 40 x 10 plate with a hole of radius 4 through it at (45, 20), and a peg of the hole's
/// size, 6 tall, standing on XY at (100, 20).
fn plate_and_peg() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 6, "base": [100, 20, 0], "body_name": "Peg"})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h
}

/// Clicks the edge at `at` into input `input`, as the viewport hands it to the dialog.
fn pick_edge(h: &mut Harness, input: usize, at: Vec3) {
    let Some(Sel::Edge { body, index, point }) = edge_sel(&h.app.session, at) else { panic!("no edge at {at:?}") };
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    let sel = d.candidate(&h.app.session, &Hit::Edge { body, index, mid: point, point }).expect("the input takes the edge");
    d.pick(&h.app.session, sel);
}

fn set_flip(h: &mut Harness, on: bool) {
    if let Some(Kind::Align { flip, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *flip = on;
    }
}

/// Applies the dialog's command and gives `body`'s bounds after it.
fn apply_and_bound(h: &mut Harness, body: &str) -> (serde_json::Value, [Vec3; 2]) {
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(cmd, "solid.align");
    h.app.run(&cmd, p.clone()).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap().mesh().bounds();
    (p, [b.min, b.max])
}

fn assert_on_hole_axis([min, max]: [Vec3; 2], z: [f64; 2], why: &str) {
    let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    assert!((cx - 45.0).abs() < 0.05 && (cy - 20.0).abs() < 0.05, "{why}: not on the hole's axis: {min:?} {max:?}");
    assert!((min.z - z[0]).abs() < 1e-6 && (max.z - z[1]).abs() < 1e-6, "{why}: z {z:?}: {min:?} {max:?}");
}

/// A round edge picked for From and To is its circle (a frame with an axis), not its centre
/// point: the peg lands concentric on the hole's rim, and Flip turns it over into the hole.
#[test]
fn round_edges_align_as_circles_and_flip_turns_the_body_over() {
    for (flip, z) in [(false, [10.0, 16.0]), (true, [4.0, 10.0])] {
        let mut h = plate_and_peg();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Peg".into() }];
        set_flip(&mut h, flip);
        pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
        pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
        let (p, b) = apply_and_bound(&mut h, "Peg");
        assert!(p["from_frame"]["circle"].is_array() && p["to_frame"]["circle"].is_array(), "{p}");
        assert!(p.get("from").is_none() && p.get("to").is_none(), "{p}");
        assert_on_hole_axis(b, z, &format!("flip {flip}"));
    }
}

/// Clicks the edge at `at` into the input the dialog has active.
fn click_edge(h: &mut Harness, at: Vec3) {
    let active = h.app.dialog.as_ref().unwrap().active;
    pick_edge(h, active, at);
}

/// No Bodies step: the dialog opens on From and goes on to To, and with Bodies left empty what the
/// From pick is on moves. Bodies, when given, overrides it.
#[test]
fn the_body_the_from_pick_is_on_moves_without_picking_bodies() {
    let mut h = plate_and_peg();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "opens on From");
    click_edge(&mut h, Vec3::new(104.0, 20.0, 0.0));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 2, "goes on to To, not back to Bodies");
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["bodies"], json!(["Peg"]), "{}", commands[0].1);
    let (_, b) = apply_and_bound(&mut h, "Peg");
    assert_on_hole_axis(b, [10.0, 16.0], "the peg the From edge is on");
    // An override moves what it names, From still on the peg.
    let mut h = plate_and_peg();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [120, 0, 0], "body_name": "Cap"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Peg".into() }, Sel::Body { name: "Cap".into() }];
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["bodies"], json!(["Peg", "Cap"]), "{}", commands[0].1);
    // A To pick on what moves is no frame (the command takes none there): it stays as picked, and
    // as a joint origin it is refused in the dialog's words.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items.clear();
    pick_edge(&mut h, 2, Vec3::new(104.0, 20.0, 6.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p.get("to_frame").is_none() && p["to"]["snap"] == json!("edge_mid"), "{p}");
    h.app.dialog.as_mut().unwrap().extra.insert("to_snap".into(), json!("origin"));
    let refused = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(refused.contains("the To pick is on a body that moves"), "{refused}");
}

/// In Components mode the component the From pick is on moves when none is picked.
#[test]
fn the_component_the_from_pick_is_on_moves_without_picking_components() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.start("solid.align");
    h.frames(2);
    let from = crate::dialogs::face_sel(&h.app.session, Vec3::new(45.0, 5.0, 0.0)).unwrap();
    let to = crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 30.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
    d.inputs[0].label = "Components";
    d.inputs[1].items = vec![from];
    d.inputs[2].items = vec![to];
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((cmd.as_str(), &p["paths"]), ("occurrence.align", &json!([[second]])), "{p}");
}

/// A body's vertex aligns onto another component's origin, where that component stands (#32392).
#[test]
fn a_vertex_aligns_onto_another_components_origin() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "A"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "translate": [30, 20, 10], "move_grounded": true})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    let placed = h.app.session.doc.occurrences.iter().map(|o| o.id).next().unwrap();
    let low = crate::open_meshing::session_world(&h.app.session).body("Block").unwrap().mesh().bounds().min;
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Block".into(), point: low }];
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[placed], "O"), feature: None }];
    let (_, [min, _]) = apply_and_bound(&mut h, "Block");
    assert!((min - Vec3::new(30.0, 20.0, 10.0)).length() < 1e-6, "{min:?}");
}

/// Clicks the face at `at` into input `input`.
fn pick_face(h: &mut Harness, input: usize, at: Vec3) {
    let Some(Sel::Face { body, index, point }) = crate::dialogs::face_sel(&h.app.session, at) else { panic!("no face at {at:?}") };
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    let sel = d.candidate(&h.app.session, &Hit::Face { body, index, point }).expect("the input takes the face");
    d.pick(&h.app.session, sel);
}

/// No snap to choose first: Auto takes what is under the cursor. A flat From face is a face frame
/// and a flat To face its plane (the faces meet, the part keeping where it is across them), a round
/// face its circle, a straight edge its middle and a vertex itself; the Snap rows still choose
/// otherwise.
#[test]
fn auto_takes_the_kind_of_pick_from_what_is_under_the_cursor() {
    for (flip, z) in [(false, [4.0, 10.0]), (true, [-2.0, 4.0])] {
        let mut h = plate_and_peg();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 4, "corner": [0, 50, 0], "body_name": "Pad"})).unwrap();
        set_flip(&mut h, flip);
        pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
        pick_face(&mut h, 2, Vec3::new(5.0, 55.0, 4.0));
        let (p, [min, max]) = apply_and_bound(&mut h, "Peg");
        assert!(p["from_frame"]["face"].is_array() && p["to_face"].is_array() && p.get("to_frame").is_none(), "{p}");
        // The peg onto the pad's top plane, where it was across it, (100, 20).
        let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
        assert!((cx - 100.0).abs() < 0.05 && (cy - 20.0).abs() < 0.05, "flip {flip}: {min:?} {max:?}");
        assert!((min.z - z[0]).abs() < 1e-6 && (max.z - z[1]).abs() < 1e-6, "flip {flip}: {min:?} {max:?}");
    }
    let mut h = plate_and_peg();
    pick_face(&mut h, 1, Vec3::new(104.0, 20.0, 3.0));
    pick_edge(&mut h, 2, Vec3::new(30.0, 0.0, 10.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p["from_frame"]["circle"].is_array(), "a round face is its circle: {p}");
    assert_eq!(p["to"]["snap"], json!("edge_mid"), "a straight edge is its middle: {p}");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) }];
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["to"], json!([0.0, 0.0, 10.0]), "a vertex is itself: {p}");
    // As Picked keeps a flat face as the picked point and its normal.
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("from_snap".into(), json!("picked"));
    d.extra.insert("to_snap".into(), json!("picked"));
    pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(p["from_face"].is_array() && p["to_face"].is_array(), "{p}");
}

/// Whether the dialog's Flip is drawn disabled.
fn flip_disabled(h: &Harness) -> bool {
    let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
    let flip = tree.nodes.iter().find(|(_, n)| n.label() == Some("Flip"));
    flip.expect("a Flip option").1.is_disabled()
}

fn flip_why(h: &Harness) -> Option<&'static str> {
    crate::dialogs_align::flip_blocked(&h.app, h.app.dialog.as_ref().unwrap())
}

/// Flip never silently does nothing, and is never off where the command would take it: as the
/// command decides, it is off, saying why, only where neither side faces a way (two points). One
/// side that does (a face, a face or circle centre, a circle, a plane) is enough.
#[test]
fn flip_is_disabled_with_the_reason_only_where_neither_side_faces_a_way() {
    let mut h = plate_and_peg();
    h.frames(2);
    assert!(!flip_disabled(&h), "nothing picked yet: nothing to say");
    let peg_rim = Sel::Vertex { body: "Peg".into(), point: Vec3::new(104.0, 20.0, 0.0) };
    let plate_corner = Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![peg_rim.clone()];
    d.inputs[2].items = vec![plate_corner.clone()];
    let why = flip_why(&h);
    assert!(why.is_some_and(|id| solidcraft_ui_text::tr_by_id(id).contains("two points")), "two vertices face no way: {why:?}");
    h.frames(2);
    assert!(flip_disabled(&h), "drawn disabled");
    pick_edge(&mut h, 2, Vec3::new(30.0, 0.0, 10.0));
    assert!(flip_why(&h).is_some(), "an edge's middle faces no way either");
    // One side facing a way is enough, whichever side it is.
    for to in [Vec3::new(5.0, 5.0, 10.0), Vec3::new(49.0, 20.0, 10.0)] {
        if to.x > 40.0 {
            pick_edge(&mut h, 2, to);
        } else {
            pick_face(&mut h, 2, to);
        }
        assert_eq!(flip_why(&h), None, "To at {to:?}");
        h.frames(2);
        assert!(!flip_disabled(&h), "To at {to:?}");
    }
    pick_face(&mut h, 1, Vec3::new(101.0, 21.0, 0.0));
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![plate_corner];
    assert_eq!(flip_why(&h), None, "a face From against a vertex To");
    // A face's or a circle's centre faces a way as the command takes it.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![peg_rim];
    for (snap, at) in [("center", Vec3::new(5.0, 5.0, 10.0)), ("circle", Vec3::new(49.0, 20.0, 10.0))] {
        h.app.dialog.as_mut().unwrap().extra.insert("to_snap".into(), json!(snap));
        if snap == "center" {
            pick_face(&mut h, 2, at);
        } else {
            pick_edge(&mut h, 2, at);
        }
        assert_eq!(flip_why(&h), None, "a {snap} To");
    }
}

/// Whether the dialog's Flip is drawn ticked.
fn flip_shown_on(h: &Harness) -> bool {
    let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
    let flip = tree.nodes.iter().find(|(_, n)| n.label() == Some("Flip")).expect("a Flip option");
    flip.1.toggled() == Some(egui::accesskit::Toggled::True)
}

/// A remembered Flip never blocks two points: there it is shown off and sent off, so the command
/// applies; the remembered value comes back once a side faces a way again.
#[test]
fn a_remembered_flip_is_sent_off_where_neither_side_faces_a_way_and_comes_back() {
    let mut h = plate_and_peg();
    h.app.preferences.remember_dialog_values = true;
    set_flip(&mut h, true);
    let applied = h.app.dialog.take().unwrap();
    crate::dialogs::remember(&mut h.app, &applied);
    h.app.start("solid.align");
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Align { flip: true, .. }), "Flip is remembered");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Peg".into(), point: Vec3::new(104.0, 20.0, 0.0) }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Plate".into(), point: Vec3::new(0.0, 0.0, 10.0) }];
    h.frames(2);
    assert!(flip_disabled(&h) && !flip_shown_on(&h), "two points: Flip shown off and disabled");
    let (p, [min, _]) = apply_and_bound(&mut h, "Peg");
    assert_eq!(p["flip"], json!(false), "{p}");
    assert!((min.x + 8.0).abs() < 0.05 && (min.z - 10.0).abs() < 1e-6, "the rim point moved onto the corner: {min:?}");
    pick_face(&mut h, 2, Vec3::new(5.0, 5.0, 10.0));
    h.frames(2);
    assert!(!flip_disabled(&h) && flip_shown_on(&h), "a face To: the remembered Flip is back");
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["flip"], json!(true), "{p}");
}

/// Components mode says it moves the component, and Auto takes a flat face as picked there (a
/// component takes no frame).
#[test]
fn components_mode_says_component_and_auto_takes_a_flat_face_as_picked() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 60, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let bodies = crate::dialogs::Dialog::for_command(&h.app, "solid.align").unwrap();
    assert!(solidcraft_ui_text::tr_by_id(bodies.inputs[0].tip.unwrap()).contains("the body"));
    h.app.session.selection = vec![Sel::Occurrence { path: vec![second] }];
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.align").unwrap();
    let tip = solidcraft_ui_text::tr_by_id(d.inputs[0].tip.unwrap());
    assert!(tip.contains("the component") && !tip.contains("body"), "{tip}");
    d.inputs[1].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(45.0, 5.0, 0.0)).unwrap()];
    d.inputs[2].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 30.0)).unwrap()];
    // The dialog's extra values ride along as parameters; the rest is the command proper.
    let command = |d: &crate::dialogs::Dialog| {
        let mut p = apply_commands(&h.app, d).unwrap().remove(0).1;
        if let Some(m) = p.as_object_mut() {
            m.retain(|k, _| !k.ends_with("_snap"));
        }
        p
    };
    let picked = command(&d);
    d.extra.insert("from_snap".into(), json!("auto"));
    d.extra.insert("to_snap".into(), json!("auto"));
    assert_eq!(command(&d), picked);
}

/// Gabe's test assembly's Base Plate (160 x 100 x 10, a bore r 10 at (80, 50)) and Cover (50 x 50
/// x 5, a hole r 10 at its centre, turned 25 degrees about Z and moved to (180, -90, 80)), each in
/// its own component; the plate's body then turned by `tilt` degrees about X.
fn plate_and_cover(tilt: f64) -> Harness {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Base Plate"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 10, "body_name": "Base Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [80, 50, -1], "radius": 10, "height": 12, "operation": "cut", "targets": ["Base Plate"]})).unwrap();
    if tilt != 0.0 {
        h.app
            .run("solid.move", json!({"bodies": ["Base Plate"], "axis": [1, 0, 0], "angle": format!("{tilt} deg"), "translate": [0, 0, 0]}))
            .unwrap();
    }
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Cover"})).unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 50, "height": 5, "body_name": "Cover"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [25, 25, -1], "radius": 10, "height": 7, "operation": "cut", "targets": ["Cover"]})).unwrap();
    h.app.run("solid.move", json!({"bodies": ["Cover"], "axis": [0, 0, 1], "angle": "25 deg", "translate": [180, -90, 80]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.cam.distance = 600.0;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h
}

/// The circular edges of radius `r` of `body` in the world: centre and unit axis.
fn circles(h: &Harness, body: &str, r: f64) -> Vec<(Vec3, Vec3)> {
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap();
    (0..b.body.edge_count())
        .filter_map(|i| solidcraft_engine::kernel::edge_circle(&b.body, i))
        .filter(|c| (c.radius - r).abs() < 1e-6)
        .map(|c| (c.center, c.axis.vec()))
        .collect()
}

/// A point on the rim of the circle `(centre, axis)` of radius `r`.
fn rim((centre, axis): (Vec3, Vec3), r: f64) -> Vec3 {
    centre + axis.any_perp().normalized().unwrap() * r
}

/// The upper of the two circles of radius `r` on `body`.
fn top_circle(h: &Harness, body: &str, r: f64) -> (Vec3, Vec3) {
    circles(h, body, r).into_iter().max_by(|a, b| a.0.z.total_cmp(&b.0.z)).unwrap()
}

/// Gabe's case: From the Cover's hole edge, To the Base Plate's bore edge, on two components, snaps
/// Auto. No frame can be taken on the plate's component, so the bore's edge is its exact circle
/// (centre and axis), never a point on its rim: the hole lands concentric and coaxial with the bore,
/// its picked rim on the bore's, flat or with the plate tilted, flipped or not.
#[test]
fn a_hole_edge_onto_a_bore_edge_on_another_component_lands_concentric_and_coaxial() {
    for (tilt, flip) in [(0.0, false), (0.0, true), (30.0, false), (30.0, true)] {
        let mut h = plate_and_cover(tilt);
        set_flip(&mut h, flip);
        let hole = top_circle(&h, "Cover", 10.0);
        let bore = top_circle(&h, "Base Plate", 10.0);
        pick_edge(&mut h, 1, rim(hole, 10.0));
        pick_edge(&mut h, 2, rim(bore, 10.0));
        let (p, _) = apply_and_bound(&mut h, "Cover");
        assert_eq!(p["bodies"], json!(["Cover"]), "{p}");
        assert_eq!(p["to"]["snap"], json!("circle_center"), "{p}");
        let why = format!("tilt {tilt} flip {flip}: {p}");
        let (centre, axis) = bore;
        let moved = circles(&h, "Cover", 10.0);
        assert_eq!(moved.len(), 2, "{why}");
        for (c, a) in &moved {
            let off = (*c - centre) - axis * (*c - centre).dot(axis);
            assert!(off.len() < 1e-6, "{why}: the hole's centre {c:?} is {} off the bore's axis", off.len());
            assert!((a.dot(axis).abs() - 1.0).abs() < 1e-9, "{why}: the hole's axis {a:?} is not the bore's {axis:?}");
        }
        assert!(moved.iter().any(|(c, _)| c.dist(centre) < 1e-6), "{why}: no rim of the hole on the bore's rim: {moved:?}");
    }
}

/// Geometry selected before Align opens is its From and then its To, never a body to move: the
/// dialog opens on what is still to pick, and the From and To picks are drawn in their own colours.
#[test]
fn preselected_geometry_is_from_then_to_in_their_colours() {
    let mut h = plate_and_peg();
    h.app.dialog = None;
    let from = edge_sel(&h.app.session, Vec3::new(104.0, 20.0, 0.0)).unwrap();
    h.app.session.selection = vec![from.clone()];
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty(), "no body to move: {:?}", d.inputs[0].items);
    assert_eq!((d.inputs[1].items.clone(), d.active), (vec![from.clone()], 2), "From taken, To next");
    click_edge(&mut h, Vec3::new(49.0, 20.0, 10.0));
    let t = solidcraft_theme::Tokens::get();
    let picks = crate::dialogs_align::coloured_picks(&h.app);
    assert_eq!(picks.len(), 2);
    assert_eq!((&picks[0].0, picks[0].1), (&from, t.bend_down));
    assert_eq!(picks[1].1, t.bend_up);
    assert_ne!(t.bend_down, t.bend_up);
    let (_, b) = apply_and_bound(&mut h, "Peg");
    assert_on_hole_axis(b, [10.0, 16.0], "the preselected From edge's peg");
}

/// Unticked axes limit a move between two points: a round To taken as its circle's centre faces a
/// way, so the dialog says so in its own words, as for a face or a frame.
#[test]
fn axes_with_a_round_target_on_another_component_say_what_axes_are_for() {
    let mut h = plate_and_cover(0.0);
    let bore = top_circle(&h, "Base Plate", 10.0);
    let corner = circles(&h, "Cover", 10.0)[0].0;
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Cover".into(), point: corner }];
    if let Kind::Align { axes, .. } = &mut d.kind {
        *axes = [true, true, false];
    }
    pick_edge(&mut h, 2, rim(bore, 10.0));
    let error = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(error.contains("X, Y and Z limit a move between points"), "{error}");
}

/// More geometry preselected than From and To take is left out, never made a body to move.
#[test]
fn a_third_preselected_pick_moves_nothing_else() {
    let mut h = plate_and_peg();
    h.app.dialog = None;
    let picks: Vec<Sel> = [Vec3::new(104.0, 20.0, 0.0), Vec3::new(49.0, 20.0, 10.0), Vec3::new(30.0, 0.0, 10.0)]
        .iter()
        .filter_map(|&p| edge_sel(&h.app.session, p))
        .collect();
    h.app.session.selection = picks.clone();
    h.app.start("solid.align");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs[0].items.is_empty(), "{:?}", d.inputs[0].items);
    assert_eq!((&d.inputs[1].items[..], &d.inputs[2].items[..]), (&picks[..1], &picks[1..2]));
}

/// Gabe's round-2 case: From the Cover's side face, To the Base Plate's long front face (y = 0),
/// picked well off its centre, on two components. Face to face turns the cover so the faces meet
/// and moves it only along the plate face's normal: the cover's side keeps where it was across the
/// face (its x and height), never slid to the pick or to the face's centre.
#[test]
fn face_to_face_turns_and_moves_only_along_the_target_normal() {
    let (s, c) = (25f64.to_radians().det_sin(), 25f64.to_radians().det_cos());
    let side = Vec3::new(180.0 - 25.0 * s, -90.0 + 25.0 * c, 82.5);
    for flip in [false, true] {
        let mut h = plate_and_cover(0.0);
        set_flip(&mut h, flip);
        pick_face(&mut h, 1, side);
        pick_face(&mut h, 2, Vec3::new(40.0, 0.0, 5.0));
        let (p, [min, max]) = apply_and_bound(&mut h, "Cover");
        let why = format!("flip {flip}: {min:?} {max:?} {p}");
        assert!(((min.x + max.x) / 2.0 - side.x).abs() < 1e-6, "{why}");
        assert!((min.z - 80.0).abs() < 1e-6 && (max.z - 85.0).abs() < 1e-6, "{why}");
        let y = if flip { [0.0, 50.0] } else { [-50.0, 0.0] };
        assert!((min.y - y[0]).abs() < 1e-6 && (max.y - y[1]).abs() < 1e-6, "{why}");
    }
}

/// `body`'s bounds in the model.
fn bounds_of(h: &Harness, body: &str) -> [Vec3; 2] {
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.body(body).unwrap().mesh().bounds();
    [b.min, b.max]
}

/// Once both picks are set the preview shows the real part where it lands: the part stands in for
/// itself (no ghost of where it was) and its picks are no longer lit. Cancel leaves the design
/// exactly as it was; OK makes one step that one undo takes back.
#[test]
fn the_part_moves_live_cancel_restores_it_and_ok_is_one_undo() {
    let mut h = plate_and_peg();
    let (was, revision, undo) = (bounds_of(&h, "Peg"), h.app.session.revision, h.app.session.undo.len());
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let built =
        crate::preview::compute(&h.app.session, &apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), crate::preview::colors(&h.app))
            .unwrap();
    assert_eq!(built.replaced, vec!["Peg".to_string()], "the preview stands in for the peg");
    assert!(built.scene.ghost.is_empty() && built.scene.glass.is_empty() && !built.scene.tris.is_empty(), "no ghost, no copy");
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!((bounds_of(&h, "Peg"), h.app.session.revision, h.app.session.undo.len()), (was, revision, undo), "Cancel changes nothing");
    h.app.start("solid.align");
    h.frames(2);
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_on_hole_axis(bounds_of(&h, "Peg"), [10.0, 16.0], "OK");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(bounds_of(&h, "Peg"), was, "one undo puts the peg back");
}

/// A round face onto a flat face: the round face's circle turns its axis against the face's normal
/// and its centre comes onto the face's plane along the normal, keeping where it is across it.
#[test]
fn a_round_face_onto_a_flat_face_keeps_its_place_across_it() {
    let mut h = plate_and_peg();
    pick_face(&mut h, 1, Vec3::new(104.0, 20.0, 1.0));
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (p, [min, max]) = apply_and_bound(&mut h, "Peg");
    assert!(p["from_frame"]["circle"].is_array() && p["to_face"].is_array(), "{p}");
    let (cx, cy) = ((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);
    assert!((cx - 100.0).abs() < 1e-6 && (cy - 20.0).abs() < 1e-6, "{min:?} {max:?}");
    assert!((min.z - 10.0).abs() < 1e-6 && (max.z - 16.0).abs() < 1e-6, "{min:?} {max:?}");
}

/// A vertex onto a flat face of another body: the part moves straight along the face's normal until
/// the vertex is on it, without turning.
#[test]
fn a_vertex_onto_a_flat_face_moves_along_its_normal() {
    let mut h = plate_and_peg();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, -40, 20], "body_name": "Cube"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Vertex { body: "Cube".into(), point: Vec3::new(110.0, -30.0, 20.0) }];
    pick_face(&mut h, 2, Vec3::new(10.0, 10.0, 10.0));
    let (p, [min, max]) = apply_and_bound(&mut h, "Cube");
    assert!(p["to_face"].is_array(), "{p}");
    assert_eq!([min, max], [Vec3::new(100.0, -40.0, 10.0), Vec3::new(110.0, -30.0, 20.0)], "{p}");
}

/// Align's eased move ends exactly where the feature puts the part: at 1 the eased move is the
/// feature's own, at 0 the start, and the preview, once eased, shows the part at the feature's
/// computed placement (no layer left moving it), the shown move equal to it bit for bit.
#[test]
fn the_eased_move_ends_exactly_at_the_computed_placement() {
    use solidcraft_engine::doc::{IDENTITY, rigid};
    let to = rigid(Vec3::new(30.0, -5.0, 12.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.6, 0.8), 1.3);
    let centre = Vec3::new(5.0, 5.0, 5.0);
    assert_eq!(crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 1.0), to);
    assert!(crate::dialogs_align::near_pose(&crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 0.0), &IDENTITY));
    let half = crate::dialogs_align::eased_pose(&IDENTITY, &to, centre, 0.5);
    assert!(!crate::dialogs_align::near_pose(&half, &IDENTITY) && !crate::dialogs_align::near_pose(&half, &to), "part of the way");
    let mut h = plate_and_peg();
    pick_edge(&mut h, 1, Vec3::new(104.0, 20.0, 0.0));
    pick_edge(&mut h, 2, Vec3::new(49.0, 20.0, 10.0));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let p = h.app.session.preview(&commands).unwrap();
    let want = crate::dialogs_align::world_motion(&h.app.session, &p, &commands).expect("an Align's motion");
    let mut eased = false;
    for _ in 0..200 {
        h.frames(1);
        let (easing, pose) = h.app.preview.align_ease();
        eased |= easing;
        if !easing && pose.is_some() && !h.app.preview.busy {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (easing, pose) = h.app.preview.align_ease();
    assert!(eased && !easing, "the move eased, then ended");
    assert_eq!(pose, Some(want), "shown exactly at the computed placement");
    assert!(h.app.preview.layer_shown().is_none() && h.app.preview.replaced == vec!["Peg".to_string()]);
    // The ground shadow lies under the peg there, not where it stood (#40987).
    let casts = h.app.preview.shadow_casts().expect("the preview says where its bodies are");
    assert!(casts.len() == 1 && casts[0].center().dist(Vec3::new(45.0, 20.0, 13.0)) < 1e-6, "{casts:?}");
    let moved = solidcraft_engine::doc::apply_point(&want, Vec3::new(100.0, 20.0, 0.0));
    assert!(moved.dist(Vec3::new(45.0, 20.0, 10.0)) < 1e-9, "the peg's base onto the hole's rim: {moved:?}");
}

/// A click on a face's centre, where its snap point wakes, picks the face for Align's From and
/// To: the thin side face of Gabe's cover, clicked at its centre, turns to meet the plate's front
/// face clicked at its centre, rather than sliding along it as a point would.
#[test]
fn a_face_clicked_at_its_snapped_centre_is_the_face() {
    let (s, c) = (25f64.to_radians().det_sin(), 25f64.to_radians().det_cos());
    let side = Vec3::new(180.0 - 25.0 * s, -90.0 + 25.0 * c, 82.5);
    let mut h = plate_and_cover(0.0);
    let click = |h: &mut Harness, at: Vec3, yaw: f64| {
        h.call("ui.camera", json!({"yaw": yaw, "pitch": 0.1, "target": [at.x, at.y, at.z], "distance": 150}));
        h.frames(2);
        h.step(&json!({ "move": { "world": [at.x, at.y, at.z] } })).unwrap();
        h.frames(2);
        let woken = h.app.viewport.woken.points.iter().any(|p| p.kind == solidcraft_engine::snap::SnapKind::FaceCentre && p.at.dist(at) < 1e-6);
        assert!(woken, "the face's centre is awake: {:?}", h.app.viewport.woken);
        h.step(&json!({ "click": { "world": [at.x, at.y, at.z] } })).unwrap();
        h.frames(2);
    };
    click(&mut h, side, 1.13);
    click(&mut h, Vec3::new(80.0, 0.0, 5.0), 0.0);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, .. }] if body == "Cover"), "{:?}", d.inputs[1].items);
    assert!(matches!(d.inputs[2].items.as_slice(), [Sel::Face { body, .. }] if body == "Base Plate"), "{:?}", d.inputs[2].items);
    let (p, [min, max]) = apply_and_bound(&mut h, "Cover");
    let why = format!("{min:?} {max:?} {p}");
    assert!((min.z - 80.0).abs() < 1e-6 && (max.z - 85.0).abs() < 1e-6, "{why}");
    assert!((min.y + 50.0).abs() < 1e-6 && max.y.abs() < 1e-6, "turned square to the front face: {why}");
}

/// An edge's middle snapped while the pointer is on one of the edge's faces picks that face; a
/// hole's centre stays the point it is.
#[test]
fn an_edge_middle_over_its_face_is_the_face_and_a_hole_centre_stays_a_point() {
    let mut h = plate_and_cover(0.0);
    let look = |h: &mut Harness, at: Vec3, yaw: f64, pitch: f64| {
        h.call("ui.camera", json!({"yaw": yaw, "pitch": pitch, "target": [at.x, at.y, at.z], "distance": 150}));
        h.frames(2);
    };
    let woken = |h: &Harness, kind, at: Vec3| h.app.viewport.woken.points.iter().any(|p| p.kind == kind && p.at.dist(at) < 1e-6);
    // The plate's front top edge, middle (80, 0, 10); the click just below it, on the front face.
    look(&mut h, Vec3::new(80.0, 0.0, 10.0), 0.0, 0.1);
    h.step(&json!({ "move": { "world": [80, 0, 10] } })).unwrap();
    h.frames(2);
    assert!(woken(&h, solidcraft_engine::snap::SnapKind::Middle, Vec3::new(80.0, 0.0, 10.0)), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [80, 0, 9.8] } })).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, point, .. }] if body == "Base Plate" && point.y.abs() < 1e-6),
        "{:?}",
        d.inputs[1].items
    );
    // The bore's centre on the plate's top, (80, 50, 10), woken by its rim.
    look(&mut h, Vec3::new(80.0, 50.0, 10.0), 0.0, 1.2);
    h.step(&json!({ "move": { "world": [88, 50, 10] } })).unwrap();
    h.step(&json!({ "move": { "world": [80, 59.9, 10] } })).unwrap();
    h.frames(2);
    assert!(woken(&h, solidcraft_engine::snap::SnapKind::Centre, Vec3::new(80.0, 50.0, 10.0)), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [80, 50, 10] } })).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        matches!(d.inputs[2].items.as_slice(), [Sel::Vertex { point, .. }] if point.dist(Vec3::new(80.0, 50.0, 10.0)) < 1e-6),
        "{:?}",
        d.inputs[2].items
    );
}

/// Round to round (Gabe, round 3): with both picks ends (a rim, or a flat end face for its rim)
/// the picked ends meet; with a side face on either, coaxial only, and the part keeps its place
/// along the axis. Each case both ways round (the peg onto the hole, then the plate onto the
/// peg), with Flip off and on.
#[test]
fn round_to_round_meets_at_the_ends_only_when_both_picks_are_ends() {
    // The peg's top rim is at z 6; the through hole's top rim at (45, 20, 10); a blind hole's floor
    // at (15, 20, 4).
    let peg_side = Vec3::new(104.0, 20.0, 4.0);
    let peg_rim = Vec3::new(104.0, 20.0, 6.0);
    let peg_end = Vec3::new(101.0, 21.0, 6.0);
    let hole_side = Vec3::new(49.0, 20.0, 7.0);
    let hole_rim = Vec3::new(49.0, 20.0, 10.0);
    let floor = Vec3::new(16.0, 21.0, 4.0);
    // (from, to, whether each is an edge, moved body, (x, y) the moved circle lands on, the
    // moved circle's start, and the z it must end at).
    #[allow(clippy::type_complexity)]
    let cases: [(&str, Vec3, bool, Vec3, bool, &str, Vec3, f64); 10] = [
        ("pin side -> hole side", peg_side, false, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin side -> hole rim", peg_side, false, hole_rim, true, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin rim -> hole side", peg_rim, true, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin end -> hole side", peg_end, false, hole_side, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 6.0),
        ("pin rim -> hole rim", peg_rim, true, hole_rim, true, "Peg", Vec3::new(100.0, 20.0, 6.0), 10.0),
        ("pin end -> hole end", peg_end, false, floor, false, "Peg", Vec3::new(100.0, 20.0, 6.0), 4.0),
        ("hole side -> pin side", hole_side, false, peg_side, false, "Plate", Vec3::new(45.0, 20.0, 10.0), 10.0),
        ("hole rim -> pin side", hole_rim, true, peg_side, false, "Plate", Vec3::new(45.0, 20.0, 10.0), 10.0),
        ("hole rim -> pin rim", hole_rim, true, peg_rim, true, "Plate", Vec3::new(45.0, 20.0, 10.0), 6.0),
        ("hole end -> pin end", floor, false, peg_end, false, "Plate", Vec3::new(15.0, 20.0, 4.0), 6.0),
    ];
    for (name, from, from_edge, to, to_edge, moved, start, z) in cases {
        for flip in [false, true] {
            let mut h = plate_and_peg();
            h.app.run("solid.cylinder", json!({"radius": 4, "height": 7, "base": [15, 20, 4], "operation": "cut", "targets": ["Plate"]})).unwrap();
            h.settle();
            set_flip(&mut h, flip);
            for (input, at, edge) in [(1, from, from_edge), (2, to, to_edge)] {
                if edge { pick_edge(&mut h, input, at) } else { pick_face(&mut h, input, at) }
            }
            let before = circles(&h, moved, 4.0);
            let i = before.iter().position(|c| c.0.dist(start) < 1e-6).unwrap_or_else(|| panic!("{name}: no circle at {start:?}: {before:?}"));
            let [lo, hi] = bounds_of(&h, moved);
            let (p, [min, max]) = apply_and_bound(&mut h, moved);
            let (x, y) = if moved == "Peg" { (if to == floor { 15.0 } else { 45.0 }, 20.0) } else { (100.0, 20.0) };
            let (centre, axis) = circles(&h, moved, 4.0)[i];
            let why = format!("{name}, flip {flip}: {centre:?} {axis:?} {p}");
            assert!((centre.x - x).abs() < 1e-6 && (centre.y - y).abs() < 1e-6, "on the target's axis: {why}");
            assert!(axis.x.abs() < 1e-9 && axis.y.abs() < 1e-9, "coaxial: {why}");
            assert!((centre.z - z).abs() < 1e-6, "along the axis: {why}");
            // Coaxial only, the part turns the least way (here not at all) and keeps its height;
            // Flip turns it over about the kept rim.
            if name.contains("side") {
                assert_eq!(p["coaxial"], json!(true), "{why}");
                let (lo_z, hi_z) = if flip { (2.0 * z - hi.z, 2.0 * z - lo.z) } else { (lo.z, hi.z) };
                assert!((min.z - lo_z).abs() < 1e-6 && (max.z - hi_z).abs() < 1e-6, "{min:?} {max:?}: {why}");
            } else {
                assert!(p.get("coaxial").is_none(), "{why}");
            }
        }
    }
}

/// Whether a control with this label is drawn in the open dialog.
fn labelled(h: &Harness, label: &str) -> bool {
    h.output.accesskit_update.as_ref().expect("an accessibility tree").nodes.iter().any(|(_, n)| n.label() == Some(label))
}

/// Options and Advanced start folded, and a section the user opened is open the next time Align
/// is: its state is kept by the section, not by the dialog that showed it.
#[test]
fn the_options_and_advanced_sections_start_folded_and_stay_as_left() {
    let mut h = plate_and_peg();
    assert!(!labelled(&h, "X") && !labelled(&h, "From Snap"), "fresh: Options and Advanced are folded");
    h.step(&json!({"click": {"handle": "dialog:section:Options"}})).unwrap();
    h.frames(2);
    assert!(labelled(&h, "X") && !labelled(&h, "From Snap"), "Options opened, Advanced still folded");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    h.app.start("solid.align");
    h.frames(2);
    assert!(labelled(&h, "X") && !labelled(&h, "From Snap"), "reopened: Options still open");
    h.step(&json!({"click": {"handle": "dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:section:Options"}})).unwrap();
    h.frames(2);
    crate::dialogs::cancel(&mut h.app);
    h.app.start("solid.align");
    h.frames(2);
    assert!(!labelled(&h, "X") && labelled(&h, "From Snap"), "reopened: Advanced open, Options folded again");
    assert!(!labelled(&plate_and_peg(), "X"), "fresh preferences: both folded");
}

#[test]
fn align_picks_a_covered_center_only_with_pick_through_enabled() {
    for through in [false, true] {
        let h = crate::test_support::pick_covered_plate_center("solid.align", through);
        let picked = &h.app.dialog.as_ref().unwrap().inputs[1].items;
        if through {
            assert!(
                matches!(picked.as_slice(), [Sel::Vertex { body, point }] if body == "Plate" && point.dist(Vec3::new(30., 20., 10.)) < 1e-6),
                "{picked:?}"
            );
        } else {
            assert!(matches!(picked.as_slice(), [Sel::Face { body, .. }] if body == "Cap"), "{picked:?}");
        }
    }
}

#[test]
fn align_frame_match_seats_a_keyed_tab_using_each_parts_long_edge() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"})).unwrap();
    h.app.run("solid.box", json!({"length":6,"width":12,"height":2,"corner":[17,-4,0],"body_name":"Pad"})).unwrap();
    h.app.cam.distance = 45.;
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Tab".into() }];
    pick_face(&mut h, 1, Vec3::new(4., 1., 2.));
    pick_face(&mut h, 2, Vec3::new(19., 3., 2.));
    let toggle = |h: &mut Harness| {
        h.step(&json!({"click":{"handle":"dialog:align:match"}})).unwrap();
        h.frames(2);
    };
    toggle(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.len(), 5);
    toggle(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.len(), 3);
    let ordinary = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    assert!(ordinary.get("match_axes").is_none());
    toggle(&mut h);
    pick_edge(&mut h, 3, Vec3::new(4., 0., 2.));
    pick_edge(&mut h, 4, Vec3::new(23., 3., 2.));
    h.frames(2);
    let (p, [lo, hi]) = apply_and_bound(&mut h, "Tab");
    assert_eq!(p["match_axes"], json!([true, true, true, true, true, true]));
    for key in ["from_frame", "to_frame"] {
        assert_eq!(p[key]["x"]["reference"]["type"], "edge", "{p}");
    }
    assert!(lo.dist(Vec3::new(18., -3., 2.)) < 1e-6 && hi.dist(Vec3::new(22., 7., 4.)) < 1e-6, "{lo:?} {hi:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    let before = crate::open_meshing::session_world(&h.app.session).body("Tab").unwrap().mesh().bounds();
    assert!(before.min.dist(Vec3::ZERO) < 1e-6);
}

#[test]
fn align_frame_match_uses_a_named_frame_and_holds_the_preview_on_conflict() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":4,"height":2,"body_name":"Tab"})).unwrap();
    h.app.run("joint.origin", json!({"name":"Seat","occurrence":0,"frame":{"origin":[30,10,5],"x":[0,1,0],"z":[0,0,1]}})).unwrap();
    h.settle();
    h.app.start("solid.align");
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:align:match"}})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Tab".into() }];
    d.active = 1;
    assert!(crate::pick_frame::picking(d));
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: Vec3::ZERO });
    d.pick(&h.app.session, Sel::JointOrigin { name: "Seat".into() });
    set_flip(&mut h, true);
    h.settle();
    let initial = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(initial[0].1["to_frame"], "Seat");
    // Settling doesn't wait for the preview's worker, which a busy machine starts late (#39931).
    let began = std::time::Instant::now();
    while (h.app.preview.busy || !h.app.preview.active) && h.app.preview.error.is_none() && began.elapsed().as_secs() < 120 {
        h.frames(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.preview.active, "{:?}", h.app.preview.error);
    h.app.dialog.as_mut().unwrap().extra.insert("match_axes".into(), json!([false, false, false, false, false, false]));
    h.frames(3);
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    assert!(h.app.preview.active);
    h.app.dialog.as_mut().unwrap().extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
    h.settle();
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), initial);
}

#[test]
fn align_frame_match_rejects_the_browser_target_when_the_source_face_moves_it() {
    let mut h = Harness::new();
    let c = h.app.run("component.create", json!({"name":"Beam"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":60,"body_name":"Beam"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let first = h.app.session.doc.occurrences[0].id;
    let second = h.app.run("occurrence.copy", json!({"component":c["component"],"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.start("solid.align");
    h.frames(2);
    let from = crate::dialogs::face_sel(&h.app.session, Vec3::new(45., 5., 0.)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
    d.extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
    d.inputs[1].items = vec![from];
    let origin = |id| Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[id], "O"), feature: None };
    for target in [Sel::Occurrence { path: vec![second] }, origin(second)] {
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![target];
        assert!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    }
    for target in [Sel::Occurrence { path: vec![first] }, origin(first)] {
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![target];
        assert_eq!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), vec![vec![second]]);
    }
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![origin(second)];
    assert_eq!(crate::dialogs::align_components(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(), vec![vec![second]]);
}

/// A component and a joint origin on it stand for their frame where they are now: the component
/// turned a quarter about X and moved by (50, 20, 10) carries (x, y, z) to (x, -z, y) plus that
/// move, so the origin set at (3, 4, 5) on it is at (53, 15, 14), and Z of both points along -Y.
/// The design's origin and its Z are the world's (#39314).
#[test]
fn a_component_and_a_joint_origin_are_frames_with_a_position_and_a_direction() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name":"Arm", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Arm"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let arm = h.app.session.doc.occurrences[0].id;
    let seat = json!({"name":"Seat","occurrence":arm,"frame":{"origin":[3,4,5],"x":[1,0,0],"z":[0,0,1]}});
    h.app.run("joint.origin", seat).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":arm,"axis":[1,0,0],"angle":"90 deg","origin":[0,0,0]})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":arm,"translate":[50,20,10]})).unwrap();
    let input = crate::selection::SelInput::frame("From");
    let origin = |key: &str| Sel::ConstructionPoint { name: key.into(), feature: None };
    let at_component = (Vec3::new(50., 20., 10.), Vec3::new(0., -1., 0.));
    for (pick, (at, z), path) in [
        (Sel::Occurrence { path: vec![arm] }, at_component, Some(vec![arm])),
        (origin(&solidcraft_engine::origins::key(&[arm], "O")), at_component, Some(vec![arm])),
        (Sel::JointOrigin { name: "Seat".into() }, (Vec3::new(53., 15., 14.), Vec3::new(0., -1., 0.)), Some(vec![arm])),
        (Sel::Vertex { body: String::new(), point: Vec3::ZERO }, (Vec3::ZERO, Vec3::new(0., 0., 1.)), None),
    ] {
        let s = &h.app.session;
        let p = crate::pick_frame::reference(&h.app, &input, &pick).unwrap();
        let place = s.joint_origin_for_alignment(&p).unwrap();
        let m = solidcraft_engine::doc::joints::resolve_for_align(&s.placed_document(), &s.model.state(), &place, true).unwrap();
        let v = |[x, y, z, _]: [f64; 4]| Vec3::new(x, y, z);
        assert!(v(m[3]).dist(at) < 1e-9, "{pick:?}: {:?}", m[3]);
        assert!(v(m[2]).dist(z) < 1e-9 && v(m[0]).dist(Vec3::new(1., 0., 0.)) < 1e-9, "{pick:?}: {m:?}");
        assert_eq!(crate::pick_frame::owner(s, &pick), path, "{pick:?}");
    }
}

/// A sketch line has no centre that Align could read, for components and for bodies alike, so From
/// and To leave it as a joint's sides do (#39314). The design's axis stays a pick.
#[test]
fn frames_leave_a_sketch_line_for_bodies_too() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[20,0],[30,0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let line = Hit::SketchCurve { sketch, id: "l1".into(), straight: true, point: Vec3::new(25., 0., 0.), ink_frame: None };
    for command in ["solid.align", "occurrence.align"] {
        let mut d = Dialog::for_command(&h.app, command).unwrap();
        crate::dialogs_align::frames::configure(&mut d, true);
        for i in [1, 2] {
            d.active = i;
            assert_eq!(d.candidate(&h.app.session, &line), None, "{command}: {}", d.inputs[i].label);
            let axis = Hit::Axis { name: "X".into(), feature: None };
            assert!(d.candidate(&h.app.session, &axis).is_some(), "{command}: {}", d.inputs[i].label);
        }
    }
}

/// A sketch circle, an arc and an ellipse are their centre in From and To for bodies, as Align reads
/// them: (20, 0), (40, 0) and (60, 0) on XY. A spline has no centre (#39314).
#[test]
fn frames_take_a_sketch_circle_as_its_centre_for_bodies() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":8,"height":6})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let mut drawn = |command: &str, params| h.app.run(command, params).unwrap()["curves"][0].as_str().unwrap().to_owned();
    let circle = drawn("sketch.circle.center", json!({"center":[20,0],"radius":5}));
    let arc = drawn("sketch.arc.center_point", json!({"center":[40,0],"start":[45,0],"sweep":90}));
    let ellipse = drawn("sketch.ellipse", json!({"center":[60,0],"major":[66,0],"minor_radius":3}));
    let spline = drawn("sketch.spline.fit_point", json!({"points":[[80,0],[85,5],[90,0]]}));
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = Dialog::for_command(&h.app, "solid.align").unwrap();
    crate::dialogs_align::frames::configure(&mut d, true);
    let s = &h.app.session;
    for i in [1, 2] {
        for (id, x) in [(&circle, 20.), (&arc, 40.), (&ellipse, 60.)] {
            // A pick steps on to the next field.
            d.active = i;
            let hit = Hit::SketchCurve { sketch, id: id.clone(), straight: false, point: Vec3::new(x + 5., 0., 0.), ink_frame: None };
            let pick = d.candidate(s, &hit).unwrap_or_else(|| panic!("{} leaves {id}", d.inputs[i].label));
            d.inputs[i].items.clear();
            d.pick(s, pick.clone());
            assert_eq!(d.inputs[i].items, std::slice::from_ref(&pick), "{id}");
            let m = crate::pick_frame::world(&h.app, &d.inputs[i], &pick).unwrap();
            assert!(Vec3::new(m[3][0], m[3][1], m[3][2]).dist(Vec3::new(x, 0., 0.)) < 1e-9, "{id}: {m:?}");
        }
        d.active = i;
        let hit = Hit::SketchCurve { sketch, id: spline.clone(), straight: false, point: Vec3::new(85., 5., 0.), ink_frame: None };
        assert_eq!(d.candidate(s, &hit), None, "a spline has no centre");
        d.inputs[i].items.clear();
        d.pick(s, Sel::SketchCurve { id: spline.clone(), sketch: Some(sketch) });
        assert_eq!(d.inputs[i].items, [], "a spline has no centre");
    }
}

/// Component `name` (a box of the size `dims`, and a second one, 2 x 2 x 2 at (20, 0, 0)) with the
/// sketch point `p` at (3, 4) and a construction point at (3, 4, 5). Gives its placement and what
/// the pointer finds on the sketch point and on the construction point.
fn part_with_points(h: &mut Harness, name: &str, dims: [f64; 3]) -> (u64, [Hit; 2]) {
    h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap();
    let [length, width, height] = dims;
    h.app.run("solid.box", json!({"length": length, "width": width, "height": height, "body_name": name})).unwrap();
    let pin = json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0], "body_name": format!("{name} pin")});
    h.app.run("solid.box", pin).unwrap();
    let hits = points_on(h, name);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    (h.app.session.doc.occurrences.last().unwrap().id, hits)
}

/// The sketch point `p` at (3, 4) and the construction point `<name> point` at (3, 4, 5) in the
/// active component, as the pointer finds them.
fn points_on(h: &mut Harness, name: &str) -> [Hit; 2] {
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point": [3, 4], "id": "p"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let point = json!({"point": {"point": [3, 4, 5]}, "name": format!("{name} point")});
    let feature = h.app.run("construct.point.vertex", point).unwrap()["feature"].as_u64();
    [Hit::SketchPoint { sketch, id: "p".into(), at: cad_values::Vec2::ZERO }, Hit::ConstructionPoint { name: format!("{name} point"), feature }]
}

/// Turns placement `id` a quarter about X and moves it by (50, 20, 10): it carries (x, y, z) to
/// (x, -z, y) plus that move, so its sketch point (3, 4, 0) is at (53, 20, 14) and its
/// construction point (3, 4, 5) at (53, 15, 14).
fn turn_and_move(h: &mut Harness, id: u64) -> [Vec3; 2] {
    h.app.run("occurrence.move", json!({"occurrence": id, "axis": [1, 0, 0], "angle": "90 deg", "origin": [0, 0, 0]})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": id, "translate": [50, 20, 10]})).unwrap();
    [Vec3::new(53.0, 20.0, 14.0), Vec3::new(53.0, 15.0, 14.0)]
}

/// Hands `hit` to input `input`, as a click in the view does.
fn pick_hit(h: &mut Harness, input: usize, hit: &Hit) {
    let d = h.app.dialog.as_mut().unwrap();
    d.active = input;
    let sel = d.candidate(&h.app.session, hit).unwrap_or_else(|| panic!("input {input} takes {hit:?}"));
    d.pick(&h.app.session, sel);
}

/// Bodies land on a sketch point or a construction point where its part shows it. Bodies of the
/// part follow the point itself (#6257, #39319). Another part's point, and one of a part placed
/// more than once, has no frame to follow and counts as the place.
#[test]
fn bodies_align_onto_a_point_where_its_placed_part_shows_it() {
    let mut h = Harness::new();
    let (arm, hits) = part_with_points(&mut h, "Arm", [10.0, 8.0, 6.0]);
    let shown = turn_and_move(&mut h, arm);
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Block"})).unwrap();
    h.settle();
    for (hit, at) in hits.iter().zip(shown) {
        h.app.start("solid.align");
        h.frames(2);
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Vertex { body: "Block".into(), point: Vec3::new(100.0, 0.0, 0.0) }];
        pick_hit(&mut h, 2, hit);
        let (p, [min, _]) = apply_and_bound(&mut h, "Block");
        assert!(p.get("to_frame").is_none() && min.dist(at) < 1e-9, "{hit:?}: {min:?} {p}");
        h.app.run("edit.undo", json!({})).unwrap();
        // The part's own second box, (20, 0, 0) to (22, 2, 2) in it: its corner comes to the point,
        // and it stays turned with the part. The box is 2 along X, -Y and Z from there.
        h.app.start("solid.align");
        h.frames(2);
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Vertex { body: "Arm pin".into(), point: Vec3::new(70.0, 20.0, 10.0) }];
        pick_hit(&mut h, 2, hit);
        let (p, [min, max]) = apply_and_bound(&mut h, "Arm pin");
        let frame = match hit {
            Hit::SketchPoint { sketch, .. } => json!({"sketch": sketch, "point": "p"}),
            Hit::ConstructionPoint { feature, .. } => json!({"construct_point": feature.unwrap().to_string()}),
            other => panic!("not a point: {other:?}"),
        };
        assert_eq!(p["to_frame"], frame, "{p}");
        assert!(min.dist(at - Vec3::new(0.0, 2.0, 0.0)) < 1e-9 && max.dist(at + Vec3::new(2.0, 0.0, 2.0)) < 1e-9, "{hit:?}: {min:?} {max:?}");
        // Match frames keeps the pick, and the bodies still follow the point.
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.start("solid.align");
        h.frames(2);
        let d = h.app.dialog.as_mut().unwrap();
        crate::dialogs_align::frames::configure(d, true);
        d.extra.insert("match_axes".into(), json!([true, true, true, true, true, true]));
        d.inputs[1].items = vec![Sel::Vertex { body: "Arm pin".into(), point: Vec3::new(70.0, 20.0, 10.0) }];
        pick_hit(&mut h, 2, hit);
        let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert_eq!(p["to_frame"], frame, "{p}");
    }
    // Placed twice, at the origin and 40 further along X, the part's points are at (3, 4, 0) and
    // (3, 4, 5), and the copy's sketch point at (43, 4, 0).
    let mut h = Harness::new();
    let (post, [sketch, construction]) = part_with_points(&mut h, "Post", [10.0, 10.0, 60.0]);
    let copy = h.app.run("occurrence.copy", json!({"occurrence": post, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Block"})).unwrap();
    h.settle();
    let Hit::SketchPoint { sketch: id, .. } = sketch else { panic!("a sketch point") };
    let placed = Hit::PlacedSketchPoint { sketch: id, id: "p".into(), path: vec![copy], at: Vec3::ZERO };
    for (hit, at) in [(sketch, Vec3::new(3.0, 4.0, 0.0)), (construction, Vec3::new(3.0, 4.0, 5.0)), (placed, Vec3::new(43.0, 4.0, 0.0))] {
        h.app.start("solid.align");
        h.frames(2);
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Vertex { body: "Block".into(), point: Vec3::new(100.0, 0.0, 0.0) }];
        pick_hit(&mut h, 2, &hit);
        let (_, [min, _]) = apply_and_bound(&mut h, "Block");
        assert!(min.dist(at) < 1e-9, "{hit:?}: {min:?}");
        h.app.run("edit.undo", json!({})).unwrap();
    }
}

/// Components take sketch points and construction points too, from the model and in the Assemble
/// Mode tab, which still leaves out the snap points (#39319). With no component picked, the part
/// the From point belongs to moves, and it is no target for itself.
#[test]
fn components_align_by_sketch_and_construction_points() {
    for command in ["solid.align", "occurrence.align"] {
        let mut h = Harness::new();
        let (arm, targets) = part_with_points(&mut h, "Arm", [10.0, 8.0, 6.0]);
        let shown = turn_and_move(&mut h, arm);
        // Foot stands 30 higher: its construction point is at (3, 4, 35), its sketch point at
        // (3, 4, 30).
        let (foot, sources) = part_with_points(&mut h, "Foot", [4.0, 4.0, 4.0]);
        h.app.run("occurrence.move", json!({"occurrence": foot, "translate": [0, 0, 30]})).unwrap();
        h.settle();
        for ((from, start), (to, end)) in sources.iter().zip([Vec3::new(3.0, 4.0, 30.0), Vec3::new(3.0, 4.0, 35.0)]).zip(targets.iter().zip(shown)) {
            h.app.session.selection = if command == "solid.align" { vec![Sel::Occurrence { path: vec![foot] }] } else { Vec::new() };
            h.app.start(command);
            h.frames(2);
            let d = h.app.dialog.as_mut().unwrap();
            // Match frames takes every kind a frame can be, again but for the tab's snap points,
            // and leaves the plain kinds as they were when it is switched off.
            let left_out = if command == "solid.align" { 0 } else { crate::selection::SNAP_POINTS };
            let plain = d.inputs[1].accept;
            assert_eq!(plain & crate::selection::POINT_PICKS, crate::selection::POINT_PICKS & !left_out, "{command}");
            crate::dialogs_align::frames::configure(d, true);
            assert_eq!([1, 2].map(|i| d.inputs[i].accept), [crate::selection::FRAME_PICKS & !left_out; 2], "{command}");
            crate::dialogs_align::frames::configure(d, false);
            assert_eq!([1, 2].map(|i| d.inputs[i].accept), [plain; 2], "{command}");
            pick_hit(&mut h, 1, from);
            pick_hit(&mut h, 2, to);
            let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
            assert_eq!((cmd.as_str(), &p["paths"]), ("occurrence.align", &json!([[foot]])), "{p}");
            h.app.run(&cmd, p.clone()).unwrap();
            // Two points turn nothing: Foot's box, 4 x 4 x 4 from (0, 0, 30), moves by their offset.
            let min = crate::open_meshing::session_world(&h.app.session).body("Foot").unwrap().mesh().bounds().min;
            assert!(min.dist(Vec3::new(0.0, 0.0, 30.0) + end - start) < 1e-9, "{from:?} {to:?}: {min:?} {p}");
            h.app.run("edit.undo", json!({})).unwrap();
            pick_hit(&mut h, 2, from);
            let refused = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
            assert_eq!(refused, solidcraft_ui_text::tr_by_id("ui.align_faces_same_part"));
        }
    }
}

/// A sketch point selected before Align opens is its From pick, on the part itself and on a copy of
/// it, as a click on it in the field is, and a second one is the To pick. So also on the Assemble
/// Mode tab, whose fields take no snap points (#39319).
#[test]
fn align_starts_with_the_sketch_points_selected_before_it() {
    let mut h = Harness::new();
    // The part stands at the origin and its copy 40 further along X, and so do their points.
    let (foot, [point, _]) = part_with_points(&mut h, "Foot", [4.0, 4.0, 4.0]);
    let copy = h.app.run("occurrence.copy", json!({"occurrence": foot, "translate": [40, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.settle();
    let Hit::SketchPoint { sketch, .. } = point else { panic!("a sketch point") };
    let placed = Hit::PlacedSketchPoint { sketch, id: "p".into(), path: vec![copy], at: Vec3::ZERO };
    for command in ["solid.align", "occurrence.align"] {
        for (from, to, moves, at) in [(&placed, &point, copy, 0.0), (&point, &placed, foot, 40.0)] {
            let [first, second] = [from, to].map(|hit| crate::viewport::candidate(&h.app, std::slice::from_ref(hit)).unwrap().1);
            h.app.session.selection = vec![first.clone()];
            h.app.start(command);
            h.frames(2);
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(d.active, 2, "{command} {from:?}: To is next");
            assert!(d.inputs[0].items.is_empty() && d.inputs[2].items.is_empty(), "{command} {from:?}");
            let opened = d.inputs[1].items.clone();
            pick_hit(&mut h, 1, from);
            assert_eq!(opened, h.app.dialog.as_ref().unwrap().inputs[1].items, "{command} {from:?}: as a click there");
            h.app.dialog = None;
            if command == "solid.align" {
                continue;
            }
            h.app.session.selection = vec![first, second];
            h.app.start(command);
            h.frames(2);
            let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
            assert_eq!((cmd.as_str(), &p["paths"]), ("occurrence.align", &json!([[moves]])), "{p}");
            h.app.dialog = None;
            h.app.run(&cmd, p).unwrap();
            assert!((h.app.session.occurrence_placement(&[moves]).unwrap().world[3][0] - at).abs() < 1e-9, "{from:?}");
            h.app.run("edit.undo", json!({})).unwrap();
        }
    }
}

/// A subassembly's own sketch point or construction point moves the subassembly, though its only
/// bodies are in the part inside it: from the model, and in Assemble mode under every Drag choice,
/// where a point of the part itself moves what a face of it moves (#39319). With the subassembly
/// active its own points are on nothing that can move from the model, as a face of a body of its own
/// is. Assemble mode does not go by the active component.
#[test]
fn a_subassemblys_own_point_moves_it_and_not_the_part_inside() {
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name": "Unit", "grounded": false})).unwrap();
    let [component, unit] = ["component", "occurrence"].map(|key| made[key].as_u64().unwrap());
    let own = points_on(&mut h, "Unit");
    let (arm, inside) = part_with_points(&mut h, "Arm", [10.0, 8.0, 6.0]);
    let (foot, [_, target]) = part_with_points(&mut h, "Foot", [4.0, 4.0, 4.0]);
    // Unit stands 30 higher, its points and Arm's at (3, 4, 30) and (3, 4, 35), and Foot 50 along
    // X, its construction point at (53, 4, 5).
    h.app.run("occurrence.move", json!({"occurrence": unit, "translate": [0, 0, 30]})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": foot, "translate": [50, 0, 0]})).unwrap();
    assert_eq!(h.app.session.doc.first_placed_path(h.app.session.doc.occurrences.iter().find(|o| o.id == arm).unwrap().component), [unit, arm]);
    h.settle();
    let align = |h: &mut Harness, from: &Hit, cumulative: bool| {
        h.app.session.selection.clear();
        h.app.start("occurrence.align");
        h.frames(2);
        if cumulative {
            align_click(h, "Cumulative snap");
        }
        pick_hit(h, 1, from);
        pick_hit(h, 2, &target);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap());
        h.app.dialog = None;
        commands.map(|mut commands| commands.remove(0))
    };
    let at = |h: &Harness, path: &[u64]| {
        let [x, y, z, _] = h.app.session.occurrence_placement(path).unwrap().world[3];
        Vec3::new(x, y, z)
    };
    for scope in [None, Some("assembly"), Some("subassembly"), Some("joint")] {
        if let Some(scope) = scope {
            if !h.app.session.assembling() {
                h.app.run("assemble.begin", json!({})).unwrap();
            }
            h.app.run("assembly.drag_scope", json!({"scope": scope})).unwrap();
        }
        let part_alone = matches!(scope, Some("subassembly" | "joint"));
        for (hits, path) in [(&own, vec![unit]), (&inside, if part_alone { vec![unit, arm] } else { vec![unit] })] {
            for (from, end) in hits.iter().zip([Vec3::new(50.0, 0.0, 5.0), Vec3::new(50.0, 0.0, 0.0)]) {
                // Cumulative snap moves the same placement to the same place, by its matrix.
                for (cumulative, command) in [(false, "occurrence.align"), (true, "occurrence.move")] {
                    let (cmd, p) = align(&mut h, from, cumulative).unwrap();
                    let moved = if cumulative { json!([p["path"]]) } else { p["paths"].clone() };
                    assert_eq!((cmd.as_str(), moved), (command, json!([path])), "{scope:?} {from:?}: {p}");
                    h.app.run(&cmd, p).unwrap();
                    assert!(at(&h, &[unit, arm]).dist(end) < 1e-9, "{scope:?} {from:?} {cmd}: {:?}", at(&h, &[unit, arm]));
                    let stands = if path.len() == 1 { end } else { Vec3::new(0.0, 0.0, 30.0) };
                    assert!(at(&h, &[unit]).dist(stands) < 1e-9, "{scope:?} {from:?} {cmd}: {:?}", at(&h, &[unit]));
                    h.app.run("edit.undo", json!({})).unwrap();
                }
            }
        }
        h.app.run("component.activate", json!({"component": component, "occurrence": unit, "path": [unit]})).unwrap();
        for from in &own {
            let p = align(&mut h, from, false).map(|(_, p)| p);
            match scope {
                None => assert_eq!(p.unwrap_err(), solidcraft_ui_text::tr_by_id("ui.align_faces_not_a_part"), "{from:?}"),
                Some(_) => assert_eq!(p.unwrap()["paths"], json!([[unit]]), "{scope:?} {from:?}"),
            }
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
}
