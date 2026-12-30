//! The surface tools' handles in the model (#41263): what a pull of each makes, in a new feature
//! and in Edit Feature, where it stops, and what Esc, Undo and a parameter's name do to it.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;

use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::pulled_params::{Field, text};
use crate::scenario::{Harness, handle_at};

const TO_X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

/// A flat surface of 40 × 30 mm on the XY plane, `Sheet`, seen from the front right.
fn sheet() -> Harness {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Outline"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "Outline", "body_name": "Sheet"})).unwrap();
    look(&mut h, "iso");
    h
}

fn look(h: &mut Harness, view: &str) {
    for view in [view, "fit"] {
        h.step(&json!({"call": "ui.view", "params": {"view": view}})).unwrap();
    }
    h.settle();
}

/// Look from `view` at `target` from `distance` mm away: a handle can stand well outside the picks.
fn look_at(h: &mut Harness, view: &str, target: [f64; 3], distance: f64) {
    look(h, view);
    h.step(&json!({"call": "ui.camera", "params": {"target": target, "distance": distance}})).unwrap();
    h.settle();
}

fn world(p: Vec3) -> Value {
    json!({"world": [p.x, p.y, p.z]})
}

/// Where a world point is on screen.
fn screen(h: &mut Harness, p: Vec3) -> [f64; 2] {
    h.at(&world(p)).unwrap()
}

/// The window of `command` with the edge at `edge` picked in the view.
fn start(h: &mut Harness, command: &str, edge: Vec3, set: impl FnOnce(&mut Surf)) {
    h.step(&json!({"start": command})).unwrap();
    h.step(&json!({"click": world(edge)})).unwrap();
    h.settle();
    let d = h.app.dialog.as_mut().expect("the window");
    assert_eq!(d.inputs[0].items.len(), 1, "the edge is picked: {:?}", d.inputs[0].items);
    let Kind::Surface(k) = &mut d.kind else { panic!("a surface tool's window: {:?}", d.kind) };
    set(k);
    h.settle();
}

/// A value without the zeros a pull writes behind the point: `10.00 mm` is `10 mm`.
fn short(text: &str) -> String {
    match text.rsplit_once(' ') {
        Some((number, unit)) if number.contains('.') => format!("{} {unit}", number.trim_end_matches('0').trim_end_matches('.')),
        _ => text.to_string(),
    }
}

/// The text of `field` in the open window, [`short`].
fn shown(h: &Harness, field: Field) -> String {
    short(text(h.app.dialog.as_ref().expect("the window"), field).expect("the field"))
}

/// The number of `field`, without its unit.
fn number(h: &Harness, field: Field) -> f64 {
    let text = shown(h, field);
    text.split([' ', '°']).next().unwrap_or_default().parse().unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// Whether the last frame drew the handle `name`.
fn drawn(h: &mut Harness, name: &str) -> bool {
    h.frames(1);
    handle_at(name).is_some()
}

/// The grip of the arrow, and the screen point that pulls it as far as `by` goes in the model at
/// `at`.
fn pull_points(h: &mut Harness, at: Vec3, by: Vec3) -> ([f64; 2], [f64; 2]) {
    h.frames(1);
    let tip = h.at(&json!({"handle": "arrow"})).unwrap_or_else(|e| panic!("the arrow: {e}"));
    let (from, to) = (screen(h, at), screen(h, at + by));
    (tip, [tip[0] + to[0] - from[0], tip[1] + to[1] - from[1]])
}

fn pull(h: &mut Harness, at: Vec3, by: Vec3) {
    let (from, to) = pull_points(h, at, by);
    h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
    h.settle();
}

/// Turn the handle `name` through the world points `through`, from where it stands.
fn turn(h: &mut Harness, name: &str, through: &[Vec3]) {
    h.frames(1);
    let mut points = vec![json!({"handle": name})];
    points.extend(through.iter().map(|p| world(*p)));
    h.step(&json!({"drag": points, "steps": 24})).unwrap();
    h.settle();
}

fn ok(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closed the window: {:?}", h.app.dialog.as_ref().map(|d| (&d.error, &d.refused)));
}

/// Edit Feature on the last feature.
fn edit(h: &mut Harness) {
    let name = h.app.session.doc.features.last().expect("a feature").name.clone();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_some(), "Edit Feature opened");
}

/// The area of the last body, in mm².
fn area(h: &mut Harness) -> f64 {
    let measured = h.app.run("inspect.measure", json!({})).unwrap();
    measured["bodies"].as_array().unwrap().last().unwrap()["area_mm2"].as_f64().unwrap()
}

fn undo(h: &mut Harness) {
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
}

/// Move the pointer to `at`, and press or let go there.
fn pointer(h: &mut Harness, at: [f64; 2], press: Option<bool>) {
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if let Some(pressed) = press {
        events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.frame_with(events);
    h.frame();
}

fn escape(h: &mut Harness) {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![key(true)]);
    h.frame_with(vec![key(false)]);
}

/// Esc while a handle is pulled from `from` to `to` puts `field` back to `was` and keeps the
/// window, and the handle rests until the button comes up.
fn escape_brings_back(h: &mut Harness, field: Field, was: &str, from: [f64; 2], to: [f64; 2]) {
    let middle = [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5];
    pointer(h, from, None);
    pointer(h, from, Some(true));
    pointer(h, middle, None);
    pointer(h, to, None);
    assert_ne!(shown(h, field), was, "the handle was pulled");
    escape(h);
    assert_eq!(shown(h, field), was);
    pointer(h, middle, None);
    assert_eq!(shown(h, field), was, "the handle rests");
    pointer(h, middle, Some(false));
    h.settle();
    assert_eq!(shown(h, field), was, "the window is still open");
}

