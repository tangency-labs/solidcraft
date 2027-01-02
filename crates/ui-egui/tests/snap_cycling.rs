//! Snap cycling (#6556): `]` and `[` choose what the point being placed snaps to.
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{ConstraintKind, Sketch};
use solidcraft_ui_egui::scenario::Harness;

/// Where the pointer rests: 0.5 mm above the horizontal line and 1 mm left of the vertical one.
const NEAR: [f64; 2] = [9.0, 0.5];

fn step(h: &mut Harness, value: Value) {
    h.step(&value).unwrap();
}

/// A horizontal line `l1` along y = 0, a vertical line `l2` along x = 10 across it, and a circle
/// round (9, 8) with radius 5, whose lowest point is (9, 3).
fn fixture(tool: &'static str) -> Harness {
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.line", json!({"points":[[-30,0],[40,0]], "infer": false})),
        ("sketch.line", json!({"points":[[10,-30],[10,26]], "infer": false})),
        ("sketch.circle.center", json!({"center":[9,8],"radius":5})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.call("ui.camera", json!({"target":[10,0,0],"yaw":0,"pitch":std::f64::consts::FRAC_PI_2,"distance":120}));
    h.app.start(tool);
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    h
}

fn hover(h: &Harness) -> (Vec2, String) {
    let (at, arg) = h.app.tool.as_ref().unwrap().hover.clone().unwrap();
    (at, arg.unwrap_or_default())
}

fn sketch(h: &Harness) -> Sketch {
    h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().clone()
}

/// Whether a value box that still shows the cursor's value has the keyboard.
fn box_focused(h: &Harness) -> bool {
    let dims = &h.app.tool.as_ref().unwrap().dims;
    dims.iter().enumerate().any(|(i, d)| !d.locked && h.ctx.memory(|m| m.has_focus(egui::Id::unique(("sc_dim", i)))))
}

/// What the snap holds after each of `n` presses of `key`, by the point argument's prefix.
fn press(h: &mut Harness, key: &str, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            step(h, json!({ "key": key }));
            let (_, arg) = hover(h);
            arg.rsplit_once(':').filter(|_| !arg.starts_with("mid:")).map_or(arg.clone(), |(head, _)| head.to_string())
        })
        .collect()
}

#[test]
fn the_keys_step_outwards_from_the_automatic_snap_and_round() {
    let mut h = fixture("sketch.point");
    let ids: Vec<String> = sketch(&h).curves.iter().map(|c| c.id.clone()).collect();
    let [horizontal, vertical, circle] = &ids[..] else { panic!("{ids:?}") };
    // From (9, 0.5): the horizontal line is 0.5 away, the vertical one 1, their crossing 1.12, the
    // circle 2.5, the vertical line's middle, (10, -2), 2.69, and its crossing with the circle,
    // (10, 8 - √24), 2.79. The rest is out of reach.
    let nearest = format!("on:{horizontal}");
    let outwards = [
        format!("on:{vertical}"),
        format!("x:{horizontal}+{vertical}"),
        format!("on:{circle}"),
        format!("mid:{vertical}"),
        format!("x:{vertical}+{circle}"),
    ];
    assert!(hover(&h).1.starts_with(&nearest), "the snap takes the nearest by itself: {:?}", hover(&h));
    assert_eq!(press(&mut h, "CloseBracket", 5), outwards);
    assert_eq!(press(&mut h, "CloseBracket", 1), std::slice::from_ref(&nearest), "and round to the nearest");
    let inwards: Vec<String> = outwards.iter().rev().cloned().collect();
    assert_eq!(press(&mut h, "OpenBracket", 5), inwards, "the other way");
    assert_eq!(press(&mut h, "OpenBracket", 1), [nearest]);
}

/// Steps until the snap holds `prefix`.
fn hold(h: &mut Harness, prefix: &str) {
    for _ in 0..8 {
        if press(h, "CloseBracket", 1)[0] == prefix {
            return;
        }
    }
    panic!("{prefix} is not offered");
}

