//! In Assemble mode (#28099) Alt + left drag on a free part turns it about one steady axis (Shift
//! too: the grabbed face's axis); the right button keeps the camera and the context menu.
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::apply_point;
use solidcraft_engine::geom::prelude::*;

use crate::scenario::Harness;

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    crate::test_support::run_around_assemble(&mut h.app, id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn screen(h: &mut Harness, p: Vec3) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world": [p.x, p.y, p.z]})).expect("on screen");
    egui::pos2(x as f32, y as f32)
}

/// Where the placement `path` puts the point `local` of its part.
fn world(h: &Harness, path: &[u64], local: Vec3) -> Vec3 {
    apply_point(&h.app.session.occurrence_placement(path).expect("placement").world, local)
}

/// A grounded base and a free 10 mm cube at (20..30, 0..10, 0..10), seen from the top, in the
/// default mouse mode (right drag orbits, Alt + left drag is free), in Assemble mode, entered
/// from its ribbon button: (harness, base, free).
fn two_parts() -> (Harness, u64, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut occurrences = Vec::new();
    for (name, corner) in [("Base", [-5, -5, 0]), ("Free", [20, 0, 0])] {
        run(&mut h, "component.activate", json!({"component": "root"}));
        occurrences.push(run(&mut h, "component.create", json!({"name": name}))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    run(&mut h, "component.activate", json!({"component": "root"}));
    h.app.start("assemble.begin");
    assert!(h.app.session.assembling(), "the ribbon button enters Assemble mode");
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    (h, occurrences[0], occurrences[1])
}

fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

fn right(h: &mut Harness, pos: egui::Pos2, pressed: bool) {
    h.app.synthetic.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() });
}

fn left(h: &mut Harness, pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) {
    h.app.synthetic.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
}

fn view(h: &Harness) -> (f64, f64, f64) {
    (h.app.cam.yaw, h.app.cam.pitch, h.app.cam.roll)
}

/// The screen points of a quarter of a circle of radius 3 about `centre` across Z, from +X to +Y
/// (counter-clockwise seen from above), in 12 steps after the first.
fn quarter(h: &mut Harness, centre: Vec3) -> Vec<egui::Pos2> {
    (0..=12)
        .map(|k| {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(k) / 12.0;
            screen(h, centre + Vec3::new(3.0 * a.det_cos(), 3.0 * a.det_sin(), 0.0))
        })
        .collect()
}

/// Press the left button at the first of `path` holding `modifiers` and move along the rest,
/// still held.
fn alt_drag(h: &mut Harness, path: &[egui::Pos2], modifiers: egui::Modifiers) {
    h.app.synthetic.push(egui::Event::PointerMoved(path[0]));
    left(h, path[0], true, modifiers);
    h.app.synthetic.extend(path[1..].iter().map(|p| egui::Event::PointerMoved(*p)));
    play(h);
}

/// From the top, Alt + left drag a quarter of the way round the part's centre turns it a quarter
/// turn about the world Z through its centre (the axis facing the view), exactly: the angle sticks
/// to 90°. The camera stays, no box is drawn, and the whole turn is one undo step.
#[test]
fn alt_left_drag_turns_a_free_part_a_steady_quarter_turn_about_the_view_axis() {
    let (mut h, base, free) = two_parts();
    let (cam, undo) = (view(&h), h.app.session.undo.len());
    let (centre, corner) = (Vec3::new(25.0, 5.0, 5.0), Vec3::new(30.0, 0.0, 10.0));
    let path = quarter(&mut h, centre);
    alt_drag(&mut h, &path, egui::Modifiers::ALT);
    assert!(crate::occurrence_rotate::active(&h.app), "the part is turning");
    assert!(h.app.viewport.boxsel.is_none(), "no selection box");
    left(&mut h, *path.last().expect("path"), false, egui::Modifiers::ALT);
    play(&mut h);
    assert!(h.app.viewport.occurrence_turn.is_none());
    assert_eq!(view(&h), cam, "the camera did not orbit");
    assert!(world(&h, &[free], centre).dist(centre) < 1e-6, "the centre stays: {:?}", world(&h, &[free], centre));
    let moved = world(&h, &[free], corner);
    assert!(moved.dist(Vec3::new(30.0, 10.0, 10.0)) < 1e-6, "a quarter turn about Z: {moved:?}");
    assert!(world(&h, &[base], Vec3::ZERO).dist(Vec3::ZERO) < 1e-9, "the grounded part stays");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert!(h.app.session.pending_moves.is_empty(), "the position is captured");
    run(&mut h, "edit.undo", json!({}));
    assert!(world(&h, &[free], corner).dist(corner) < 1e-9);
}