const EXTENDED: Vec3 = Vec3::new(40.0, 15.0, 0.0);

fn extend(h: &mut Harness, set: impl FnOnce(&mut Surf)) {
    start(h, "surface.extend", EXTENDED, |k| {
        let Surf::Extend { distance, .. } = k else { panic!("Extend: {k:?}") };
        *distance = "5 mm".into();
        set(k);
    });
}

/// 10 mm out from 5 mm is 15 mm, in a new extension and in Edit Feature.
#[test]
fn pulling_the_arrow_of_an_extension_makes_it_longer() {
    let mut h = sheet();
    extend(&mut h, |_| ());
    let steps = h.app.session.undo.len();
    pull(&mut h, EXTENDED, TO_X * 10.0);
    assert_eq!(shown(&h, Field::Distance), "15 mm");
    assert_eq!(h.app.preview.error, None);
    ok(&mut h);
    assert!((area(&mut h) - 1650.0).abs() < 1e-6, "{}", area(&mut h));
    // One Undo takes the extension away.
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert!((area(&mut h) - 1200.0).abs() < 1e-6, "{}", area(&mut h));

    extend(&mut h, |_| ());
    ok(&mut h);
    assert!((area(&mut h) - 1350.0).abs() < 1e-6, "{}", area(&mut h));
    edit(&mut h);
    let steps = h.app.session.undo.len();
    pull(&mut h, EXTENDED, TO_X * 10.0);
    assert_eq!(shown(&h, Field::Distance), "15 mm");
    ok(&mut h);
    assert!((area(&mut h) - 1650.0).abs() < 1e-6, "{}", area(&mut h));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert!((area(&mut h) - 1350.0).abs() < 1e-6, "{}", area(&mut h));
}

/// An extent that is no distance has no arrow, and a formula is not replaced.
#[test]
fn an_extension_to_an_object_or_by_a_formula_has_no_arrow() {
    type Set = fn(&mut Surf);
    let cases: [(&str, bool, Set); 6] = [
        ("distance", true, |_| ()),
        ("to object", false, |k| {
            if let Surf::Extend { to_object, .. } = k {
                *to_object = true;
            }
        }),
        ("each other", false, |k| {
            if let Surf::Extend { each_other, .. } = k {
                *each_other = true;
            }
        }),
        ("back to bounds", false, |k| {
            if let Surf::Extend { bounds, .. } = k {
                *bounds = true;
            }
        }),
        ("a formula", false, |k| {
            if let Surf::Extend { distance, .. } = k {
                *distance = "2 * 3 mm".into();
            }
        }),
        ("no such name", false, |k| {
            if let Surf::Extend { distance, .. } = k {
                *distance = "nothing".into();
            }
        }),
    ];
    for (what, arrow, set) in cases {
        let mut h = sheet();
        extend(&mut h, set);
        assert_eq!(drawn(&mut h, "arrow"), arrow, "{what}");
        assert!(!drawn(&mut h, "surface_turn"), "{what}");
    }
}

/// Inwards it stops one step above zero, new and in Edit Feature, and OK still makes the extension.
#[test]
fn an_extension_stops_above_zero() {
    let mut h = sheet();
    extend(&mut h, |_| ());
    for edited in [false, true] {
        if edited {
            edit(&mut h);
        }
        pull(&mut h, EXTENDED, TO_X * -30.0);
        let least = number(&h, Field::Distance);
        assert!(least > 0.0 && least <= 1.0, "{}", shown(&h, Field::Distance));
        ok(&mut h);
        assert!((area(&mut h) - 1200.0 - 30.0 * least).abs() < 1e-6, "{}", area(&mut h));
    }
}

#[test]
fn escape_while_an_extension_is_pulled_brings_its_distance_back() {
    let mut h = sheet();
    extend(&mut h, |_| ());
    for edited in [false, true] {
        if edited {
            edit(&mut h);
        }
        let (from, to) = pull_points(&mut h, EXTENDED, TO_X * 10.0);
        escape_brings_back(&mut h, Field::Distance, "5 mm", from, to);
        ok(&mut h);
        assert!((area(&mut h) - 1350.0).abs() < 1e-6, "{}", area(&mut h));
    }
}

