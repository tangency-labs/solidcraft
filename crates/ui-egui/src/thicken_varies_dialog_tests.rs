//! Thicken's "Varies across the surface" in its window (#34045): the switch, its two places and the
//! thickness at the end, what they send, and a saved wedge through Edit Feature, turned off too.
//!
//! The sheet: 20 x 20 on z = 0. From 2 at x = 0 to 4 at x = 20 its wall holds 20 * 20 * 3 = 1200 mm³.
use crate::dialogs::{Dialog, Kind, apply_commands};
use crate::dialogs_surface::{Surf, THICKEN_FACES};
use crate::scenario::{Harness, rect_of};
use crate::varying_places::{END_POINT, START_POINT, places};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

const SWITCH: &str = "ui.varies_across_sheet";

fn harness(commands: &[(&str, Value)]) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (command, params) in commands {
        h.app.run(command, params.clone()).unwrap();
    }
    h.app.session.selection.clear();
    h.frames(4);
    h
}

fn flat_sheet() -> Harness {
    harness(&[
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
        ("solid.box", json!({"corner":[40,0,0],"length":20,"width":20,"height":10,"body_name":"Block"})),
    ])
}

/// Opens the window on `picks`, at 2 mm.
fn open_on(h: &mut Harness, picks: Vec<Sel>) {
    h.app.session.selection = picks;
    h.app.start("surface.thicken");
    h.frames(2);
    *values(h).0 = "2 mm".into();
    h.frames(2);
}

fn body(name: &str) -> Sel {
    Sel::Body { name: name.into() }
}

fn dialog(h: &mut Harness) -> &mut Dialog {
    h.app.dialog.as_mut().expect("the window is open")
}

/// The open window's Thickness, its switch and its thickness at the end.
fn values(h: &mut Harness) -> (&mut String, &mut bool, &mut String) {
    match &mut dialog(h).kind {
        Kind::Surface(Surf::Thicken { thickness, varies, end, .. }) => (thickness, varies, end),
        other => panic!("{other:?}"),
    }
}

fn shown(row: &str) -> bool {
    rect_of(&format!("dialog:row:{row}")).is_some()
}

fn pick_place(h: &mut Harness, label: &str, point: Vec3) {
    let input = dialog(h).inputs.iter_mut().find(|i| i.label == label).expect("the point's box");
    input.items = vec![Sel::Vertex { body: String::new(), point }];
    h.frames(2);
}

fn click_switch(h: &mut Harness) {
    h.step(&json!({"click": {"handle": format!("dialog:{SWITCH}")}})).unwrap();
    h.frames(2);
}

