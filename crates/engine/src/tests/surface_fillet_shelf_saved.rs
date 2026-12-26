use super::*;

/// The design of `surface-fillet-shelf-in-notched-channel-0.69.2.sc`: a block (x −8…8, y 2…8,
/// z −8…0) with a half round channel of radius 5 along y in its top and one side of it (x < 0)
/// cut away from y = 5 on, a shelf across the channel at z = −1 from x = −3 to 3 (y 2…8, Shelf),
/// and the shelf rounded by 0.5 onto the channel below it, extended to meet it.
fn shelf_in_a_notched_channel(s: &mut Session) {
    run(s, "solid.box", json!({"length": 16, "width": 6, "height": 8, "corner": [-8, 2, -8], "body_name": "Box"}));
    let round = json!({"base": [0, 0, 0], "axis": [0, 1, 0], "radius": 5, "height": 10, "operation": "cut", "targets": ["Box"]});
    run(s, "solid.cylinder", round);
    let notch = json!({"length": 8, "width": 3, "height": 8, "corner": [-8, 5, -8], "operation": "cut", "targets": ["Box"]});
    run(s, "solid.box", notch);
    run(s, "sketch.create", json!({"name": "SS", "plane": {"origin": [0, 8, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
    run(s, "sketch.line", json!({"points": [[-3, -1], [3, -1]], "ids": ["s1"]}));
    run(s, "sketch.finish", json!({}));
    run(s, "surface.extrude", json!({"sketch": "SS", "curves": ["s1"], "distance": 6, "body_name": "Shelf"}));
    let fillet = json!({"a": {"body": "Shelf", "point": [0, 4, -1]}, "b": {"body": "Box", "point": [0, 3, -5]}, "radius": 0.5, "extend": true});
    run(s, "surface.fillet", fillet);
}

/// The shelf's area.
fn shelf(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("Shelf")).unwrap()["area_mm2"].as_f64().unwrap()
}

/// SolidCraft 0.69.2 saved `surface-fillet-shelf-in-notched-channel-0.69.2.sc` from the design
/// above. A ball of radius 0.5 below the shelf and inside the channel has its centre 4.5 from the
/// channel's axis and 1.5 below it, at x = ±√18, and turns through a = π − acos(1/3) from the
/// shelf to the channel. 0.69.2 brought the shelf's end at x = 3 out to the channel alone and
/// rounded it there along its 6: 6 (3 + √18) + 3a. Now both ends come out (#36215): the one at
/// x < 0 has the channel beside it for y 2…5 only, so its round ends square at y = 5 and the
/// shelf runs on past it to the channel's circle, x = −√24: (6 + 3) √18 + 3 √24 + 4.5a. This was
/// refused where the shelf's cut at y = 5 would part the whole round's seam. Opened, the design
/// is shown as saved, the rebuild says it came out differently, and Undo shows it rebuilt as built
/// fresh here.
#[test]
fn a_surface_fillet_of_a_shelf_in_a_notched_channel_saved_by_0_69_2_says_it_came_out_differently() {
    let a = PI - (1.0_f64 / 3.0).det_acos();
    let saved = 6.0 * (3.0 + 18.0_f64.sqrt()) + 3.0 * a;
    let rebuilt = 9.0 * 18.0_f64.sqrt() + 3.0 * 24.0_f64.sqrt() + 4.5 * a;
    let near = |got: f64, want: f64, what: &str| assert!(rel(got, want) < 1e-5, "{what}: {got} against {want}");

    let mut fresh = Session::default();
    shelf_in_a_notched_channel(&mut fresh);
    near(shelf(&mut fresh), rebuilt, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-fillet-shelf-in-notched-channel-0.69.2.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(shelf(&mut opened), saved, "shown as 0.69.2 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(shelf(&mut opened), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(shelf(&mut opened), rebuilt, "rebuilt as built here");
}