/// The type with an angle has the handle that turns the strip: the arrow and the strip turn with
/// it, and the value box shows the angle to type over. To Object keeps it, as it keeps the row.
#[test]
fn an_extension_at_an_angle_is_turned_by_its_second_handle() {
    let law = |k: &mut Surf| {
        if let Surf::Extend { mode, angle, .. } = k {
            (*mode, *angle) = (3, "0 deg".into());
        }
    };
    let mut h = sheet();
    extend(&mut h, law);
    let at = |degrees: f64| {
        let a = degrees.to_radians();
        EXTENDED + (TO_X * a.det_cos() + UP * a.det_sin()) * 30.0
    };
    for (edited, degrees) in [(false, 30.0), (true, 60.0)] {
        if edited {
            edit(&mut h);
        }
        turn(&mut h, "surface_turn", &[at(degrees)]);
        let turned = number(&h, Field::Angle);
        assert!((turned - degrees).abs() < 3.0, "{degrees}: {}", shown(&h, Field::Angle));
        // The arrow stands along the strip.
        let (from, to) = (screen(&mut h, EXTENDED), screen(&mut h, at(turned)));
        let tip = handle_at("arrow").expect("the arrow");
        let (way, tip) = (egui::vec2((to[0] - from[0]) as f32, (to[1] - from[1]) as f32), tip - egui::pos2(from[0] as f32, from[1] as f32));
        assert!(way.normalized().dot(tip.normalized()) > 0.9999, "{way:?} {tip:?}");
        ok(&mut h);
        let top = h.app.session.model.state().body("Sheet").unwrap().mesh().bounds().max;
        let a = turned.to_radians();
        assert!((top.z - 5.0 * a.det_sin()).abs() < 1e-6 && (top.x - 40.0 - 5.0 * a.det_cos()).abs() < 1e-6, "{top:?}");
    }
    edit(&mut h);
    let was = shown(&h, Field::Angle);
    let (from, to) = (h.at(&json!({"handle": "surface_turn"})).unwrap(), screen(&mut h, at(0.0)));
    escape_brings_back(&mut h, Field::Angle, &was, from, to);

    for (what, kept, set) in [("a formula", false, "10 deg * 2"), ("to object", true, "30 deg")] {
        let mut h = sheet();
        extend(&mut h, |k| {
            law(k);
            if let Surf::Extend { angle, to_object, .. } = k {
                (*angle, *to_object) = (set.into(), kept);
            }
        });
        assert_eq!(drawn(&mut h, "surface_turn"), kept, "{what}");
        assert_eq!(drawn(&mut h, "arrow"), !kept, "{what}: the distance is still a number, or none at all");
    }
}

/// On a curved face the arrow goes on in the plane that touches the face at the edge's middle.
#[test]
fn an_extension_of_a_curved_face_is_pulled_along_the_face() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Arc"})).unwrap();
    let arc = h.app.run("sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "end": [0, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch": "Arc", "curves": arc["curves"], "distance": 30, "body_name": "Sheet"})).unwrap();
    look(&mut h, "iso");
    let edge = Vec3::new(20.0, 0.0, 15.0);
    start(&mut h, "surface.extend", edge, |k| {
        if let Surf::Extend { distance, .. } = k {
            *distance = "5 mm".into();
        }
    });
    let before = area(&mut h);
    let out = Vec3::new(0.0, -1.0, 0.0);
    let (at, tip) = (screen(&mut h, edge), screen(&mut h, edge + out * 5.0));
    let arrow = handle_at("arrow").expect("the arrow");
    let (way, arrow) = (egui::vec2((tip[0] - at[0]) as f32, (tip[1] - at[1]) as f32), arrow - egui::pos2(at[0] as f32, at[1] as f32));
    assert!(way.normalized().dot(arrow.normalized()) > 0.9999, "{way:?} {arrow:?}");
    pull(&mut h, edge, out * 5.0);
    assert_eq!(shown(&h, Field::Distance), "10 mm");
    ok(&mut h);
    assert!((area(&mut h) - before - 300.0).abs() < 1e-3, "{} {before}", area(&mut h));
}

/// A distance that is a parameter's name: the pull changes the parameter with OK, and the feature
/// keeps the name. A formula has no arrow.
#[test]
fn pulling_a_distance_that_is_a_parameters_name_changes_the_parameter() {
    let expression = |h: &Harness| h.app.session.doc.param("reach").map(|p| short(&p.expr)).unwrap_or_default();
    let named = |h: &Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtend { distance, .. }) => distance.to_string(),
        other => panic!("an extension: {other:?}"),
    };
    let mut h = sheet();
    h.app.run("parameters.add", json!({"name": "reach", "expression": "5 mm"})).unwrap();
    for (formula, arrow) in [("reach + 1 mm", false), ("reach", true)] {
        extend(&mut h, |k| {
            if let Surf::Extend { distance, .. } = k {
                *distance = formula.into();
            }
        });
        assert_eq!(drawn(&mut h, "arrow"), arrow, "{formula}");
        if !arrow {
            h.app.dialog = None;
        }
    }
    // Esc leaves the name.
    let (from, to) = pull_points(&mut h, EXTENDED, TO_X * 10.0);
    escape_brings_back(&mut h, Field::Distance, "reach", from, to);

    let steps = h.app.session.undo.len();
    pull(&mut h, EXTENDED, TO_X * 10.0);
    assert_eq!(shown(&h, Field::Distance), "reach = 15 mm");
    assert_eq!(expression(&h), "5 mm", "not before OK");
    assert_eq!(h.app.preview.error, None);
    ok(&mut h);
    assert_eq!((expression(&h).as_str(), named(&h).as_str()), ("15 mm", "reach"));
    assert!((area(&mut h) - 1650.0).abs() < 1e-6, "{}", area(&mut h));
    // One Undo takes back both.
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert_eq!(expression(&h), "5 mm");
    assert!((area(&mut h) - 1200.0).abs() < 1e-6, "{}", area(&mut h));
    h.app.run("edit.redo", json!({})).unwrap();
    h.settle();

    // Edit Feature: 5 mm less, and what Undo in the window takes back.
    edit(&mut h);
    let steps = h.app.session.undo.len();
    assert_eq!(shown(&h, Field::Distance), "reach");
    pull(&mut h, EXTENDED, TO_X * -5.0);
    assert_eq!(shown(&h, Field::Distance), "reach = 10 mm");
    h.step(&json!({"key": "Z", "cmd": true})).unwrap();
    h.settle();
    assert_eq!(shown(&h, Field::Distance), "reach");
    pull(&mut h, EXTENDED, TO_X * -5.0);
    ok(&mut h);
    assert_eq!((expression(&h).as_str(), named(&h).as_str()), ("10 mm", "reach"));
    assert!((area(&mut h) - 1500.0).abs() < 1e-6, "{}", area(&mut h));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert_eq!(expression(&h), "15 mm");
    assert!((area(&mut h) - 1650.0).abs() < 1e-6, "{}", area(&mut h));
}

