//! Copied components follow the pointer and are pasted where it clicks (#41678).
use super::*;
use crate::scenario::Harness;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Two 10 mm cubes, 20 mm apart and at different heights, copied, seen from the top.
fn two_copied() -> (Harness, Vec<u64>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let mut occurrences = Vec::new();
    for (name, corner) in [("Low", [-5, -5, 0]), ("High", [15, -5, 30])] {
        run(&mut h, "component.activate", json!({"component": "root"}));
        occurrences.push(run(&mut h, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap());
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    run(&mut h, "component.activate", json!({"component": "root"}));
    let items: Vec<_> = occurrences.iter().map(|id| json!({"type": "occurrence", "path": [id]})).collect();
    run(&mut h, "select.set", json!({"items": items}));
    assert!(crate::edit_clipboard::copy(&mut h.app));
    h.call("ui.view", json!({"view": "top"}));
    h.app.cam.distance = 400.0;
    h.frames(3);
    (h, occurrences)
}

fn play(h: &mut Harness) {
    while !h.app.synthetic.is_empty() {
        h.frame();
    }
    h.frames(2);
}

/// The pointer goes to the world point `p`.
fn point_at(h: &mut Harness, p: [f64; 3]) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world": p})).expect("on screen");
    let pos = egui::pos2(x as f32, y as f32);
    h.app.synthetic.push(egui::Event::PointerMoved(pos));
    play(h);
    pos
}

fn click(h: &mut Harness, pos: egui::Pos2) {
    for pressed in [true, false] {
        h.app.synthetic.push(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    play(h);
}

/// Where the bodies of the placement `path` are: the least corner of their box.
fn corner(h: &Harness, path: &[u64]) -> Vec3 {
    let world = crate::open_meshing::session_world(&h.app.session);
    let names = h.app.session.occurrence_bodies(path, true).unwrap();
    names.iter().filter_map(|name| world.body(name)).fold(solidcraft_engine::geom::Aabb3::EMPTY, |all, b| all.union(&b.mesh().bounds())).min
}

/// Both copies are shown at the pointer, keep their place to each other and their height, and one
/// click puts them there in one undo step, selected. The click picks nothing under it.
#[test]
fn copies_follow_the_pointer_and_one_click_places_them_in_one_undo_step() {
    let (mut h, originals) = two_copied();
    let undo = h.app.session.undo.len();
    let item = menu_items(&h.app, None, true).into_iter().find(|item| item.id == PLACE).expect("offered");
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    assert!(h.app.placing_paste.is_some());
    assert_eq!(h.app.session.doc.occurrences.len(), 2, "nothing is pasted yet");
    // The middle of the two is at (10, 0, 20).
    let at = point_at(&mut h, [50.0, 60.0, 20.0]);
    let shown = preview(&h.app).expect("shown");
    let by: Vec<f64> = shown[0].1["translate"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((by[0] - 40.0).abs() < 0.5 && (by[1] - 60.0).abs() < 0.5 && by[2].abs() < 1e-9, "{by:?}");
    assert_eq!(h.app.session.undo.len(), undo, "only shown");
    click(&mut h, at);
    assert!(h.app.placing_paste.is_none());
    let made: Vec<Vec<u64>> =
        h.app.session.selection.iter().filter_map(|sel| if let Sel::Occurrence { path } = sel { Some(path.clone()) } else { None }).collect();
    assert_eq!((made.len(), h.app.session.doc.occurrences.len()), (2, 4), "{:?}", h.app.session.selection);
    for (copy, original) in made.iter().zip(&originals) {
        let moved = corner(&h, copy) - corner(&h, &[*original]);
        assert!((moved - Vec3::new(by[0], by[1], 0.0)).len() < 1e-6, "{moved:?} for {by:?}");
    }
    assert_eq!(h.app.session.undo.len(), undo + 1, "one step");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.app.session.doc.occurrences.len(), 2, "and one Undo takes both away");
}

/// Esc leaves no copy and no undo step, and the next click selects again.
#[test]
fn escape_puts_the_copies_down_without_pasting() {
    let (mut h, _) = two_copied();
    let undo = h.app.session.undo.len();
    assert!(begin(&mut h.app, false, None));
    let at = point_at(&mut h, [50.0, 60.0, 20.0]);
    assert!(preview(&h.app).is_some());
    for pressed in [true, false] {
        h.app.synthetic.push(egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
    }
    play(&mut h);
    assert!(h.app.placing_paste.is_none());
    click(&mut h, at);
    assert_eq!((h.app.session.doc.occurrences.len(), h.app.session.undo.len()), (2, undo));
}

/// Paste New and Place makes components of their own, and Paste stays where the originals are.
#[test]
fn paste_new_places_independent_copies_and_paste_stays_in_place() {
    let (mut h, originals) = two_copied();
    let components = h.app.session.doc.components.len();
    assert!(begin(&mut h.app, true, None));
    let at = point_at(&mut h, [10.0, 80.0, 20.0]);
    click(&mut h, at);
    assert_eq!(h.app.session.doc.components.len(), components + 2);
    assert!(crate::edit_clipboard::paste(&mut h.app, None));
    let Some(Sel::Occurrence { path }) = h.app.session.selection.first().cloned() else { panic!("the paste is selected") };
    assert!((corner(&h, &path) - corner(&h, &originals[..1])).len() < 1e-9, "Paste puts it on the original");
}

/// While copies are in hand a drag over a part in Assemble moves nothing and draws no box, and one
/// Esc puts the copies down though joint handles are open.
#[test]
fn a_drag_moves_no_part_while_copies_are_in_hand() {
    let (mut h, originals) = two_copied();
    crate::test_support::run_around_assemble(&mut h.app, "assemble.begin", json!({})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.frames(2);
    let before = corner(&h, &originals[..1]);
    assert!(begin(&mut h.app, false, None));
    let from = point_at(&mut h, [0.0, 0.0, 10.0]);
    let to = from + egui::vec2(80.0, 40.0);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.app.synthetic.push(button(from, true));
    for step in 1..=4 {
        h.app.synthetic.push(egui::Event::PointerMoved(from + (to - from) * (step as f32 / 4.0)));
    }
    while !h.app.synthetic.is_empty() {
        h.frame();
        assert!(h.app.viewport.occurrence_drag.is_none() && h.app.viewport.boxsel.is_none(), "nothing is dragged");
    }
    h.app.synthetic.push(button(to, false));
    play(&mut h);
    assert!((corner(&h, &originals[..1]) - before).len() < 1e-9, "the part stays");
    assert_eq!(h.app.session.doc.occurrences.len(), 2, "a drag pastes nothing");
    assert!(h.app.placing_paste.is_some(), "and the copies are still in hand");
    assert!(crate::toolbar::cancel_unfinished(&mut h.app) && h.app.placing_paste.is_none());
}

/// With a tool or a dialog open neither item can be taken, and nothing is pasted unseen.
#[test]
fn an_open_dialog_leaves_the_copies_alone() {
    let (mut h, _) = two_copied();
    assert!(menu_items(&h.app, None, true).iter().all(|item| item.enabled));
    h.call("ui.start", json!({"command": "solid.box"}));
    assert!(h.app.dialog.is_some() || h.app.tool.is_some());
    assert!(menu_items(&h.app, None, true).iter().all(|item| !item.enabled));
    assert!(!begin(&mut h.app, false, None));
    assert_eq!(h.app.session.doc.occurrences.len(), 2);
}

/// An exploded view shows the parts away from their places, and a copy is moved from its original's
/// place: it would not come where it was put. So it is not offered there, and one in hand ends.
#[test]
fn an_exploded_view_has_no_copies_in_hand() {
    let (mut h, originals) = two_copied();
    assert!(begin(&mut h.app, false, None));
    let mut apart = h.app.session.occurrence_placement(&originals[..1]).unwrap().world;
    for row in apart.iter_mut().take(3) {
        row[3] += 40.0;
    }
    h.app.session.exploded.insert(originals[0], apart);
    h.app.session.pending_moves.insert(originals[0], apart);
    h.frames(2);
    assert!(h.app.placing_paste.is_none());
    assert!(menu_items(&h.app, None, true).iter().all(|item| !item.enabled));
    assert!(!begin(&mut h.app, false, None));
    h.app.session.exploded.clear();
    h.app.session.pending_moves.clear();
    assert!(menu_items(&h.app, None, true).iter().all(|item| item.enabled), "together again");
}

/// A design changed meanwhile ends it: what is in hand may be gone.
#[test]
fn an_undo_meanwhile_ends_it() {
    let (mut h, _) = two_copied();
    assert!(begin(&mut h.app, false, None));
    run(&mut h, "edit.undo", json!({}));
    h.frames(2);
    assert!(h.app.placing_paste.is_none());
}

/// More copies than the history keeps steps are still one step, that goes back to before the first.
#[test]
fn more_copies_than_the_history_holds_are_one_undo_step() {
    let (mut h, originals) = two_copied();
    let undo = h.app.session.undo.len();
    let copied = vec![vec![originals[0]]; 201];
    assert!(crate::edit_clipboard::paste_moved(&mut h.app, copied, false, (0, Vec::new()), Vec3::new(50.0, 0.0, 0.0)));
    assert_eq!((h.app.session.doc.occurrences.len(), h.app.session.undo.len()), (203, undo + 1));
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.app.session.doc.occurrences.len(), 2);
}

/// Another design painted in a window of its own leaves the copies in hand and does not show them;
/// going to its tab puts them down.
#[test]
fn another_design_painted_meanwhile_leaves_the_copies_in_hand() {
    let (mut h, _) = two_copied();
    let first = h.app.docs.current_tab();
    crate::documents::new_design(&mut h.app);
    let second = h.app.docs.current_tab();
    crate::documents::switch(&mut h.app, 0);
    h.frames(2);
    assert!(begin(&mut h.app, false, None) && in_hand(&h.app));
    assert!(crate::documents::select_tab(&mut h.app, second));
    h.frames(2);
    assert!(h.app.placing_paste.is_some() && !in_hand(&h.app));
    assert!(crate::documents::select_tab(&mut h.app, first));
    h.frames(2);
    assert!(in_hand(&h.app), "still in hand where they were copied");
    crate::documents::switch(&mut h.app, 1);
    assert!(h.app.placing_paste.is_none());
}
