use super::*;

/// The faces of each kind of the part's one body, as `inspect.measure` counts them.
fn face_types(s: &mut Session) -> Value {
    let reply = run(s, "inspect.measure", json!({}));
    reply["bodies"][0]["face_types"].clone()
}

/// T-5031: SolidCraft 0.67.1 saved `variable-round-cube-edge-0.67.1.sc`, a 10 mm cube whose
/// upright edge at (10, 10) is rounded from 1 at the bottom to 2 at the top (brep-bench's
/// `fillet/variable-radius-edge`), when the round was traced as a procedural blend face (6
/// planes and one other; volume 995.0090583084769 mm3, 6e-13 over the rolling ball's closed
/// form). This build makes a linear round on a straight edge between planes in closed form,
/// as its balls' cone (the blend family's pending result version,
/// `blend-linear-variable-round-cone.txt`): built here, its round is one cone face and the part
/// the closed form 1000 - A (2^3 - 1^3) / (3 k), k = 0.1 and A = 1 / (1 - k^2) - sqrt(1 + k^2)
/// arccos(sqrt((1 + k^2) / 2)) sqrt(2) / (1 - k^2)^(3/2) the corner's area at radius 1 (the
/// rolling ball's, varrad-measure-b), to 1e-12. The saved file opens as saved; its recheck
/// rebuilds the round as this build's cone, the part the same shape to well within its
/// tolerance (6e-10 mm3), so nothing is said to have come out differently.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_linear_variable_round_saved_by_0_67_1_is_rebuilt_as_its_cone() {
    let saved_volume = 995.0090583084769;
    let k = 0.1_f64;
    let q = (1.0 + k * k) / 2.0;
    let area = 1.0 / (1.0 - k * k) - q.sqrt() * q.sqrt().acos() * 2.0_f64.sqrt() / (1.0 - k * k).powf(1.5);
    let closed_form = 1000.0 - area * (8.0 - 1.0) / (3.0 * k);
    let round = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}));
        run(s, "solid.fillet", json!({"edges": [[10, 10, 5]], "type": "variable", "start": [10, 10, 0], "radius": 1, "radius2": 2}));
    };
    let mut fresh = Session::default();
    round(&mut fresh);
    let now = volume(&mut fresh);
    assert!(((now - closed_form) / closed_form).abs() < 1e-12, "{now} vs {closed_form}");
    assert_eq!(face_types(&mut fresh)["cone"], json!(1));

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-cube-edge-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-9, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(((volume(&mut opened) - closed_form) / closed_form).abs() < 1e-12, "{said}");
    assert_eq!(face_types(&mut opened)["cone"], json!(1), "{said}");
}

/// The design of `chamfer-two-distance-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a
/// hole of radius 5 leaning 30 degrees, its closed rim on the top chamfered 1 on the top (the
/// face facing up) and 0.8 on the hole's wall. The rim's wedge runs from 60 to 120 degrees.
fn inclined_hole_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[0, 5.0, 0]], "distance": 1, "distance2": 0.8}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-two-distance-inclined-hole-0.67.0.sc` from the design
/// above, when a chamfer by two distances on a closed rim kept one pair of offsets taken at one
/// wedge (the plate's volume then was 15087.72649724808 mm3). This build holds both setbacks at
/// every station (the blend family's pending result version,
/// `blend-two-distance-chamfer-stationwise.txt`), so the saved chamfer is
/// not this build's result: opened, it is shown as saved, the rebuild says the plate came out
/// differently and keeps it, and Undo shows it rebuilt, as the design built fresh here.
#[test]
fn a_two_distance_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 15087.72649724808;
    let mut fresh = Session::default();
    inclined_hole_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-two-distance-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}