/// Turns the switch on, with its two places and the thickness at the end.
fn vary(h: &mut Harness, start: Vec3, end: Vec3, size: &str) {
    click_switch(h);
    assert!(*values(h).1, "the switch is on");
    assert_eq!(crate::scenario::count_of("dialog:unplaced_picks"), Some(0.0), "a pick box no control drew");
    pick_place(h, START_POINT, start);
    pick_place(h, END_POINT, end);
    *values(h).2 = size.into();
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

fn saved(h: &Harness) -> Value {
    serde_json::to_value(&h.app.session.doc.features.last().unwrap().kind).unwrap()
}

fn edit_last(h: &mut Harness) {
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
}

/// The volume of the body made last.
fn volume_is(h: &Harness, want: f64, when: &str) {
    let state = h.app.session.world_state().unwrap();
    let got = solidcraft_engine::kernel::measure(&state.bodies.last().unwrap().body).unwrap().volume;
    assert!((got - want).abs() < 1e-6 * want, "{when}: {got}, not {want}");
}

const AT_0: Vec3 = Vec3::new(0.0, 0.0, 0.0);
const AT_20: Vec3 = Vec3::new(20.0, 0.0, 0.0);

/// A wedge from 2 to 4 is made and opens as saved; OK without a change keeps it. Turned off with the
/// same Thickness it is 2 everywhere (800) and stays so: the command would keep the saved wedge for a
/// plain 2, so the window says 2 at both saved places. Changed and turned off it is 5 (2000).
#[test]
fn a_thickness_varies_and_is_turned_off_again() {
    let at = |a: &str, b: &str| json!({"sizes": [{"at": [0.0, 0.0, 0.0], "size": a}, {"at": [20.0, 0.0, 0.0], "size": b}]});
    for (thickness, volume) in [("2 mm", 800.0), ("5 mm", 2000.0)] {
        let mut h = flat_sheet();
        open_on(&mut h, vec![body("Sheet")]);
        let plain = sent(&h);
        assert_eq!(plain["thickness"], "2 mm");
        vary(&mut h, AT_0, AT_20, "4 mm");
        let mut expected = plain;
        expected["thickness"] = at("2 mm", "4 mm");
        assert_eq!(sent(&h), expected, "the rows change the thickness only");
        ok(&mut h);
        volume_is(&h, 1200.0, "from 2 to 4");
        let was = saved(&h);

        edit_last(&mut h);
        assert_eq!(crate::scenario::count_of("dialog:unplaced_picks"), Some(0.0), "a pick box no control drew");
        assert!(*values(&mut h).1 && values(&mut h).2 == "4 mm");
        assert_eq!(sent(&h)["thickness"], "2 mm", "unchanged: the saved start alone, which keeps the rest");
        ok(&mut h);
        assert_eq!(saved(&h), was, "OK without a change keeps the feature");

        edit_last(&mut h);
        click_switch(&mut h);
        assert!(!shown("ui.thickness_at_end"));
        for no_length in ["", "2 mm +"] {
            *values(&mut h).0 = no_length.into();
            h.frames(2);
            assert_eq!(sent(&h)["thickness"], no_length, "the message is about the Thickness");
        }
        *values(&mut h).0 = thickness.into();
        h.frames(2);
        assert_eq!(sent(&h)["thickness"], at(thickness, thickness));
        ok(&mut h);
        volume_is(&h, volume, thickness);
        assert!(saved(&h).get("varying").is_none());
        edit_last(&mut h);
        assert!(!*values(&mut h).1, "turned off, it stays off");
        assert_eq!(sent(&h)["thickness"], thickness);
    }
}

/// Clicked in the view, the first point is the start and the next the end, whether a surface or a
/// solid's face is thickened: the click between them does not go to the pick box left empty above.
/// One more click moves the end. The view is zoomed in on the face, as a person picks its corners: from
/// far off, the Thickness box beside the middle of the sheet lies over the corner to its right.
#[test]
fn two_clicks_in_the_view_are_the_start_and_the_end() {
    let sheet = [
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
    ];
    let block = [("solid.box", json!({"corner":[0,0,0],"length":20,"width":20,"height":10,"body_name":"Block"}))];
    for (commands, solid, z) in [(&sheet[..], false, 0.0), (&block[..], true, 10.0)] {
        let mut h = harness(commands);
        h.step(&json!({"call":"ui.view","params":{"view":"iso"}})).unwrap();
        (h.app.cam.target, h.app.cam.distance) = (Vec3::new(10.0, 10.0, z), 60.0);
        let top = || crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 10.0, z)).expect("the block's top");
        let pick = if solid { top() } else { body("Sheet") };
        open_on(&mut h, vec![pick]);
        let surfaces = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs[..2].iter().map(|i| i.items.clone()).collect::<Vec<_>>();
        let was = surfaces(&h);
        click_switch(&mut h);
        let corners = [Vec3::new(0.0, 0.0, z), Vec3::new(20.0, 0.0, z), Vec3::new(20.0, 20.0, z)];
        for (clicks, corner) in corners.into_iter().enumerate() {
            let world = json!({"world": [corner.x, corner.y, corner.z]});
            let [x, y] = h.at(&world).unwrap();
            let over = h.ctx.layer_id_at(egui::pos2(x as f32, y as f32)).filter(|layer| Some(*layer) != h.app.viewport.layer);
            assert_eq!(over, None, "click {clicks}: a window or a box lies over the corner at {x}, {y}");
            h.step(&json!({"click": world})).unwrap();
            h.frames(2);
            let inputs = &h.app.dialog.as_ref().unwrap().inputs;
            assert_eq!(surfaces(&h), was, "click {clicks} changes no surface: {inputs:?}");
            if clicks == 0 {
                continue;
            }
            let at = places(&h.app.session, inputs).unwrap_or_else(|| panic!("a start and an end after click {clicks}: {inputs:?}"));
            assert!(at[0].dist(corners[0]) < 1e-6 && at[1].dist(corner) < 1e-6, "click {clicks}: {at:?}");
            for tag in ["start", "end"] {
                assert!(rect_of(&format!("viewport:thickness:{tag}")).is_some(), "{tag} is marked in the view");
            }
        }
    }
}