#[test]
fn a_held_curve_takes_the_point_along_it_past_other_curves_and_the_click_ties_it() {
    let mut h = fixture("sketch.point");
    let vertical = sketch(&h).curves[1].id.clone();
    hold(&mut h, &format!("on:{vertical}"));
    // On the horizontal line itself, 1.5 mm from the vertical one: the point stays on the vertical.
    step(&mut h, json!({"move":{"sketch":[8.5,0]}}));
    assert!(hover(&h).0.dist(Vec2::new(10.0, 0.0)) < 1e-6, "{:?}", hover(&h));
    step(&mut h, json!({"move":{"sketch":[8.5,-2]}}));
    let (at, arg) = hover(&h);
    assert!(at.dist(Vec2::new(10.0, -2.0)) < 1e-6 && arg.starts_with(&format!("on:{vertical}:")), "{at:?} {arg}");
    let points = sketch(&h).points.len();
    step(&mut h, json!({"click":{"sketch":[8.5,-2]}}));
    let sk = sketch(&h);
    assert_eq!(sk.points.len(), points + 1);
    let new = sk.points.len() - 1;
    assert!(sk.points[new].pos.dist(Vec2::new(10.0, -2.0)) < 1e-6);
    let line = sk.curve_index(&vertical).unwrap();
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == new && c == line)), "{:?}", sk.constraints);
    // The next point starts afresh.
    step(&mut h, json!({"move":{"sketch":[-10,0]}}));
    assert!(hover(&h).1.starts_with(&format!("on:{}:", sk.curves[0].id)), "{:?}", hover(&h));
}

#[test]
fn escape_lets_go_first_and_so_does_moving_well_away() {
    let mut h = fixture("sketch.line");
    let vertical = sketch(&h).curves[1].id.clone();
    let automatic = hover(&h);
    hold(&mut h, &format!("on:{vertical}"));
    step(&mut h, json!({"key":"Escape"}));
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.line"), "the tool goes on");
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    assert_eq!(hover(&h), automatic, "the snap is its own again");
    hold(&mut h, &format!("on:{vertical}"));
    step(&mut h, json!({"move":{"sketch":[-25,0]}}));
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    assert_eq!(hover(&h), automatic, "left behind");
}

