// Pan, Orbit and Zoom Mode: a shortcut turns a mode on with the pointer over the view, plain
// pointer motion then moves the camera, the same key turns it off, another mode's key switches,
// and Esc ends it.
use crate::scenario::Harness;
use crate::viewport::NavMode;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

fn key(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

fn release(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }
}

fn press(h: &mut Harness, k: Key) {
    h.frame_with(vec![key(k)]);
    h.frame_with(vec![release(k)]);
}

/// A design with a block, P/O/Z bound to the modes and the pointer resting over the view.
fn setup() -> (Harness, Pos2) {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 10})).unwrap();
    for (id, k) in [("view.pan_mode", "P"), ("view.orbit_mode", "O"), ("view.zoom_mode", "Z")] {
        crate::keymap::bind(&mut h.app, id, k, true).unwrap();
    }
    h.settle();
    let rect = h.app.viewport.rect.expect("the view is laid out");
    let at = rect.center() + vec2(rect.width() * 0.2, rect.height() * 0.2);
    h.frame_with(vec![Event::PointerMoved(at)]);
    (h, at)
}

#[test]
fn modes_have_no_default_key_and_list_as_shortcuts() {
    let h = Harness::new();
    for (id, _) in crate::navigation::TOGGLE_MODES {
        let spec = solidcraft_engine::find_command(id).expect("registered");
        assert!(spec.shortcut.is_none_or(str::is_empty), "{id} has no default key");
        assert!(crate::keymap::keys(&h.app, id).is_empty());
    }
}

#[test]
fn each_key_toggles_its_mode_switches_the_other_and_escape_ends_it() {
    let (mut h, _) = setup();
    for (k, mode) in [(Key::P, NavMode::Pan), (Key::O, NavMode::Orbit), (Key::Z, NavMode::Zoom)] {
        press(&mut h, k);
        assert_eq!(h.app.viewport.nav_toggle, Some(mode), "{k:?} turns its mode on");
        press(&mut h, k);
        assert_eq!(h.app.viewport.nav_toggle, None, "{k:?} again turns it off");
    }
    press(&mut h, Key::P);
    press(&mut h, Key::O);
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Orbit), "another mode's key switches");
    press(&mut h, Key::Z);
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Zoom));
    press(&mut h, Key::Escape);
    assert_eq!(h.app.viewport.nav_toggle, None, "Esc ends the mode");
}

#[test]
fn a_mode_starts_only_with_the_pointer_over_the_view() {
    let (mut h, _) = setup();
    h.frame_with(vec![Event::PointerMoved(Pos2::new(2.0, 2.0))]);
    press(&mut h, Key::P);
    assert_eq!(h.app.viewport.nav_toggle, None, "the key away from the view starts nothing");
    h.frame_with(vec![Event::PointerGone]);
    press(&mut h, Key::P);
    assert_eq!(h.app.viewport.nav_toggle, None);
    // The navigation bar at the foot of the view counts as the view.
    let bar = h.app.viewport.layout.as_ref().expect("laid out").navigation.center();
    h.frame_with(vec![Event::PointerMoved(bar)]);
    press(&mut h, Key::P);
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Pan), "the key over the navigation bar starts the mode");
}

#[test]
fn a_mode_keeps_moving_the_view_over_the_toolbars_and_panels() {
    // Out to the top of the window, over the toolbars, and on along them, as a held Zoom drag
    // goes on there.
    let (mut h, at) = setup();
    let top = Pos2::new(at.x, 4.0);
    assert!(crate::shell::covered(&h.app, top) || !h.app.viewport.rect.is_some_and(|r| r.contains(top)), "off the view");
    for k in [Key::P, Key::O, Key::Z] {
        h.frame_with(vec![Event::PointerMoved(at)]);
        press(&mut h, k);
        h.frame_with(vec![Event::PointerMoved(top)]);
        let before = h.app.cam;
        h.frame_with(vec![Event::PointerMoved(top + vec2(40.0, 30.0))]);
        assert_ne!(h.app.cam, before, "{k:?}: the view goes on moving over the toolbar");
        // And over the navigation bar at the bottom of the view.
        let bar = h.app.viewport.layout.as_ref().expect("laid out").navigation.center();
        h.frame_with(vec![Event::PointerMoved(bar)]);
        let before = h.app.cam;
        h.frame_with(vec![Event::PointerMoved(bar + vec2(4.0, -3.0))]);
        assert_ne!(h.app.cam, before, "{k:?}: and over the navigation bar");
        press(&mut h, k);
        assert_eq!(h.app.viewport.nav_toggle, None, "{k:?}: its key ends it there");
        let after = h.app.cam;
        h.frame_with(vec![Event::PointerMoved(top)]);
        assert_eq!(h.app.cam, after, "{k:?}: once ended, motion leaves the view");
    }
}

