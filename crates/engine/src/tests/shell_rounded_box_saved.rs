use super::*;

/// The design of `shell-rounded-box-0.70.0.sc`: a 29.14 x 20.08 x 29.65 mm block (Block), its four
/// upright edges rounded 1.8 (Sides), a top edge rounded 2.75 (Rim) and a closed shell of 0.055 mm
/// (Hollow).
fn hollow_box(s: &mut Session) {
    let (l, w, h) = (29.14, 20.08, 29.65);
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "name": "Block"}));
    run(s, "solid.fillet", json!({"edges": [[0, 0, h / 2.0], [l, 0, h / 2.0], [l, w, h / 2.0], [0, w, h / 2.0]], "radius": 1.8, "name": "Sides"}));
    run(s, "solid.fillet", json!({"edges": [[l / 2.0, 0, h]], "radius": 2.75, "name": "Rim"}));
    run(s, "solid.shell", json!({"faces": [], "thickness": 0.055, "name": "Hollow"}));
}

/// The body's volume and face count.
fn hollow(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!(m["body_count"], 1, "{m}");
    (body["volume_mm3"].as_f64().unwrap(), body["faces"].as_u64().unwrap())
}

/// #37063: SolidCraft 0.70.0 saved `shell-rounded-box-0.70.0.sc` from the design above and measured
/// 212.3516575 mm³ and 36 faces. An intersection curve that stops short of a point where the
/// surfaces cross is now, in a shell, made to end there by a move near that end only, where it was spread
/// over the whole curve (the `offset-crossing-end-moves-near-it` pending result version), so the saved shell is
/// rebuilt once on open. The move is far under the walls' tolerance: the rebuilt shell and one built
/// here are the saved one, the open says nothing and leaves nothing unsaved.
#[test]
fn a_shell_of_a_rounded_box_saved_by_0_70_0_reopens_as_it_was() {
    let near = |(v, faces): (f64, u64), what: &str| assert!(rel(v, 212.351_657_5) < 1e-7 && faces == 36, "{what}: {v} with {faces} faces");
    let mut fresh = Session::default();
    hollow_box(&mut fresh);
    near(hollow(&mut fresh), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-rounded-box-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(hollow(&mut opened), "shown as 0.70.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same shell: {said:?}");
    near(hollow(&mut opened), "rebuilt");
}