/// Shift + Alt turns about the grabbed face's own axis from its exact shape: seen from an angle,
/// the top face's normal (Z) through its centre (25, 5, 10), not the world axis nearest the view.
#[test]
fn shift_alt_drag_turns_about_the_grabbed_faces_axis() {
    let (mut h, _, free) = two_parts();
    h.call("ui.view", json!({"view": "iso"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    let (top, corner) = (Vec3::new(25.0, 5.0, 10.0), Vec3::new(30.0, 0.0, 10.0));
    let path = quarter(&mut h, top);
    alt_drag(&mut h, &path, egui::Modifiers::ALT | egui::Modifiers::SHIFT);
    left(&mut h, *path.last().expect("path"), false, egui::Modifiers::ALT | egui::Modifiers::SHIFT);
    play(&mut h);
    assert!(world(&h, &[free], top).dist(top) < 1e-6, "the face centre stays: {:?}", world(&h, &[free], top));
    let moved = world(&h, &[free], corner);
    assert!((moved.z - 10.0).abs() < 1e-6, "the top face stays in its plane: {moved:?}");
    assert!(moved.dist(corner) > 1.0, "it turned: {moved:?}");
}

/// The right button no longer turns parts: a right drag on a free part in Assemble mode orbits
/// the view and leaves the part alone, and a right click on it opens the context menu.
#[test]
fn in_assemble_mode_the_right_button_keeps_the_camera_and_the_menu() {
    let (mut h, _, free) = two_parts();
    let cam = view(&h);
    let a = screen(&mut h, Vec3::new(25.0, 5.0, 10.0));
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    right(&mut h, a, true);
    h.app.synthetic.extend((1..=12).map(|k| egui::Event::PointerMoved(a + egui::vec2(7.0 * k as f32, 0.0))));
    play(&mut h);
    assert!(h.app.viewport.occurrence_turn.is_none());
    right(&mut h, a + egui::vec2(84.0, 0.0), false);
    play(&mut h);
    assert_ne!(view(&h), cam, "the view orbits");
    assert!(world(&h, &[free], Vec3::ZERO).dist(Vec3::ZERO) < 1e-9, "the part stays");
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 200.0;
    h.frames(3);
    let a = screen(&mut h, Vec3::new(25.0, 5.0, 10.0));
    h.app.synthetic.push(egui::Event::PointerMoved(a));
    right(&mut h, a, true);
    right(&mut h, a, false);
    play(&mut h);
    assert!(h.app.viewport.context_menu.is_some(), "a click opens the menu");
    assert!(world(&h, &[free], Vec3::ZERO).dist(Vec3::ZERO) < 1e-9, "and turns nothing");
}

/// Escape mid-turn puts the part back and leaves no undo step; the rest of the drag turns
/// nothing and draws no box.
#[test]
fn escape_during_a_turn_puts_the_part_back() {
    let (mut h, _, free) = two_parts();
    let undo = h.app.session.undo.len();
    let corner = Vec3::new(30.0, 0.0, 10.0);
    let path = quarter(&mut h, Vec3::new(25.0, 5.0, 5.0));
    alt_drag(&mut h, &path, egui::Modifiers::ALT);
    assert!(world(&h, &[free], corner).dist(corner) > 1.0, "it turned");
    assert!(crate::toolbar::cancel_unfinished(&mut h.app));
    let last = *path.last().expect("path");
    h.app.synthetic.extend((1..=6).map(|k| egui::Event::PointerMoved(last + egui::vec2(-5.0 * k as f32, 0.0))));
    play(&mut h);
    assert!(h.app.viewport.boxsel.is_none(), "no selection box");
    left(&mut h, last, false, egui::Modifiers::ALT);
    play(&mut h);
    assert!(world(&h, &[free], corner).dist(corner) < 1e-9);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.viewport.occurrence_turn.is_none());
}

/// Finish while a part turns: the turn stops where it is, its position captured as one undo step,
/// and the rest of the drag turns nothing.
#[test]
fn finishing_assemble_mode_mid_turn_stops_the_turn() {
    let (mut h, _, free) = two_parts();
    let undo = h.app.session.undo.len();
    let corner = Vec3::new(30.0, 0.0, 10.0);
    let path = quarter(&mut h, Vec3::new(25.0, 5.0, 5.0));
    alt_drag(&mut h, &path[..7], egui::Modifiers::ALT);
    run(&mut h, "assemble.finish", json!({}));
    let turned = world(&h, &[free], corner);
    assert!(turned.dist(corner) > 1.0, "it turned");
    h.app.synthetic.extend(path[7..].iter().map(|p| egui::Event::PointerMoved(*p)));
    play(&mut h);
    assert!(!crate::occurrence_rotate::active(&h.app));
    assert!(world(&h, &[free], corner).dist(turned) < 1e-9, "the part stopped");
    left(&mut h, *path.last().expect("path"), false, egui::Modifiers::ALT);
    play(&mut h);
    assert!(h.app.viewport.occurrence_turn.is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1, "the turn is one undo step");
}

/// Alt + left drag on the grounded part turns nothing and says why in the status line, as a
/// plain drag does; outside Assemble mode it turns nothing either.
#[test]
fn alt_drag_on_a_part_that_cannot_turn_says_why() {
    let (mut h, base, free) = two_parts();
    // Off the origin, whose axes a press on the base's centre lines picks first.
    let path = quarter(&mut h, Vec3::new(0.0, -2.0, 5.0));
    alt_drag(&mut h, &path, egui::Modifiers::ALT);
    assert!(h.app.viewport.occurrence_turn.is_none());
    assert!(h.app.viewport.refused_press, "the press says why");
    left(&mut h, *path.last().expect("path"), false, egui::Modifiers::ALT);
    play(&mut h);
    assert!(world(&h, &[base], Vec3::ZERO).dist(Vec3::ZERO) < 1e-9);
    run(&mut h, "assemble.finish", json!({}));
    let path = quarter(&mut h, Vec3::new(25.0, 5.0, 5.0));
    alt_drag(&mut h, &path, egui::Modifiers::ALT);
    left(&mut h, *path.last().expect("path"), false, egui::Modifiers::ALT);
    play(&mut h);
    assert!(h.app.viewport.occurrence_turn.is_none());
    assert!(world(&h, &[free], Vec3::ZERO).dist(Vec3::ZERO) < 1e-9, "outside the mode nothing turns");
}

#[test]
fn move_projection_assemble_modifiers_choose_world_or_grabbed_face_axis() {
    // Look mostly along X, with the top face still visible. The same
    // pointer path must distinguish the world X axis from the face's Z.
    for about_face in [false, true] {
        let (mut h, _, free) = two_parts();
        let centre = Vec3::new(25.0, 5.0, 5.0);
        h.app.cam = h.app.cam.looking_from(Vec3::new(1.0, 0.2, 0.65));
        h.app.cam.target = centre;
        h.frames(3);
        let camera = h.app.cam;
        let top = centre + Vec3::Z * 5.0;
        let side = centre + Vec3::X * 5.0;
        let path = quarter(&mut h, top);
        let modifiers = if about_face { egui::Modifiers::ALT | egui::Modifiers::SHIFT } else { egui::Modifiers::ALT };
        alt_drag(&mut h, &path, modifiers);
        assert!(crate::occurrence_rotate::active(&h.app));
        left(&mut h, *path.last().unwrap(), false, modifiers);
        play(&mut h);
        let (fixed, moving) = if about_face { (top, side) } else { (side, top) };
        assert!(world(&h, &[free], fixed).dist(fixed) < 1e-6);
        assert!(world(&h, &[free], moving).dist(moving) > 1.0);
        assert_eq!(h.app.cam, camera);
    }
}

#[test]
fn alt_turn_uses_the_displayed_ring_after_zoom() {
    let (mut h, _, free) = two_parts();
    let centre = Vec3::new(25., 5., 5.);
    h.app.cam.target = Vec3::ZERO;
    h.frames(3);
    let at = screen(&mut h, centre + Vec3::X * 3.);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(crate::occurrence_rotate::start(&mut h.app, &proj, at, false));
    h.app.cam.distance *= 0.6;
    let live = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let last = live.to_screen(centre + Vec3::Y * 3.).unwrap();
    crate::occurrence_rotate::to(&mut h.app, &live, last);
    crate::occurrence_rotate::end(&mut h.app);
    assert!(world(&h, &[free], centre).dist(centre) < 1e-6);
    assert!(world(&h, &[free], Vec3::new(30., 0., 10.)).dist(Vec3::new(30., 10., 10.)) < 1e-6);
}