/// The parameter also shapes the surface that is extended, so the picked edge moves with it: the
/// extension follows its edge, and one Undo takes back both.
#[test]
fn an_extension_stays_on_the_edge_its_parameter_moves() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "reach", "expression": "5 mm"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "Line"})).unwrap();
    let line = h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // 30 mm wide and as long as 8 times the parameter: 40 mm. (The free edges of a sheet are
    // numbered along its longer way, so it stays longer than wide.)
    h.app.run("surface.extrude", json!({"sketch": "Line", "curves": line["curves"], "distance": "reach * 8", "body_name": "Sheet"})).unwrap();
    look(&mut h, "iso");
    let bounds = h.app.session.model.state().body("Sheet").unwrap().mesh().bounds();
    let far = if bounds.max.y > 1.0 { 1.0 } else { -1.0 };
    let (edge, way) = (Vec3::new(15.0, far * 40.0, 0.0), Vec3::new(0.0, far, 0.0));
    look_at(&mut h, "iso", [15.0, far * 45.0, 0.0], 110.0);
    start(&mut h, "surface.extend", edge, |k| {
        if let Surf::Extend { distance, .. } = k {
            *distance = "reach".into();
        }
    });
    let steps = h.app.session.undo.len();
    pull(&mut h, edge, way * 5.0);
    assert_eq!(shown(&h, Field::Distance), "reach = 10 mm");
    assert_eq!(h.app.preview.error, None);
    ok(&mut h);
    // 80 mm long, and 10 mm more.
    assert!((area(&mut h) - 2700.0).abs() < 1e-6, "{}", area(&mut h));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert!((area(&mut h) - 1200.0).abs() < 1e-6, "{}", area(&mut h));
    h.app.run("edit.redo", json!({})).unwrap();
    h.settle();
    look_at(&mut h, "iso", [15.0, far * 85.0, 0.0], 110.0);
    edit(&mut h);
    let edge = Vec3::new(15.0, far * 80.0, 0.0);
    pull(&mut h, edge, way * -5.0);
    assert_eq!(shown(&h, Field::Distance), "reach = 5 mm");
    ok(&mut h);
    assert!((area(&mut h) - 1350.0).abs() < 1e-6, "{}", area(&mut h));
    undo(&mut h);
    assert!((area(&mut h) - 2700.0).abs() < 1e-6, "{}", area(&mut h));
}

const RULED: Vec3 = Vec3::new(20.0, 0.0, 0.0);

fn ruled(h: &mut Harness, type_: usize, set: impl FnOnce(&mut Surf)) {
    start(h, "surface.ruled", RULED, |k| {
        let Surf::Ruled { distance, mode, .. } = k else { panic!("Ruled Surface: {k:?}") };
        (*distance, *mode) = ("10 mm".into(), type_);
        set(k);
    });
}

/// The way the strip of the window goes on screen: its arrow's, as one of the two along `line`.
fn strip_way(h: &mut Harness, line: Vec3) -> Vec3 {
    h.frames(1);
    let tip = handle_at("arrow").expect("the arrow");
    let away = |h: &mut Harness, p: Vec3| {
        let at = screen(h, p);
        egui::pos2(at[0] as f32, at[1] as f32).distance(tip)
    };
    let (one, other) = (away(h, RULED + line * 10.0), away(h, RULED - line * 10.0));
    if one < other { line } else { -line }
}