#[test]
fn plain_motion_pans_orbits_and_zooms_without_touching_the_design() {
    let (mut h, at) = setup();
    let doc = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();

    press(&mut h, Key::P);
    let before = h.app.cam;
    h.frame_with(vec![Event::PointerMoved(at + vec2(30.0, 20.0))]);
    assert_ne!(h.app.cam.target, before.target, "motion pans");
    assert_eq!((h.app.cam.yaw, h.app.cam.pitch, h.app.cam.distance), (before.yaw, before.pitch, before.distance));

    press(&mut h, Key::O);
    let before = h.app.cam;
    h.frame_with(vec![Event::PointerMoved(at)]);
    assert_ne!(h.app.cam.yaw, before.yaw, "motion orbits");
    assert_eq!(h.app.cam.distance, before.distance);

    press(&mut h, Key::Z);
    let before = h.app.cam;
    h.frame_with(vec![Event::PointerMoved(at - vec2(0.0, 40.0))]);
    let zoomed_in = h.app.cam;
    assert!(zoomed_in.distance < before.distance, "moving up zooms in: {} -> {}", before.distance, zoomed_in.distance);
    h.frame_with(vec![Event::PointerMoved(at + vec2(0.0, 40.0))]);
    assert!(h.app.cam.distance > zoomed_in.distance, "moving down zooms out");
    let zoomed_out = h.app.cam;
    h.frame_with(vec![Event::PointerMoved(at + vec2(60.0, 40.0))]);
    assert_eq!(h.app.cam.distance, zoomed_out.distance, "sideways motion does not zoom");

    press(&mut h, Key::Escape);
    let after = h.app.cam;
    h.frame_with(vec![Event::PointerMoved(at)]);
    assert_eq!(h.app.cam, after, "with no mode, plain motion leaves the view");
    assert_eq!(h.app.session.doc.to_json(), doc);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn zoom_mode_follows_the_zoom_tool_drag_direction() {
    for reverse in [false, true] {
        let (mut h, at) = setup();
        h.app.preferences.navigation.zoom_reverse = reverse;
        // The Zoom tool's left drag, from the same point.
        h.app.run("view.tool", json!({"tool": "zoom"})).unwrap();
        let before = h.app.cam;
        h.frame_with(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        for step in 1..=4 {
            h.frame_with(vec![Event::PointerMoved(at - vec2(0.0, 10.0 * step as f32))]);
        }
        h.frame_with(vec![Event::PointerButton {
            pos: at - vec2(0.0, 40.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        let tool_in = h.app.cam.distance < before.distance;
        h.app.run("view.tool", json!({"tool": "none"})).unwrap();
        h.frame_with(vec![Event::PointerMoved(at)]);
        press(&mut h, Key::Z);
        let before = h.app.cam;
        h.frame_with(vec![Event::PointerMoved(at - vec2(0.0, 40.0))]);
        assert_eq!(h.app.cam.distance < before.distance, tool_in, "moving up zooms as a Zoom tool drag up (invert zoom {reverse})");
        assert_eq!(tool_in, !reverse, "by default up zooms in; invert zoom turns it round");
    }
}

#[test]
fn the_commands_toggle_and_set_the_mode() {
    let mut h = Harness::new();
    h.app.run("view.zoom_mode", json!({})).unwrap();
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Zoom));
    h.app.run("view.pan_mode", json!({"on": true})).unwrap();
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Pan));
    h.app.run("view.orbit_mode", json!({"on": false})).unwrap();
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Pan), "turning off another mode leaves this one");
    h.app.run("view.pan_mode", json!({})).unwrap();
    assert_eq!(h.app.viewport.nav_toggle, None);
    // The engine takes command ids in any case; so does the mode.
    for (id, mode) in [("VIEW.PAN_MODE", NavMode::Pan), ("View.Orbit_Mode", NavMode::Orbit), ("VIEW.ZOOM_MODE", NavMode::Zoom)] {
        h.app.run(id, json!({"on": true})).unwrap();
        assert_eq!(h.app.viewport.nav_toggle, Some(mode), "{id}");
        h.app.run(id, json!({"on": false})).unwrap();
        assert_eq!(h.app.viewport.nav_toggle, None, "{id}");
    }
}