/// Once a line has its first point its length box has the keyboard: the keys still step, type
/// nothing into the box, and Esc lets go of the snap before it ends the line.
#[test]
fn the_keys_step_while_a_value_box_has_the_keyboard() {
    let mut h = fixture("sketch.line");
    let (first, circle) = {
        let sk = sketch(&h);
        (sk.curves.len(), sk.curves[2].id.clone())
    };
    step(&mut h, json!({"click":{"sketch":[-10,12]}}));
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    h.frames(2);
    assert!(box_focused(&h), "the length box has the keyboard");
    hold(&mut h, &format!("on:{circle}"));
    // As a keyboard sends it: the press and the character it types.
    let key = |pressed| egui::Event::Key { key: egui::Key::CloseBracket, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    h.frame_with(vec![key(true), egui::Event::Text("]".into()), key(false)]);
    h.frames(2);
    assert!(!hover(&h).1.starts_with(&format!("on:{circle}:")), "the key stepped on: {:?}", hover(&h));
    let tool = h.app.tool.as_ref().unwrap();
    assert!(tool.dims.iter().all(|d| !d.locked), "nothing was typed: {:?}", tool.dims);
    step(&mut h, json!({"key":"Escape"}));
    assert_eq!(h.app.tool.as_ref().unwrap().pts.len(), 1, "the line goes on");
    h.frames(2);
    assert!(box_focused(&h), "and its box keeps the keyboard");
    hold(&mut h, &format!("on:{circle}"));
    step(&mut h, json!({"click":{"sketch":NEAR}}));
    let sk = sketch(&h);
    assert_eq!(sk.curves.len(), first + 1);
    let end = sk.point(match sk.curves[first].kind {
        solidcraft_engine::sketch::CurveKind::Line { b, .. } => b,
        ref other => panic!("{other:?}"),
    });
    assert!((end.unwrap().dist(Vec2::new(9.0, 8.0)) - 5.0).abs() < 1e-6, "the line ends on the circle: {end:?}");
}

/// Every drawing tool takes its points through the same snap.
#[test]
fn a_held_crossing_starts_each_drawing_tool() {
    crate::support::run_parallel(
        &["sketch.line", "sketch.point", "sketch.circle.center", "sketch.rectangle.two_point", "sketch.arc.three_point"],
        |&tool| {
            let mut h = fixture(tool);
            let ids: Vec<String> = sketch(&h).curves.iter().map(|c| c.id.clone()).collect();
            let points = sketch(&h).points.len();
            hold(&mut h, &format!("x:{}+{}", ids[0], ids[1]));
            step(&mut h, json!({"click":{"sketch":NEAR}}));
            let placed = match h.app.tool.as_ref().unwrap().pts.first() {
                Some(p) => p.0,
                None => sketch(&h).points.get(points).unwrap().pos,
            };
            assert!(placed.dist(Vec2::new(10.0, 0.0)) < 1e-6, "{tool}: {placed:?}");
        },
    );
}

#[test]
fn the_keys_do_nothing_without_a_tool_that_places_points() {
    let mut h = fixture("sketch.trim");
    let before = h.app.session.doc.to_json();
    press_quietly(&mut h);
    h.app.tool = None;
    press_quietly(&mut h);
    h.app.start("sketch.point");
    step(&mut h, json!({"move":{"sketch":[8.5,-2]}}));
    assert!(hover(&h).1.is_empty(), "nothing was held: {:?}", hover(&h));
    assert_eq!(h.app.session.doc.to_json(), before);
}

fn press_quietly(h: &mut Harness) {
    for key in ["CloseBracket", "OpenBracket"] {
        step(h, json!({ "key": key }));
    }
}

/// Seen at an angle, a plane's two directions have different scales on screen: the keys step by what
/// is near the cursor there, not along the plane.
#[test]
fn on_a_tilted_plane_the_nearest_on_screen_comes_first() {
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    // From (20, 20): 2 mm up the view, which sees the plane at 30° and so halves it, and 1.3 mm across.
    let up = h.app.run("sketch.point", json!({"point":[20,22]})).unwrap();
    let across = h.app.run("sketch.point", json!({"point":[21.3,20]})).unwrap();
    assert_ne!(up, across);
    h.call("ui.camera", json!({"target":[20,20,0],"yaw":0,"pitch":std::f64::consts::FRAC_PI_6,"distance":60}));
    h.app.start("sketch.point");
    step(&mut h, json!({"move":{"sketch":[20,20]}}));
    let mut stops = Vec::new();
    for _ in 0..2 {
        step(&mut h, json!({"key":"CloseBracket"}));
        stops.push(hover(&h).0);
    }
    assert!(stops[0].dist(Vec2::new(20.0, 22.0)) < 1e-6 && stops[1].dist(Vec2::new(21.3, 20.0)) < 1e-6, "{stops:?}");
}

/// Another design can have a sketch, a tool and curves with the same ids: a snap held in the first
/// must not hold there. Switching designs with tools kept open puts another session, with its own
/// uid, in the app.
#[test]
fn a_held_snap_stays_with_its_design() {
    let mut h = fixture("sketch.point");
    let vertical = sketch(&h).curves[1].id.clone();
    let automatic = hover(&h);
    hold(&mut h, &format!("on:{vertical}"));
    let held = hover(&h);
    assert_ne!(held, automatic);
    // The same session's contents under another identity, as the other tab's design is.
    h.app.session.uid += 1_000_000;
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    assert_eq!(hover(&h), automatic, "the snap was held in the other design");
}

fn backslash(pressed: bool, repeat: bool) -> egui::Event {
    egui::Event::Key { key: egui::Key::Backslash, physical_key: None, pressed, repeat, modifiers: Default::default() }
}

/// #18110: while `\` is down the snap stays on what it had, past other curves and far away; the key
/// coming up lets go of it.
#[test]
fn the_snap_stays_while_its_key_is_down() {
    let mut h = fixture("sketch.point");
    let [horizontal, vertical] = [0, 1].map(|i| format!("on:{}:", sketch(&h).curves[i].id));
    step(&mut h, json!({"move":{"sketch":[10.3,5]}}));
    assert!(hover(&h).1.starts_with(&vertical), "the snap goes to the nearer line by itself: {:?}", hover(&h));
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    h.frame_with(vec![backslash(true, false)]);
    for (to, on) in [([10.3, 5.0], 10.3), ([-25.0, 22.0], -25.0), ([10.0, 0.4], 10.0)] {
        step(&mut h, json!({"move":{"sketch":to}}));
        h.frame_with(vec![backslash(true, true)]);
        let (at, arg) = hover(&h);
        assert!(at.dist(Vec2::new(on, 0.0)) < 1e-3 && arg.starts_with(&horizontal), "{to:?}: {at:?} {arg}");
    }
    step(&mut h, json!({"move":{"sketch":[10.3,5]}}));
    h.frame_with(vec![backslash(false, false)]);
    h.frames(2);
    assert!(hover(&h).1.starts_with(&vertical), "the key is up: {:?}", hover(&h));
}

/// The click places the point on the held snap and lets go of it. The key still being down takes no
/// new one, until it is pressed again.
#[test]
fn a_click_places_the_point_on_the_snap_its_key_holds() {
    let mut h = fixture("sketch.point");
    let horizontal = sketch(&h).curves[0].id.clone();
    h.frame_with(vec![backslash(true, false)]);
    step(&mut h, json!({"click":{"sketch":[10.3,5]}}));
    let sk = sketch(&h);
    let (new, line) = (sk.points.len() - 1, sk.curve_index(&horizontal).unwrap());
    assert!(sk.points[new].pos.dist(Vec2::new(10.3, 0.0)) < 1e-3, "{:?}", sk.points[new].pos);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == new && c == line)), "{:?}", sk.constraints);
    h.frame_with(vec![backslash(true, true)]);
    step(&mut h, json!({"move":{"sketch":[10.3,14]}}));
    assert!(hover(&h).1.starts_with(&format!("on:{}:", sk.curves[1].id)), "free again: {:?}", hover(&h));
}