/// 5 mm out from 10 mm is 15 mm, in a new strip and in Edit Feature, and Flip turns it round.
#[test]
fn pulling_the_arrow_of_a_ruled_surface_makes_it_wider() {
    for flipped in [false, true] {
        let set = |k: &mut Surf| {
            if let Surf::Ruled { flip, .. } = k {
                *flip = flipped;
            }
        };
        let mut h = sheet();
        ruled(&mut h, 0, set);
        let steps = h.app.session.undo.len();
        let way = strip_way(&mut h, UP);
        pull(&mut h, RULED, way * 5.0);
        assert_eq!(shown(&h, Field::Distance), "15 mm");
        ok(&mut h);
        assert!((area(&mut h) - 600.0).abs() < 1e-6, "{}", area(&mut h));
        // The strip is where the arrow went.
        let bounds = |h: &Harness| h.app.session.model.state().bodies.last().unwrap().mesh().bounds();
        let far = if way.z > 0.0 { bounds(&h).max.z } else { -bounds(&h).min.z };
        assert!((far - 15.0).abs() < 1e-6, "{:?}", bounds(&h));
        assert_eq!(h.app.session.undo.len(), steps + 1);
        undo(&mut h);
        assert!((area(&mut h) - 1200.0).abs() < 1e-6, "the strip is gone: {}", area(&mut h));

        ruled(&mut h, 0, set);
        ok(&mut h);
        assert!((area(&mut h) - 400.0).abs() < 1e-6, "{}", area(&mut h));
        edit(&mut h);
        pull(&mut h, RULED, way * 5.0);
        assert_eq!(shown(&h, Field::Distance), "15 mm");
        ok(&mut h);
        assert!((area(&mut h) - 600.0).abs() < 1e-6, "{}", area(&mut h));
        undo(&mut h);
        assert!((area(&mut h) - 400.0).abs() < 1e-6, "{}", area(&mut h));
        // The other way round with Flip.
        edit(&mut h);
        if let Some(Kind::Surface(Surf::Ruled { flip, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *flip = !flipped;
        }
        h.settle();
        assert!(strip_way(&mut h, UP).dot(way) < 0.0);
        // Esc, and the least it goes to.
        let (from, to) = pull_points(&mut h, RULED, way * -5.0);
        escape_brings_back(&mut h, Field::Distance, "10 mm", from, to);
        pull(&mut h, RULED, way * 30.0);
        let least = number(&h, Field::Distance);
        assert!(least > 0.0 && least <= 1.0, "{}", shown(&h, Field::Distance));
        ok(&mut h);
        assert!((area(&mut h) - 40.0 * least).abs() < 1e-6, "{}", area(&mut h));
    }
}

/// The type Angle has the handle that turns the strip about its edge, the others have none.
#[test]
fn a_ruled_surface_at_an_angle_is_turned_by_its_second_handle() {
    let mut h = sheet();
    ruled(&mut h, 2, |k| {
        if let Surf::Ruled { angle, .. } = k {
            *angle = "0 deg".into();
        }
    });
    let line = [UP, Vec3::new(0.0, 1.0, 0.0)].map(|line| strip_way(&mut h, line));
    // At no angle the arrow stands along one of the two, and a quarter turn on along the other.
    let tip = handle_at("arrow").expect("the arrow");
    let off = |h: &mut Harness, p: Vec3| {
        let (at, from) = (screen(h, RULED + p * 10.0), screen(h, RULED));
        let (way, tip) = (egui::vec2((at[0] - from[0]) as f32, (at[1] - from[1]) as f32), tip - egui::pos2(from[0] as f32, from[1] as f32));
        way.normalized().dot(tip.normalized())
    };
    let zero = if off(&mut h, line[0]) > off(&mut h, line[1]) { line[0] } else { line[1] };
    assert!(off(&mut h, zero) > 0.9999, "{line:?}");
    let start = h.at(&json!({"handle": "surface_turn"})).unwrap();
    for (edited, wanted) in [(false, 30.0), (true, 60.0)] {
        if edited {
            edit(&mut h);
        }
        let quarter = if zero.z.abs() > 0.5 { Vec3::new(0.0, 1.0, 0.0) } else { UP };
        let a = f64::to_radians(wanted);
        // Whichever way round it turns, the strip goes where the handle was let go.
        let to = RULED + (zero * a.det_cos() + quarter * a.det_sin()) * 30.0;
        turn(&mut h, "surface_turn", &[to]);
        let turned = number(&h, Field::Angle);
        assert!((turned.abs() - wanted).abs() < 3.0, "{wanted}: {} from {start:?}", shown(&h, Field::Angle));
        ok(&mut h);
        assert!((area(&mut h) - 400.0).abs() < 1e-6, "{}", area(&mut h));
        let bounds = h.app.session.model.state().bodies.last().unwrap().mesh().bounds();
        let size = bounds.max - bounds.min;
        let t = turned.abs().to_radians();
        let (along, across) = (10.0 * t.det_cos(), 10.0 * t.det_sin());
        let (y, z) = if zero.z.abs() > 0.5 { (across, along) } else { (along, across) };
        assert!((size.y - y).abs() < 1e-6 && (size.z - z).abs() < 1e-6, "{size:?} at {turned}");
        assert!((bounds.max.dot(quarter) - across).abs() < 1e-6, "to the side it was let go: {bounds:?}");
    }
    for type_ in [0, 1] {
        let mut h = sheet();
        ruled(&mut h, type_, |_| ());
        assert!(drawn(&mut h, "arrow") && !drawn(&mut h, "surface_turn"), "type {type_}");
    }
}

/// Distance and angle that are the same kind of handle on two parameters, changed in one step.
#[test]
fn a_ruled_surfaces_distance_and_angle_change_their_parameters_in_one_step() {
    let expression = |h: &Harness, name: &str| h.app.session.doc.param(name).map(|p| short(&p.expr)).unwrap_or_default();
    let mut h = sheet();
    h.app.run("parameters.add", json!({"name": "wide", "expression": "10 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "lean", "expression": "90 deg"})).unwrap();
    ruled(&mut h, 2, |k| {
        if let Surf::Ruled { distance, angle, .. } = k {
            (*distance, *angle) = ("wide".into(), "lean".into());
        }
    });
    let steps = h.app.session.undo.len();
    let tip = h.at(&json!({"handle": "arrow"})).unwrap();
    let at = screen(&mut h, RULED);
    // As far again along the arrow.
    h.step(&json!({"drag": [tip, [tip[0] + (tip[0] - at[0]) * 0.5, tip[1] + (tip[1] - at[1]) * 0.5]], "steps": 12})).unwrap();
    h.settle();
    assert!(shown(&h, Field::Distance).starts_with("wide = "), "{}", shown(&h, Field::Distance));
    turn(&mut h, "surface_turn", &[RULED + Vec3::new(0.0, 0.7, 0.7) * 30.0]);
    assert!(shown(&h, Field::Angle).starts_with("lean = "), "{}", shown(&h, Field::Angle));
    ok(&mut h);
    assert_ne!(expression(&h, "wide"), "10 mm");
    assert_ne!(expression(&h, "lean"), "90 deg");
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert_eq!((expression(&h, "wide").as_str(), expression(&h, "lean").as_str()), ("10 mm", "90 deg"));
}

/// A sketch `Line` on XY with the line x = 10 from y = 0 to y = 20.
fn line() -> (Harness, String) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Line"})).unwrap();
    let made = h.app.run("sketch.line", json!({"points": [[10, 0], [10, 20]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    look_at(&mut h, "iso", [0.0, 10.0, 0.0], 110.0);
    (h, made["curves"][0].as_str().unwrap().to_string())
}

fn start_revolve(h: &mut Harness, curve: &str, set: impl FnOnce(&mut crate::dialogs::Dialog)) {
    h.step(&json!({"start": "surface.revolve"})).unwrap();
    h.settle();
    let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Line").unwrap().id;
    let d = h.app.dialog.as_mut().expect("the window");
    d.inputs[0].items = vec![solidcraft_engine::Sel::SketchCurve { id: curve.into(), sketch: Some(sketch) }];
    d.inputs[1].items = vec![solidcraft_engine::Sel::Axis { name: "Y".into(), feature: None }];
    set(d);
    h.settle();
}

/// Where the middle of the line is once it has turned `degrees` about y.
fn turned(degrees: f64) -> Vec3 {
    let a = degrees.to_radians();
    Vec3::new(10.0 * a.det_cos(), 10.0, 10.0 * a.det_sin())
}

/// From 360° to 180° the surface is half as large, in a new surface and in Edit Feature.
#[test]
fn a_surface_revolve_is_turned_as_a_revolve_is() {
    let whole = std::f64::consts::TAU * 10.0 * 20.0;
    let (mut h, curve) = line();
    start_revolve(&mut h, &curve, |_| ());
    // The sketch's normal is +z: which way round the surface turns from there.
    h.frames(1);
    let steps = h.app.session.undo.len();
    let way = turn_way(&mut h);
    turn(&mut h, "revolve", &[turned(-90.0 * way), turned(-180.0 * way)]);
    assert_eq!(shown(&h, Field::Angle), "180 deg");
    assert_eq!(h.app.preview.error, None);
    ok(&mut h);
    assert!((area(&mut h) - whole / 2.0).abs() < 1e-3, "{}", area(&mut h));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert!(h.app.session.model.state().bodies.is_empty(), "the surface is gone");

    start_revolve(&mut h, &curve, |_| ());
    ok(&mut h);
    assert!((area(&mut h) - whole).abs() < 1e-3, "{}", area(&mut h));
    edit(&mut h);
    turn(&mut h, "revolve", &[turned(-90.0 * way), turned(-180.0 * way)]);
    assert_eq!(shown(&h, Field::Angle), "180 deg");
    ok(&mut h);
    assert!((area(&mut h) - whole / 2.0).abs() < 1e-3, "{}", area(&mut h));
    undo(&mut h);
    assert!((area(&mut h) - whole).abs() < 1e-3, "{}", area(&mut h));
}

/// The way round the surface of the open window turns about y: 1 from x toward z, else -1. It is
/// read off the made geometry, which the handle must follow.
fn turn_way(h: &mut Harness) -> f64 {
    let d = h.app.dialog.clone().expect("the window");
    let mut quarter = d;
    crate::pulled_params::set(&mut quarter, Field::Angle, "90 deg".into());
    let commands = crate::dialogs::apply_commands(&h.app, &quarter).unwrap();
    let preview = h.app.session.preview_world(&commands).unwrap();
    let bounds = preview.after.bodies.last().unwrap().mesh().bounds();
    if bounds.max.z > 5.0 { 1.0 } else { -1.0 }
}

/// Symmetric has a handle at each end, and Two Sides one for each angle; the handles stand on the
/// ends of the surface.
#[test]
fn both_ends_of_a_surface_revolve_have_their_handle() {
    let (mut h, curve) = line();
    let near = |h: &mut Harness, name: &str, p: Vec3| {
        h.frames(1);
        let (at, is) = (screen(h, p), handle_at(name).unwrap_or_else(|| panic!("the handle {name}")));
        egui::pos2(at[0] as f32, at[1] as f32).distance(is) < 1.5
    };
    start_revolve(&mut h, &curve, |d| {
        if let Kind::Surface(Surf::Revolve { angle, symmetric, .. }) = &mut d.kind {
            (*angle, *symmetric) = ("120 deg".into(), true);
        }
    });
    assert!(near(&mut h, "revolve", turned(60.0)) || near(&mut h, "revolve", turned(-60.0)));
    assert!(near(&mut h, "revolve2", turned(60.0)) || near(&mut h, "revolve2", turned(-60.0)));
    let way = if near(&mut h, "revolve", turned(60.0)) { 1.0 } else { -1.0 };
    turn(&mut h, "revolve2", &[turned(-45.0 * way)]);
    assert!((number(&h, Field::Angle) - 90.0).abs() < 1.1, "{}", shown(&h, Field::Angle));
    h.app.dialog = None;

    start_revolve(&mut h, &curve, |d| {
        if let Kind::Surface(Surf::Revolve { angle, .. }) = &mut d.kind {
            *angle = "60 deg".into();
        }
        d.extra.insert("angle2".into(), json!("30 deg"));
    });
    assert!(near(&mut h, "revolve", turned(60.0 * way)) && near(&mut h, "revolve2", turned(-30.0 * way)));
    turn(&mut h, "revolve2", &[turned(-50.0 * way)]);
    assert_eq!(shown(&h, Field::Angle), "60 deg");
    let other = number(&h, Field::Angle2);
    assert!((other - 50.0).abs() < 1.1, "{other}");
    ok(&mut h);
    let made = 10.0 * 20.0 * (60.0 + other).to_radians();
    assert!((area(&mut h) - made).abs() < 1e-3, "{} for {made}", area(&mut h));
}

/// Esc, a parameter's name and a formula, as for a distance.
#[test]
fn a_surface_revolves_angle_goes_back_with_esc_and_changes_its_parameter() {
    let (mut h, curve) = line();
    h.app.run("parameters.add", json!({"name": "open", "expression": "90 deg"})).unwrap();
    let set = |text: &'static str| {
        move |d: &mut crate::dialogs::Dialog| {
            if let Kind::Surface(Surf::Revolve { angle, .. }) = &mut d.kind {
                *angle = text.into();
            }
        }
    };
    start_revolve(&mut h, &curve, set("open * 2"));
    assert!(!drawn(&mut h, "revolve"), "a formula");
    h.app.dialog = None;
    start_revolve(&mut h, &curve, set("open"));
    let way = turn_way(&mut h);
    let (from, to) = (h.at(&json!({"handle": "revolve"})).unwrap(), screen(&mut h, turned(45.0 * way)));
    escape_brings_back(&mut h, Field::Angle, "open", from, to);
    let steps = h.app.session.undo.len();
    turn(&mut h, "revolve", &[turned(45.0 * way)]);
    let text = shown(&h, Field::Angle);
    let value: f64 = text.strip_prefix("open = ").and_then(|v| v.strip_suffix(" deg")).expect(&text).parse().unwrap();
    assert!((value - 45.0).abs() < 1.1, "{text}");
    ok(&mut h);
    assert!((area(&mut h) - 200.0 * value.to_radians()).abs() < 1e-3, "{} at {value}", area(&mut h));
    assert_eq!(h.app.session.doc.param("open").map(|p| short(&p.expr)), Some(format!("{value} deg")));
    assert_eq!(h.app.session.undo.len(), steps + 1);
    undo(&mut h);
    assert_eq!(h.app.session.doc.param("open").map(|p| short(&p.expr)).as_deref(), Some("90 deg"));
}

/// Surface Extrude's walls lean with the handle beside its arrow, new and in Edit Feature.
#[test]
fn a_surface_extrudes_taper_is_pulled_beside_its_arrow() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("parameters.add", json!({"name": "lean", "expression": "5 deg"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Outline"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    look_at(&mut h, "front", [20.0, 15.0, 10.0], 160.0);
    let open = |h: &mut Harness, lean: &str| {
        h.step(&json!({"start": "surface.extrude"})).unwrap();
        h.settle();
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Outline").unwrap().id;
        let d = h.app.dialog.as_mut().expect("the window");
        d.inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        let Kind::Surface(Surf::Extrude { distance, taper, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
        (*distance, *taper) = ("20 mm".into(), lean.into());
        h.settle();
    };
    // How far the walls lean out at their far end, over 20 mm.
    let leans = |h: &Harness| {
        let bounds = h.app.session.model.state().bodies.last().unwrap().mesh().bounds();
        ((bounds.max.x - bounds.min.x - 40.0) / 2.0).max(0.0)
    };
    let drag = |h: &mut Harness| {
        h.frames(1);
        let at = handle_at("taper").expect("the taper handle");
        ([f64::from(at.x), f64::from(at.y)], [f64::from(at.x) - 60.0, f64::from(at.y)])
    };
    open(&mut h, "0 deg");
    assert!(drawn(&mut h, "arrow"));
    let (from, to) = drag(&mut h);
    escape_brings_back(&mut h, Field::Angle, "0 deg", from, to);
    let steps = h.app.session.undo.len();
    for edited in [false, true] {
        if edited {
            edit(&mut h);
        }
        let was = number(&h, Field::Angle);
        let (from, to) = drag(&mut h);
        h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
        h.settle();
        let angle = number(&h, Field::Angle);
        assert!((angle - was).abs() > 1.0, "{was} to {angle}");
        assert_eq!(h.app.preview.error, None);
        ok(&mut h);
        if angle > 0.0 {
            assert!((leans(&h) - 20.0 * angle.to_radians().det_tan()).abs() < 1e-6, "{} at {angle}", leans(&h));
        }
    }
    assert_eq!(h.app.session.undo.len(), steps + 2);
    // A formula has no handle, a parameter's name keeps it.
    open(&mut h, "lean * 2");
    assert!(!drawn(&mut h, "taper"), "a formula");
    h.app.dialog = None;
    open(&mut h, "lean");
    let (from, to) = drag(&mut h);
    h.step(&json!({"drag": [from, to], "steps": 12})).unwrap();
    h.settle();
    assert!(shown(&h, Field::Angle).starts_with("lean = "), "{}", shown(&h, Field::Angle));
    ok(&mut h);
    assert_ne!(h.app.session.doc.param("lean").map(|p| short(&p.expr)).as_deref(), Some("5 deg"));
    let Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. }) = h.app.session.doc.features.last().map(|f| &f.kind) else {
        panic!("a surface extrude")
    };
    assert_eq!(extent.taper.as_ref().map(ToString::to_string).as_deref(), Some("lean"));
}

/// Reverse Normal keeps its arrows as a sign: nothing of its window can be pulled.
#[test]
fn reverse_normal_has_no_handle() {
    let mut h = sheet();
    h.step(&json!({"start": "surface.reverse_normal"})).unwrap();
    h.step(&json!({"click": {"world": [20, 15, 0]}})).unwrap();
    h.settle();
    assert_eq!(h.app.dialog.as_ref().expect("the window").inputs[0].items.len(), 1, "the face is picked");
    for name in ["arrow", "surface_turn", "taper", "revolve"] {
        assert!(!drawn(&mut h, name), "{name}");
    }
}

/// The handle at `grip` is in the view and beside the tool's window.
fn assert_in_reach(h: &Harness, grip: egui::Pos2, what: &str) {
    let (view, panel) = (h.app.viewport.rect.expect("a view"), h.app.viewport.dialog_rect.expect("the window"));
    assert!(view.shrink(10.0).contains(grip) && !panel.expand(10.0).contains(grip), "{what}: {grip:?} {view:?} {panel:?}");
}

/// The handles Surface Revolve and Surface Extrude have from the solid tools, likewise.
#[test]
fn the_angles_of_a_surface_revolve_and_extrude_are_in_reach_in_a_small_window() {
    let pulls = |h: &mut Harness, name: &str, by: egui::Vec2, what: &str| {
        h.frames(1);
        let at = handle_at(name).unwrap_or_else(|| panic!("{name}: {what}"));
        assert_in_reach(h, at, what);
        let was = number(h, Field::Angle);
        h.step(&json!({"drag": [[at.x, at.y], [at.x + by.x, at.y + by.y]], "steps": 12})).unwrap();
        h.settle();
        assert!((number(h, Field::Angle) - was).abs() > 1.0, "{what}: {was}");
    };
    for window in [[1280, 720], [960, 600]] {
        let (mut h, curve) = line();
        h.call("ui.resize", json!({"width": window[0], "height": window[1]}));
        look_at(&mut h, "iso", [0.0, 10.0, 0.0], 110.0);
        start_revolve(&mut h, &curve, |d| {
            if let Kind::Surface(Surf::Revolve { angle, .. }) = &mut d.kind {
                *angle = "180 deg".into();
            }
        });
        pulls(&mut h, "revolve", egui::vec2(0.0, -40.0), &format!("revolve in {window:?}"));

        let mut h = sheet();
        h.call("ui.resize", json!({"width": window[0], "height": window[1]}));
        look_at(&mut h, "iso", [20.0, 15.0, 10.0], 140.0);
        h.step(&json!({"start": "surface.extrude"})).unwrap();
        h.settle();
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Outline").unwrap().id;
        let d = h.app.dialog.as_mut().expect("the window");
        d.inputs[0].items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        if let Kind::Surface(Surf::Extrude { distance, taper, .. }) = &mut d.kind {
            (*distance, *taper) = ("20 mm".into(), "5 deg".into());
        }
        h.settle();
        pulls(&mut h, "taper", egui::vec2(-30.0, 0.0), &format!("extrude in {window:?}"));
    }
}

/// In both window sizes every handle can be reached and pulled.
#[test]
fn the_surface_tools_handles_are_in_reach_in_a_small_window() {
    for window in [[1280, 720], [960, 600]] {
        let mut h = sheet();
        h.call("ui.resize", json!({"width": window[0], "height": window[1]}));
        look(&mut h, "iso");
        for zoomed in 0..2 {
            h.step(&json!({"call": "ui.scroll", "params": {"x": 300 + zoomed, "y": 300, "delta": -200}})).unwrap();
        }
        h.settle();
        for command in ["surface.extend", "surface.ruled"] {
            let at = if command == "surface.extend" { EXTENDED } else { RULED };
            start(&mut h, command, at, |k| match k {
                Surf::Extend { mode, angle, .. } => (*mode, *angle) = (3, "20 deg".into()),
                Surf::Ruled { mode, angle, .. } => (*mode, *angle) = (2, "20 deg".into()),
                _ => panic!("{k:?}"),
            });
            h.frames(1);
            let grips = ["arrow", "surface_turn"].map(|name| handle_at(name).unwrap_or_else(|| panic!("{name} of {command} in {window:?}")));
            for grip in grips {
                assert_in_reach(&h, grip, &format!("{command} in {window:?}"));
            }
            assert!(grips[0].distance(grips[1]) >= 24.0, "{command} in {window:?}: {grips:?}");
            let (distance, angle) = (shown(&h, Field::Distance), shown(&h, Field::Angle));
            for (name, field, was) in [("arrow", Field::Distance, distance), ("surface_turn", Field::Angle, angle)] {
                let (at, from) = (handle_at(name).expect(name), screen(&mut h, at));
                // The arrow along itself, the other one across it.
                let out = (at - egui::pos2(from[0] as f32, from[1] as f32)).normalized();
                let way = if name == "arrow" { out } else { egui::vec2(-out.y, out.x) } * 40.0;
                let to = [f64::from(at.x + way.x), f64::from(at.y + way.y)];
                h.step(&json!({"drag": [[at.x, at.y], to], "steps": 12})).unwrap();
                h.settle();
                assert_ne!(shown(&h, field), was, "{name} of {command} in {window:?}");
            }
            h.app.dialog = None;
        }
    }
}