/// Hold `keys` for `frames` frames of a sixtieth of a second, then let them go.
fn hold(h: &mut Harness, keys: &[Key], modifiers: Modifiers, frames: usize) {
    let event = |k: &Key, pressed| Event::Key { key: *k, physical_key: None, pressed, repeat: false, modifiers };
    h.frame_with([vec![Event::ModifiersChanged(modifiers)], keys.iter().map(|k| event(k, true)).collect()].concat());
    for _ in 1..frames {
        h.frame_with(Vec::new());
    }
    h.frame_with([keys.iter().map(|k| event(k, false)).collect(), vec![Event::ModifiersChanged(Modifiers::NONE)]].concat());
}

fn drag(h: &mut Harness, from: Pos2, by: egui::Vec2) {
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.frame_with(vec![Event::PointerMoved(from)]);
    h.frame_with(vec![button(from, true)]);
    for step in 1..=5 {
        h.frame_with(vec![Event::PointerMoved(from + by * (step as f32 / 5.0))]);
    }
    h.frame_with(vec![button(from + by, false)]);
}

/// Look Around (#28678): a drag turns the view about the camera's own place, which stays put.
#[test]
fn look_around_turns_the_view_from_where_the_camera_stands() {
    let (mut h, at) = setup();
    h.app.cam.roll = 0.3;
    let doc = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.app.run("view.look_around", json!({"on": true})).unwrap();
    h.settle();
    let before = h.app.cam;
    assert_eq!(before.roll, 0.0, "the horizon is level");
    drag(&mut h, at, vec2(60.0, 25.0));
    let after = h.app.cam;
    assert!((after.yaw - before.yaw).abs() > 0.1 && (after.pitch - before.pitch).abs() > 0.05, "{before:?} -> {after:?}");
    assert!((after.eye() - before.eye()).len() < 1e-6 * before.distance, "the camera stays where it is: {:?} -> {:?}", before.eye(), after.eye());
    assert_eq!((after.roll, after.distance), (0.0, before.distance));
    assert!(h.app.session.selection.is_empty(), "the drag picks nothing");
    assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), (doc, undo));

    // Orbit takes over, and its drag moves the camera again.
    h.app.run("view.tool", json!({"tool": "orbit"})).unwrap();
    assert!(!crate::navigation::looking_around(&h.app));
    drag(&mut h, at, vec2(60.0, 25.0));
    assert!((h.app.cam.eye() - after.eye()).len() > 1e-2 * before.distance, "Orbit goes round the model");
}

/// The movement keys work only while Look Around is on, and then run no shortcut of their own.
#[test]
fn look_around_moves_with_the_keys_until_escape() {
    let (mut h, at) = setup();
    crate::keymap::bind(&mut h.app, "view.pan_mode", "W", true).unwrap();
    h.app.run("view.look_around", json!({})).unwrap();
    h.settle();
    let moved = |h: &mut Harness, key: Key, modifiers: Modifiers| {
        let before = h.app.cam;
        hold(h, &[key], modifiers, 10);
        let after = h.app.cam;
        assert_eq!(
            (after.yaw, after.pitch, after.roll, after.distance),
            (before.yaw, before.pitch, before.roll, before.distance),
            "{key:?} turns nothing"
        );
        after.eye() - before.eye()
    };
    let (right, _, back) = h.app.cam.basis();
    let up = h.app.cam.up_dir();
    let forward = moved(&mut h, Key::W, Modifiers::NONE);
    assert_eq!(h.app.viewport.nav_toggle, None, "W moves the camera and runs no shortcut");
    for (key, way) in [(Key::S, back), (Key::D, right), (Key::A, right * -1.0), (Key::E, up), (Key::Q, up * -1.0)] {
        let step = moved(&mut h, key, Modifiers::NONE);
        assert!(step.len() > 1e-3 && step.dot(way) > 0.999 * step.len(), "{key:?} moves along {way:?}: {step:?}");
    }
    assert!(forward.len() > 1e-3 && forward.dot(back) < -0.999 * forward.len(), "W moves the way the camera looks: {forward:?}");
    let fast = moved(&mut h, Key::W, Modifiers::SHIFT);
    assert!(fast.len() > 2.0 * forward.len(), "Shift goes faster: {} and {}", forward.len(), fast.len());

    h.frame_with(vec![Event::PointerMoved(at)]);
    press(&mut h, Key::Escape);
    assert!(!crate::navigation::looking_around(&h.app), "Esc ends it");
    assert_eq!(h.app.viewport.nav, None);
    let still = h.app.cam;
    hold(&mut h, &[Key::W], Modifiers::NONE, 5);
    assert_eq!(h.app.viewport.nav_toggle, Some(NavMode::Pan), "W runs its own shortcut again");
    assert_eq!(h.app.cam.target, still.target, "and moves nothing any more");
}