/// A snap `]` holds stays until the click, also when `\` is tapped; and with a value box in the
/// keyboard's way the key holds the snap and types nothing.
#[test]
fn the_hold_key_leaves_a_stepped_snap_and_a_value_box_alone() {
    let mut h = fixture("sketch.line");
    let circle = format!("on:{}", sketch(&h).curves[2].id);
    hold(&mut h, &circle);
    h.frame_with(vec![backslash(true, false)]);
    h.frame_with(vec![backslash(false, false)]);
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    assert!(hover(&h).1.starts_with(&circle), "{:?}", hover(&h));
    step(&mut h, json!({"key":"Escape"}));
    step(&mut h, json!({"click":{"sketch":[-10,12]}}));
    step(&mut h, json!({"move":{"sketch":NEAR}}));
    h.frames(2);
    assert!(box_focused(&h), "the length box has the keyboard");
    let automatic = hover(&h).1.split(':').take(2).collect::<Vec<_>>().join(":");
    h.frame_with(vec![backslash(true, false), egui::Event::Text("\\".into())]);
    step(&mut h, json!({"move":{"sketch":[14,9]}}));
    assert!(automatic.starts_with("on:") && hover(&h).1.starts_with(&automatic), "{automatic}: {:?}", hover(&h));
    let tool = h.app.tool.as_ref().unwrap();
    assert!(tool.dims.iter().all(|d| !d.locked), "nothing was typed: {:?}", tool.dims);
}

/// A snap that is no element of the sketch, such as a corner of the model, is held too; where there
/// is no snap, nothing is.
#[test]
fn the_key_holds_a_corner_of_the_model_and_nothing_where_there_is_no_snap() {
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":5,"corner":[-10,-10,0]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.call("ui.camera", json!({"target":[0,0,0],"yaw":0,"pitch":std::f64::consts::FRAC_PI_2,"distance":120}));
    h.app.start("sketch.point");
    step(&mut h, json!({"move":{"sketch":[10.2,10.2]}}));
    let corner = hover(&h);
    assert!(corner.1.starts_with("vertex:") && corner.0.dist(Vec2::new(10.0, 10.0)) < 1e-6, "{corner:?}");
    h.frame_with(vec![backslash(true, false)]);
    step(&mut h, json!({"move":{"sketch":[-19.3,-17.7]}}));
    assert_eq!(hover(&h), corner, "held");
    h.frame_with(vec![backslash(false, false)]);
    step(&mut h, json!({"move":{"sketch":[-19.3,-17.7]}}));
    assert!(hover(&h).1.is_empty(), "nothing to snap to here: {:?}", hover(&h));
    h.frame_with(vec![backslash(true, false)]);
    step(&mut h, json!({"move":{"sketch":[10.2,10.2]}}));
    assert_eq!(hover(&h), corner, "the snap finds its own as before");
}

/// The Line tool with its first point at `from` and the cursor at `to`, holding the snap there.
fn line_held(from: [f64; 2], to: [f64; 2]) -> Harness {
    let mut h = fixture("sketch.line");
    h.app.run("sketch.line", json!({"points":[[-30,-20],[-20,-10]], "infer": false})).unwrap();
    step(&mut h, json!({"click":{"sketch":from}}));
    step(&mut h, json!({"move":{"sketch":to}}));
    h.frame_with(vec![backslash(true, false)]);
    h
}

/// Whether the sketch has a constraint `kind` says yes to.
fn tied(h: &Harness, kind: impl Fn(&ConstraintKind) -> bool) -> bool {
    sketch(h).constraints.iter().any(|c| kind(&c.kind))
}