/// The switch shows for flat surfaces and flat faces of solids, not with nothing picked or on a bent
/// surface; while it is on it stays, so that it can be turned off. A missing place is asked for.
#[test]
fn the_switch_shows_for_flat_picks_only() {
    let mut h = harness(&[
        ("sketch.create", json!({"plane":"XY","name":"S"})),
        ("sketch.line", json!({"points":[[0,0],[20,0],[20,20]],"ids":["l0","l1"]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch":"S","curves":["l0","l1"],"distance":10,"body_name":"L"})),
    ]);
    h.app.start("surface.thicken");
    h.frames(2);
    assert!(!shown(SWITCH), "nothing picked");
    h.app.dialog = None;
    open_on(&mut h, vec![body("L")]);
    assert!(!shown(SWITCH), "two walls square to each other");
    *values(&mut h).1 = true;
    h.frames(2);
    assert!(shown(SWITCH), "on, it stays to be turned off");

    let mut h = flat_sheet();
    open_on(&mut h, vec![body("Sheet")]);
    assert!(shown(SWITCH));
    click_switch(&mut h);
    assert!(shown("ui.thickness_at_end"));
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "no places picked yet");
    h.app.dialog = None;
    let top = crate::dialogs::face_sel(&h.app.session, Vec3::new(50.0, 10.0, 10.0)).expect("the block's top");
    open_on(&mut h, vec![top]);
    assert!(dialog(&mut h).inputs.iter().any(|i| i.label == THICKEN_FACES && i.items.len() == 1));
    assert!(shown(SWITCH), "a flat face of a solid");
}

/// In a part moved and turned, the places are picked and shown where the model is.
#[test]
fn the_places_are_where_a_moved_part_is() {
    // The part's (x, y, z) is shown at (z + 20, y + 30, 40 - x).
    let (start, end) = (Vec3::new(20.0, 30.0, 40.0), Vec3::new(20.0, 30.0, 20.0));
    let mut h = harness(&[
        ("component.create", json!({"name":"Part","grounded":false})),
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
        ("occurrence.move", json!({"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"})),
    ]);
    let sheet = h.app.session.world_state().unwrap().bodies[0].name.clone();
    open_on(&mut h, vec![body(&sheet)]);
    vary(&mut h, start, end, "4 mm");
    ok(&mut h);
    volume_is(&h, 1200.0, "from 2 to 4");
    edit_last(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    let at = places(&h.app.session, &d.inputs).expect("two places");
    assert!(at[0].dist(start) < 1e-6 && at[1].dist(end) < 1e-6, "{at:?}");
    assert_eq!(sent(&h)["thickness"], "2 mm");
    ok(&mut h);
    volume_is(&h, 1200.0, "OK without a change");
}

/// A new window with remembered values has the last Thickness, and not the places it varied between.
#[test]
fn the_places_are_not_remembered() {
    let mut h = flat_sheet();
    h.app.preferences.remember_dialog_values = true;
    open_on(&mut h, vec![body("Sheet")]);
    *values(&mut h).0 = "1 mm".into();
    vary(&mut h, AT_0, AT_20, "3 mm");
    ok(&mut h);
    h.app.session.selection = vec![body("Sheet")];
    h.app.start("surface.thicken");
    h.frames(2);
    let (thickness, varies, end) = values(&mut h);
    assert_eq!((thickness.as_str(), *varies, end.as_str()), ("1 mm", false, ""));
}

/// Every size the window holds is a length in the design's unit, the saved copies too; an empty
/// thickness at the end is none.
#[test]
fn the_sizes_are_lengths_and_an_empty_end_is_not() {
    let count = |h: &Harness| {
        let mut kind = h.app.dialog.as_ref().unwrap().kind.clone();
        crate::length_input::fields(&h.app.session.doc, &mut kind).len()
    };
    let mut h = flat_sheet();
    open_on(&mut h, vec![body("Sheet")]);
    vary(&mut h, AT_0, AT_20, "");
    assert_eq!(count(&h), 1);
    *values(&mut h).2 = "4 mm".into();
    h.frames(2);
    assert_eq!(count(&h), 2);
    ok(&mut h);
    edit_last(&mut h);
    assert_eq!(count(&h), 4);
}