/// A parallel view is shown in perspective while looking around, without changing the setting; an
/// open sketch, which is always parallel, refuses it.
#[test]
fn look_around_shows_perspective_and_leaves_sketches_alone() {
    let (mut h, _) = setup();
    h.app.ui.perspective = false;
    h.app.ui.auto_ortho_faces = false;
    h.app.run("view.look_around", json!({"on": true})).unwrap();
    assert!(h.app.perspective_view());
    h.app.run("view.look_around", json!({"on": false})).unwrap();
    assert!(!h.app.perspective_view() && !h.app.ui.perspective);
    assert_eq!(h.app.viewport.nav, None);

    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.settle();
    h.app.run("view.look_around", json!({"on": true})).unwrap();
    assert!(!crate::navigation::looking_around(&h.app));
    assert_eq!(h.app.viewport.nav, None);
}

/// Several keys at once go as fast as one, on a tilted view too, where up and forward aren't square
/// to each other; keys against each other move nothing.
#[test]
fn look_around_goes_no_faster_with_two_keys() {
    let (mut h, _) = setup();
    h.app.run("view.look_around", json!({"on": true})).unwrap();
    for pitch in [-1.0, 0.0, 1.0] {
        h.app.cam.pitch = pitch;
        h.settle();
        let mut length = |keys: &[Key]| {
            let before = h.app.cam.eye();
            hold(&mut h, keys, Modifiers::NONE, 10);
            (h.app.cam.eye() - before).len()
        };
        let one = length(&[Key::W]);
        assert!(one > 1e-3);
        for keys in [&[Key::W, Key::E][..], &[Key::S, Key::E], &[Key::W, Key::D], &[Key::W, Key::D, Key::Q]] {
            let several = length(keys);
            assert!((several / one - 1.0).abs() < 1e-6, "pitch {pitch}, {keys:?}: {several} and {one}");
        }
        assert_eq!(length(&[Key::W, Key::S]), 0.0);
    }
}

/// Pan, Orbit and Zoom Mode take over from Look Around, as the other navigation tools do.
#[test]
fn a_pointer_mode_ends_look_around() {
    for (id, mode) in crate::navigation::TOGGLE_MODES {
        let (mut h, _) = setup();
        h.app.ui.perspective = false;
        h.app.ui.auto_ortho_faces = false;
        h.app.run("view.look_around", json!({"on": true})).unwrap();
        h.app.run(id, json!({"on": false})).unwrap();
        assert!(crate::navigation::looking_around(&h.app), "{id} was not on: nothing to end");
        h.app.run(id, json!({"on": true})).unwrap();
        assert!(!crate::navigation::looking_around(&h.app) && !h.app.perspective_view(), "{id}");
        assert_eq!((h.app.viewport.nav, h.app.viewport.nav_toggle), (None, Some(mode)));
        h.app.run(id, json!({"on": false})).unwrap();
        assert!(!crate::navigation::looking_around(&h.app), "{id}: and it doesn't come back");
    }
}

/// The Touchpad preset orbits by Alt and plain motion; while looking around that leaves the camera
/// where it stands.
#[test]
fn look_around_leaves_out_the_touchpad_presets_orbit() {
    let (mut h, at) = setup();
    h.app.preferences.navigation.nav = crate::prefs::TOUCHPAD_NAV.into();
    let alt_motion = |h: &mut Harness| {
        let before = h.app.cam;
        h.frame_with(vec![Event::PointerMoved(at), Event::ModifiersChanged(Modifiers::ALT)]);
        for step in 1..=3 {
            h.frame_with(vec![Event::PointerMoved(at + vec2(12.0, 5.0) * step as f32)]);
        }
        h.frame_with(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        (before, h.app.cam)
    };
    h.app.run("view.look_around", json!({"on": true})).unwrap();
    h.settle();
    let (before, after) = alt_motion(&mut h);
    assert_eq!(before, after);
    h.app.run("view.look_around", json!({"on": false})).unwrap();
    h.settle();
    let (before, after) = alt_motion(&mut h);
    assert_ne!(before, after, "the gesture orbits again");
}