/// A snap that only gives the line a direction has no point to stay on: the end slides along it.
#[test]
fn the_key_holds_a_level_line_and_a_parallel_one() {
    let mut h = line_held([-20.0, 12.0], [-12.0, 12.3]);
    assert!(!tied(&h, |k| matches!(k, ConstraintKind::Horizontal { .. })));
    step(&mut h, json!({"move":{"sketch":[-14,18]}}));
    let (at, _) = hover(&h);
    assert!((at.y - 12.0).abs() < 1e-3 && (at.x + 14.0).abs() < 1.0, "{at:?}");
    step(&mut h, json!({"click":{"sketch":[-14,18]}}));
    assert!(tied(&h, |k| matches!(k, ConstraintKind::Horizontal { .. })), "{:?}", sketch(&h).constraints);

    // Parallel to the slanted line, at 45 degrees.
    let mut h = line_held([-20.0, 12.0], [-12.0, 20.2]);
    step(&mut h, json!({"move":{"sketch":[-10,14]}}));
    let (at, _) = hover(&h);
    assert!(at.dist(Vec2::new(-14.0, 18.0)) < 1e-2, "{at:?}");
    step(&mut h, json!({"click":{"sketch":[-10,14]}}));
    assert!(tied(&h, |k| matches!(k, ConstraintKind::Parallel { .. })), "{:?}", sketch(&h).constraints);
}

/// Where a line touches a circle is one place: the end stays there and the line stays tangent.
#[test]
fn the_key_holds_the_place_where_a_line_touches_a_circle() {
    // From 13 mm left of the centre to a circle of radius 5: a 5, 12, 13 triangle.
    let touch = Vec2::new(9.0 - 25.0 / 13.0, 8.0 + 60.0 / 13.0);
    let mut h = line_held([-4.0, 8.0], [touch.x, touch.y + 0.2]);
    for to in [[9.0, 13.2], [-14.0, 18.0]] {
        step(&mut h, json!({"move":{"sketch":to}}));
        assert!(hover(&h).0.dist(touch) < 1e-3, "{to:?}: {:?}", hover(&h));
    }
    step(&mut h, json!({"click":{"sketch":[9.0, 13.2]}}));
    assert!(tied(&h, |k| matches!(k, ConstraintKind::Tangent { .. })), "{:?}", sketch(&h).constraints);
}

/// A click and the key coming up can arrive in one frame: the click takes the held snap when it came
/// first, and the snap's own when the key came up before it.
#[test]
fn a_click_in_the_frame_the_key_comes_up_counts_in_its_order() {
    let mouse = |h: &Harness, pressed| egui::Event::PointerButton {
        pos: h.app.viewport.mouse.unwrap(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for click_first in [true, false] {
        let mut h = fixture("sketch.point");
        h.frame_with(vec![backslash(true, false)]);
        step(&mut h, json!({"move":{"sketch":[10.3,5]}}));
        let down = mouse(&h, true);
        h.frame_with(vec![down]);
        let mut last = vec![mouse(&h, false), backslash(false, false)];
        if !click_first {
            last.reverse();
        }
        h.frame_with(last);
        h.frames(2);
        let at = sketch(&h).points.last().unwrap().pos;
        let expected = if click_first { Vec2::new(10.3, 0.0) } else { Vec2::new(10.0, 5.0) };
        assert!(at.dist(expected) < 1e-2, "click first: {click_first}, {at:?}");
    }
}

/// A modifier key can hold the snap too, and lets go of it when it comes up.
#[test]
fn a_modifier_key_holds_the_snap_while_it_is_down() {
    let mut h = fixture("sketch.point");
    let [horizontal, vertical] = [0, 1].map(|i| format!("on:{}:", sketch(&h).curves[i].id));
    h.app.keymap.custom.insert("sketch.snap.hold".into(), vec!["Shift".into()]);
    let shift = |pressed| egui::Event::Key {
        key: egui::Key::ShiftLeft,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: if pressed { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
    };
    h.frame_with_modifiers(vec![shift(true)], egui::Modifiers::SHIFT);
    step(&mut h, json!({"move":{"sketch":[10.3,5]}}));
    assert!(hover(&h).1.starts_with(&horizontal), "{:?}", hover(&h));
    step(&mut h, json!({"move":{"sketch":[10.3,5.2]}}));
    assert!(hover(&h).1.starts_with(&horizontal), "{:?}", hover(&h));
    h.frame_with_modifiers(vec![shift(false)], egui::Modifiers::NONE);
    step(&mut h, json!({"move":{"sketch":[10.3,5]}}));
    assert!(hover(&h).1.starts_with(&vertical), "the key is up: {:?}", hover(&h));
}
